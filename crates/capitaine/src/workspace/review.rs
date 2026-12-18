//! The Git review, full screen: the Git panel of the project (or of the agent's isolated copy) on
//! the left, the diff of the file picked on the right, with comments on its lines sent to Claude.

use super::*;
use git_ui::diff_view::ReviewComment;
use ui::widgets::{ButtonTone, button};

#[derive(Default)]
pub(super) struct ReviewState {
    /// The Git panel shown, by its key in `git_panels`.
    pub(super) panel_key: Option<String>,
    /// The diff shown, by panel key.
    current: HashMap<String, String>,
    /// Every diff opened in the review, by `<panel key>::<diff key>`: their comments stay while
    /// another file is shown.
    views: HashMap<String, (Entity<DiffView>, Subscription)>,
    /// Panels whose first change was already opened.
    opened: std::collections::HashSet<String>,
}

impl ReviewState {
    /// The diff shown for a panel.
    pub(super) fn current_view(&self, panel_key: &str) -> Option<Entity<DiffView>> {
        self.current.get(panel_key).and_then(|k| self.views.get(k)).map(|(v, _)| v.clone())
    }
}

const REVIEW_PROMPT: &str = "Relis les changements pas encore commités de ce dépôt (`git status`, `git diff` et \
`git diff --staged`). Signale les bugs, les cas oubliés, ce qui manque de tests et ce qui mérite d’être \
simplifié, fichier par fichier, avec les lignes concernées. Ne modifie rien.";

impl Workspace {
    pub(super) fn open_review(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.active_project.is_none() {
            return;
        }
        self.page = Some(Page::Review);
        cx.notify();
    }

    /// Where the review looks: the agent's isolated copy when it was opened for one, else the project.
    fn review_target(&self, cx: &App) -> Option<(String, String, String)> {
        let project = self.active_project().cloned()?;
        let copy = self
            .review_agent
            .as_ref()
            .and_then(|id| self.panes.get(id))
            .filter(|p| p.project_id == project.id)
            .and_then(|p| match &p.view {
                PaneView::Chat(chat) => Some(chat.read(cx).cwd.clone()),
                PaneView::Terminal(_) => None,
            })
            .filter(|cwd| crate::worktrees::is_worktree_of(cwd, &project.id));
        Some(match copy {
            Some(cwd) => (format!("{}#{cwd}", project.id), project.id, cwd),
            None => (project.id.clone(), project.id, project.path),
        })
    }

    /// A diff the Git panel opened while the review is shown: it goes on the right, not in a tab.
    pub(super) fn show_review_diff(
        &mut self,
        panel_key: &str,
        request: &DiffRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = format!("{panel_key}::{}", request.key);
        // A conflict resolution is a fresh proposal each time.
        if request.resolution.is_some() {
            self.review.views.remove(&key);
        }
        if let Some((view, _)) = self.review.views.get(&key) {
            view.update(cx, |view, cx| view.reload(cx));
        } else {
            let resolution = request.resolution.is_some();
            let request = DiffRequest {
                key: request.key.clone(),
                title: request.title.clone(),
                repo_root: request.repo_root.clone(),
                path: request.path.clone(),
                original: request.original.clone(),
                modified: request.modified.clone(),
                resolution: request.resolution.clone(),
            };
            let view = cx.new(|cx| {
                let mut view = DiffView::new(request, cx);
                view.set_commentable(!resolution, cx);
                view
            });
            let (panel, view_key) = (panel_key.to_string(), key.clone());
            let subscription = cx.subscribe_in(&view, window, move |this, _, event: &DiffViewEvent, _, cx| {
                let git = this.git_panels.get(&panel).map(|(p, _)| p.clone());
                match event {
                    DiffViewEvent::AcceptResolution { path, content } => {
                        if let Some(git) = git {
                            git.update(cx, |git, cx| git.accept_resolution(path.clone(), content.clone(), cx));
                        }
                        this.review.views.remove(&view_key);
                    }
                    DiffViewEvent::RejectResolution { path } => {
                        if let Some(git) = git {
                            git.update(cx, |git, cx| git.reject_resolution(path.clone(), cx));
                        }
                        this.review.views.remove(&view_key);
                    }
                    DiffViewEvent::CommentsChanged => {}
                }
                cx.notify();
            });
            self.review.views.insert(key.clone(), (view, subscription));
        }
        self.review.current.insert(panel_key.to_string(), key);
        cx.notify();
    }

    /// The comments written in the review of `panel_key`, file by file.
    fn review_comments(&self, panel_key: &str, cx: &App) -> Vec<ReviewComment> {
        let prefix = format!("{panel_key}::");
        let mut views: Vec<(&String, &Entity<DiffView>)> =
            self.review.views.iter().filter(|(k, _)| k.starts_with(&prefix)).map(|(k, (v, _))| (k, v)).collect();
        views.sort_by(|a, b| a.0.cmp(b.0));
        views.into_iter().flat_map(|(_, v)| v.read(cx).comments()).collect()
    }

    /// The chat that gets the review's comments: the agent it was opened for, else the project's last
    /// chat; None when the project has none.
    fn review_chat(&self, project_id: &str) -> Option<(String, Entity<ChatView>)> {
        let chat_of = |id: &String| match self.panes.get(id).map(|p| &p.view) {
            Some(PaneView::Chat(chat)) => Some((id.clone(), chat.clone())),
            _ => None,
        };
        self.review_agent
            .as_ref()
            .filter(|id| self.panes.get(*id).is_some_and(|p| p.project_id == project_id))
            .and_then(chat_of)
            .or_else(|| self.pane_order.get(project_id)?.iter().rev().find_map(chat_of))
    }

    /// Sends the comments to Claude, all together, and goes to the chat that took them.
    pub(super) fn send_review_comments(
        &mut self,
        panel_key: &str,
        project_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let comments = self.review_comments(panel_key, cx);
        if comments.is_empty() {
            return;
        }
        let mut message = String::from(
            "Voici mes commentaires de relecture sur tes changements. Reprends le travail en en tenant compte :\n",
        );
        for comment in &comments {
            message.push_str(&format!("\n- `{}` : {}", comment.place(), comment.text));
        }
        let prefix = format!("{panel_key}::");
        for (key, (view, _)) in &self.review.views {
            if key.starts_with(&prefix) {
                view.update(cx, |view, cx| view.clear_comments(cx));
            }
        }
        self.send_to_project_chat(project_id, &message, window, cx);
    }

    /// A message about a pull request, to the chat working in `folder` (an isolated copy has its
    /// own), else as [`Self::send_to_project_chat`].
    pub(super) fn send_to_folder_chat(
        &mut self,
        project_id: &str,
        folder: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.pane_order.get(project_id).and_then(|panes| {
            panes.iter().rev().find_map(|id| match self.panes.get(id).map(|p| &p.view) {
                Some(PaneView::Chat(chat)) if chat.read(cx).cwd == folder => Some((id.clone(), chat.clone())),
                _ => None,
            })
        });
        match here {
            Some((pane_id, chat)) => {
                chat.update(cx, |chat, cx| chat.send(text, cx));
                self.focus_pane(&pane_id, window, cx);
            }
            None => self.send_to_project_chat(project_id, text, window, cx),
        }
    }

    /// `text` to the project's chat (see [`Self::review_chat`]), or to a new one; shown afterwards.
    fn send_to_project_chat(&mut self, project_id: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.review_chat(project_id) {
            Some((pane_id, chat)) => {
                chat.update(cx, |chat, cx| chat.send(text, cx));
                self.focus_pane(&pane_id, window, cx);
            }
            None => self.start_chat_with(project_id, text, window, cx),
        }
    }

    /// A new chat in the project (the default agent), with `text` as its first message.
    pub(super) fn start_chat_with(
        &mut self,
        project_id: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_project = Some(project_id.to_string());
        let start = self.chat_start(project_id, AgentSettings::load().agent);
        self.new_tab(project_id, start, window, cx);
        if let Some(PaneView::Chat(chat)) =
            self.current_tab().and_then(|t| self.panes.get(&t.active_pane)).map(|p| p.view.clone())
        {
            chat.update(cx, |chat, cx| chat.send(text, cx));
        }
    }

    pub(super) fn render_review(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (panel_key, project_id, path) = self.review_target(cx)?;
        let project = self.projects.get(&project_id)?.clone();
        let panel = self.git_panel_at(&panel_key, &project_id, path.clone(), window, cx);
        panel.update(cx, |panel, cx| panel.set_visible(true, cx));
        self.review.panel_key = Some(panel_key.clone());
        if !self.review.opened.contains(&panel_key) && panel.update(cx, |panel, cx| panel.open_first_change(cx)) {
            self.review.opened.insert(panel_key.clone());
        }
        let diff = self.review.current_view(&panel_key);
        let comments = self.review_comments(&panel_key, cx).len();
        let isolated = panel_key != project_id;
        let title =
            if isolated { format!("Git : {}, copie isolée", project.name) } else { format!("Git : {}", project.name) };
        let branch = if isolated {
            crate::worktrees::branch_of(&path)
        } else {
            self.branches.get(&project_id).and_then(|b| b.branch.clone())
        };
        let subtitle = match branch {
            Some(b) => format!("{} · {b}", store::paths::tildify(&path)),
            None => store::paths::tildify(&path),
        };
        let back_label = if self.review_agent.is_some() { "← Accueil" } else { "← Retour" };

        let header = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(14.))
            .h(px(52.))
            .pl(px(14.))
            .pr(px(20.))
            .border_b_1()
            .border_color(theme::line())
            .child(
                div()
                    .id("review-back")
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_color(theme::muted())
                    .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                    .child(back_label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.review_agent.take().is_some() {
                            this.go_home(window, cx);
                        } else {
                            this.page = None;
                            this.focus_active_pane(window, cx);
                            cx.notify();
                        }
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(
                        div()
                            .truncate()
                            .font_family(theme::mono_family())
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child(subtitle),
                    ),
            )
            .when(comments > 0, |d| {
                let (key, project) = (panel_key.clone(), project_id.clone());
                d.child(
                    button(
                        "review-send",
                        format!("Envoyer {comments} commentaire{} à l’agent", if comments > 1 { "s" } else { "" }),
                        ButtonTone::Primary,
                    )
                    .h(px(30.))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.send_review_comments(&key, &project, window, cx)),
                    ),
                )
            })
            .child({
                let project = project_id.clone();
                button("review-ask", "Demander une relecture à l’agent", ButtonTone::Secondary).h(px(30.)).on_click(
                    cx.listener(move |this, _, window, cx| this.start_chat_with(&project, REVIEW_PROMPT, window, cx)),
                )
            });

        let right = match diff {
            Some(view) => view.into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(ui::widgets::empty_state(
                    "git-branch",
                    "Choisis un fichier à gauche",
                    "Son diff s’affiche ici. Passe sur une ligne et clique + pour la commenter : tes commentaires \
                     partent ensemble vers l’agent du projet, qui reprend le travail.",
                ))
                .into_any_element(),
        };

        Some(
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(header)
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(364.))
                                .h_full()
                                .bg(theme::panel())
                                .border_r_1()
                                .border_color(theme::line())
                                .child(panel),
                        )
                        .child(div().flex().flex_col().flex_1().min_w_0().h_full().child(right)),
                )
                .into_any_element(),
        )
    }
}
