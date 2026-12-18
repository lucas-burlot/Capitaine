//! The home screen: what each agent needs from you (waiting, to review, at work), and a box to
//! start a new one.

use gpui_kit::component::input::{Textarea, TextareaState};
use store::session::AgentKind;
use store::settings::{PERMISSION_MODES, mode_label};

use super::*;
use chat::digest::ChatDigest;
use ui::widgets::{ButtonTone, button};

/// The box at the top of the home screen, made the first time it's shown.
pub(super) struct Launcher {
    task: Entity<TextareaState>,
    /// The project the agent starts in; the active one when None.
    project: Option<String>,
    /// The agent to start: the last one picked.
    agent: AgentKind,
    chat: bool,
    isolated: bool,
    mode: String,
    /// The isolated copy being made.
    busy: bool,
    error: Option<String>,
    _subscription: Subscription,
}

/// An agent as the home screen lists it.
struct Entry {
    pane_id: String,
    project_id: String,
    title: String,
    project: String,
    agent: AgentSession,
    chat: Option<Entity<ChatView>>,
    digest: Option<ChatDigest>,
}

impl Workspace {
    pub(super) fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Some(Page::Home);
        if let Some(launcher) = &self.launcher {
            let handle = launcher.task.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    fn launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &mut Launcher {
        if self.launcher.is_none() {
            let task = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 10)
                    .submit_on_enter(true)
                    .placeholder("Décris la tâche. Tape @ pour citer un fichier, / pour une commande ou un skill.")
            });
            let subscription = cx.subscribe_in(&task, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = event {
                    this.launch(window, cx);
                }
            });
            let defaults = AgentSettings::load();
            self.launcher = Some(Launcher {
                task,
                project: None,
                agent: defaults.agent,
                chat: defaults.chat,
                isolated: false,
                mode: defaults.permission_mode.unwrap_or_else(|| "default".into()),
                busy: false,
                error: None,
                _subscription: subscription,
            });
        }
        self.launcher.as_mut().expect("launcher")
    }

    /// Starts an agent on the task typed in the box: a chat that gets it as its first message, or
    /// Claude in a terminal with it as its prompt; in an isolated copy of the project when asked.
    pub(super) fn launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(launcher) = self.launcher.as_ref() else { return };
        if launcher.busy {
            return;
        }
        let text = launcher.task.read(cx).value().trim().to_string();
        let Some(project) = launcher
            .project
            .clone()
            .filter(|p| self.projects.get(p).is_some())
            .or_else(|| self.active_project.clone())
            .and_then(|id| self.projects.get(&id).cloned())
        else {
            return;
        };
        let (chat, isolated, mode) = (launcher.chat, launcher.isolated, launcher.mode.clone());
        let agent = launcher.agent;
        if !isolated {
            return self.start_agent(&project.id, project.path.clone(), &text, (agent, chat), &mode, window, cx);
        }
        if let Some(l) = self.launcher.as_mut() {
            l.busy = true;
            l.error = None;
        }
        cx.notify();
        let task_name = if text.is_empty() { "agent".to_string() } else { text.clone() };
        let (path, id) = (project.path.clone(), project.id.clone());
        cx.spawn_in(window, async move |this, cx| {
            let made =
                cx.background_executor().spawn(async move { crate::worktrees::create(&path, &id, &task_name) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(l) = this.launcher.as_mut() {
                    l.busy = false;
                }
                match made {
                    Ok(dir) => {
                        let dir = dir.to_string_lossy().into_owned();
                        this.start_agent(&project.id, dir, &text, (agent, chat), &mode, window, cx);
                    }
                    Err(error) => {
                        if let Some(l) = this.launcher.as_mut() {
                            l.error = Some(format!("Copie isolée impossible : {error}"));
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn start_agent(
        &mut self,
        project_id: &str,
        cwd: String,
        text: &str,
        (agent, chat): (AgentKind, bool),
        mode: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_project = Some(project_id.to_string());
        self.new_tab(project_id, agent_start(&cwd, text, chat, mode, agent), window, cx);
        if chat
            && !text.is_empty()
            && let Some(PaneView::Chat(chat)) =
                self.current_tab().and_then(|t| self.panes.get(&t.active_pane)).map(|p| p.view.clone())
        {
            chat.update(cx, |chat, cx| chat.send(text, cx));
        }
        if let Some(launcher) = &self.launcher {
            launcher.task.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.schedule_save(cx);
    }

    /// Every agent of every project, in the sidebar's order.
    fn entries(&self, cx: &mut Context<Self>) -> Vec<Entry> {
        let mut entries = Vec::new();
        for project in self.projects.list() {
            for pane_id in self.pane_order.get(&project.id).into_iter().flatten() {
                let Some(pane) = self.panes.get(pane_id) else { continue };
                let Some(agent) = pane.agent.clone() else { continue };
                let chat = match &pane.view {
                    PaneView::Chat(chat) => Some(chat.clone()),
                    PaneView::Terminal(_) => None,
                };
                let digest = chat.as_ref().map(|c| c.update(cx, |chat, cx| chat.digest(cx)));
                entries.push(Entry {
                    pane_id: pane.id.clone(),
                    project_id: project.id.clone(),
                    title: pane.label(),
                    project: project.name.clone(),
                    agent,
                    chat,
                    digest,
                });
            }
        }
        entries
    }

    /// The agents by what they need: waiting on you, to review, at work, at rest.
    fn sorted_entries(&self, cx: &mut Context<Self>) -> [Vec<Entry>; 4] {
        let changes = |id: &str| self.branches.get(id).map(|b| b.changes).unwrap_or(0);
        let mut sorted: [Vec<Entry>; 4] = Default::default();
        for entry in self.entries(cx) {
            let edited = entry.digest.as_ref().is_some_and(|d| !d.edits.is_empty());
            let at = match entry.agent.state {
                AgentState::Blocked => 0,
                AgentState::Done => 1,
                AgentState::Idle if edited && changes(&entry.project_id) > 0 => 1,
                AgentState::Working => 2,
                _ => 3,
            };
            sorted[at].push(entry);
        }
        sorted
    }

    /// How many agents each part of the home screen lists: waiting, to review, at work.
    #[cfg(feature = "headless")]
    pub(super) fn home_counts(&self, cx: &mut Context<Self>) -> (usize, usize, usize) {
        let [waiting, review, running, _] = self.sorted_entries(cx);
        (waiting.len(), review.len(), running.len())
    }

    /// The home screen's Autoriser (or Refuser) on the first waiting chat; false when none asks.
    #[cfg(feature = "headless")]
    pub(super) fn answer_from_home(&self, allow: bool, cx: &mut Context<Self>) -> bool {
        let [waiting, ..] = self.sorted_entries(cx);
        let Some((chat, prompt)) =
            waiting.into_iter().find_map(|e| Some((e.chat?, e.digest?.prompt.filter(|p| !p.question)?)))
        else {
            return false;
        };
        chat.update(cx, |chat, cx| chat.answer_prompt(&prompt.request_id, allow, cx));
        true
    }

    /// The home screen's box, filled and sent: a chat on `text`, in an isolated copy when asked.
    #[cfg(feature = "headless")]
    pub(super) fn launch_from_home(&mut self, text: &str, isolated: bool, window: &mut Window, cx: &mut Context<Self>) {
        let launcher = self.launcher(window, cx);
        launcher.chat = true;
        launcher.isolated = isolated;
        let task = launcher.task.clone();
        task.update(cx, |state, cx| state.set_value(text.to_string(), window, cx));
        self.launch(window, cx);
    }

    pub(super) fn render_home(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.launcher(window, cx);
        let [waiting, review, running, resting] = self.sorted_entries(cx);

        let launcher = self.render_launcher(cx);
        let waiting_rows: Vec<AnyElement> = waiting.iter().map(|e| self.render_waiting(e, cx)).collect();
        let review_rows: Vec<AnyElement> = review.iter().map(|e| self.render_review_row(e, cx)).collect();
        let running_rows: Vec<AnyElement> = running.iter().map(|e| self.render_running(e, cx)).collect();
        let resting_rows: Vec<AnyElement> = resting.iter().map(|e| self.render_resting(e, cx)).collect();
        let none = waiting_rows.is_empty() && review_rows.is_empty() && running_rows.is_empty();

        div()
            .id("home")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(880.))
                    .gap(px(26.))
                    .px(px(28.))
                    .pt(px(28.))
                    .pb(px(40.))
                    .child(launcher)
                    .children(self.render_next_schedule(cx))
                    .child(
                        section("T'attendent", waiting_rows.len(), theme::waiting())
                            .children(waiting_rows)
                            .when(waiting.is_empty(), |d| {
                                d.child(empty_line("Personne ne t'attend. Tes agents avancent seuls."))
                            }),
                    )
                    .child(
                        section("À relire", review_rows.len(), theme::done())
                            .children(review_rows)
                            .when(review.is_empty(), |d| d.child(empty_line("Rien à relire pour l'instant."))),
                    )
                    .when(!running_rows.is_empty() || none, |d| {
                        d.child(
                            section("En cours", running_rows.len(), theme::working())
                                .children(running_rows)
                                .when(running.is_empty(), |d| d.child(empty_line("Aucun agent au travail."))),
                        )
                    })
                    .when(!resting_rows.is_empty(), |d| {
                        d.child(section("Au repos", resting_rows.len(), theme::muted()).children(resting_rows))
                    }),
            )
            .into_any_element()
    }

    fn render_launcher(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Some(launcher) = &self.launcher else { return div().into_any_element() };
        let project_id =
            launcher.project.clone().filter(|p| self.projects.get(p).is_some()).or(self.active_project.clone());
        let project_name = project_id.as_ref().and_then(|id| self.projects.get(id)).map(|p| p.name.clone());
        let projects: Vec<(String, String)> =
            self.projects.list().iter().map(|p| (p.id.clone(), p.name.clone())).collect();
        let entity = cx.entity();
        let mode = launcher.mode.clone();
        let busy = launcher.busy;
        let agent = launcher.agent;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Que veux-tu confier à {} ?", agent.label())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .pt(px(14.))
                    .pb(px(12.))
                    .pl(px(16.))
                    .pr(px(14.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(theme::line_strong())
                    .bg(theme::surface())
                    .child(Textarea::new(&launcher.task).appearance(false).text_size(px(14.5)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(framed({
                                let e = entity.clone();
                                let current = project_id.clone();
                                menu_chip("launch-project", format!("Projet : {}", project_name.unwrap_or_else(|| "aucun".into())))
                                    .dropdown_menu(move |mut menu, _, _| {
                                        for (id, name) in &projects {
                                            let (e, id) = (e.clone(), id.clone());
                                            let checked = current.as_deref() == Some(id.as_str());
                                            menu = menu.item(PopupMenuItem::new(name.clone()).checked(checked).on_click(
                                                move |_, _, cx| {
                                                    e.update(cx, |this, cx| {
                                                        if let Some(l) = this.launcher.as_mut() {
                                                            l.project = Some(id.clone());
                                                        }
                                                        cx.notify();
                                                    })
                                                },
                                            ));
                                        }
                                        menu
                                    })
                                    .into_any_element()
                            }))
                            .child(framed({
                                let e = entity.clone();
                                menu_chip("launch-agent", format!("Agent : {}", agent.label())).dropdown_menu(move |mut menu, _, _| {
                                    for kind in AgentKind::ALL {
                                        let e = e.clone();
                                        menu = menu.item(PopupMenuItem::new(kind.label()).checked(agent == kind).on_click(
                                            move |_, _, cx| {
                                                e.update(cx, |this, cx| {
                                                    if let Some(l) = this.launcher.as_mut() {
                                                        l.agent = kind;
                                                    }
                                                    AgentSettings::update(|s| s.agent = kind);
                                                    cx.notify();
                                                })
                                            },
                                        ));
                                    }
                                    menu
                                })
                                .into_any_element()
                            }))
                            .child(chip("launch-view", if launcher.chat { "En chat" } else { "Dans un terminal" }, false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(l) = this.launcher.as_mut() {
                                        l.chat = !l.chat;
                                    }
                                    cx.notify();
                                }),
                            ))
                            // Claude's permission modes; the other agents offer their own modes in the chat.
                            .when(agent.is_claude(), |d| d.child(framed({
                                let e = entity.clone();
                                menu_chip("launch-mode", mode_label(&mode).to_string()).dropdown_menu(move |mut menu, _, _| {
                                    for (value, label, _) in PERMISSION_MODES {
                                        // "Tout autoriser" is asked for in the chat, with its warning.
                                        if value == "bypassPermissions" {
                                            continue;
                                        }
                                        let e = e.clone();
                                        menu = menu.item(PopupMenuItem::new(label).checked(mode == value).on_click(
                                            move |_, _, cx| {
                                                e.update(cx, |this, cx| {
                                                    if let Some(l) = this.launcher.as_mut() {
                                                        l.mode = value.to_string();
                                                    }
                                                    cx.notify();
                                                })
                                            },
                                        ));
                                    }
                                    menu
                                })
                                .into_any_element()
                            })))
                            .child(
                                chip("launch-isolated", "Dans une copie isolée du dépôt", launcher.isolated)
                                    .tooltip(|window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            "Un worktree git sur sa propre branche : l'agent ne touche pas à ta copie de travail.",
                                        )
                                        .build(window, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(l) = this.launcher.as_mut() {
                                            l.isolated = !l.isolated;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(div().flex_1())
                            .child(
                                button("launch", if busy { "Copie en cours…" } else { "Lancer l'agent" }, ButtonTone::Primary)
                                    .h(px(30.))
                                    .when(busy || project_id.is_none(), |d| d.opacity(0.6))
                                    .on_click(cx.listener(|this, _, window, cx| this.launch(window, cx))),
                            ),
                    )
                    .when_some(launcher.error.clone(), |d, error| {
                        d.child(div().text_size(px(12.5)).text_color(theme::danger_text()).child(error))
                    }),
            )
            .into_any_element()
    }

    fn open_entry(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_pane(pane_id, window, cx);
    }

    fn render_waiting(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let prompt = entry.digest.as_ref().and_then(|d| d.prompt.clone());
        let message = entry.agent.msg.as_deref().map(agent_status::message_text).map(String::from);
        let (text, code) = match &prompt {
            Some(p) if p.question => (p.title.clone(), (!p.detail.is_empty()).then(|| p.detail.clone())),
            Some(p) => (p.title.clone(), (!p.detail.is_empty()).then(|| p.detail.clone())),
            None => (entry.agent.state_text().to_string(), message),
        };
        let pane_id = entry.pane_id.clone();
        let actions: Vec<AnyElement> = match (&prompt, &entry.chat) {
            (Some(p), Some(chat)) if !p.question => {
                let (allow, deny) = (chat.clone(), chat.clone());
                let (id1, id2) = (p.request_id.clone(), p.request_id.clone());
                vec![
                    button(SharedString::from(format!("allow-{pane_id}")), "Autoriser", ButtonTone::Primary)
                        .h(px(30.))
                        .on_click(move |_, _, cx| allow.update(cx, |chat, cx| chat.answer_prompt(&id1, true, cx)))
                        .into_any_element(),
                    button(SharedString::from(format!("deny-{pane_id}")), "Refuser", ButtonTone::Secondary)
                        .h(px(30.))
                        .on_click(move |_, _, cx| deny.update(cx, |chat, cx| chat.answer_prompt(&id2, false, cx)))
                        .into_any_element(),
                ]
            }
            _ => {
                let open = pane_id.clone();
                vec![
                    button(
                        SharedString::from(format!("answer-{pane_id}")),
                        if prompt.as_ref().is_some_and(|p| p.question) { "Répondre" } else { "Ouvrir" },
                        ButtonTone::Secondary,
                    )
                    .h(px(30.))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_entry(&open, window, cx)))
                    .into_any_element(),
                ]
            }
        };
        card_row(&entry.pane_id, theme::tint(theme::waiting(), 0.06), theme::tint(theme::waiting(), 0.35))
            .child(sidebar::status_glyph(&format!("home-{}", entry.pane_id), entry.agent.state, entry.agent.kind))
            .child(self.entry_text(entry, text, code, cx))
            .children(actions)
            .into_any_element()
    }

    fn render_review_row(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let digest = entry.digest.clone().unwrap_or_default();
        let text = digest.last_text.clone().unwrap_or_else(|| "Terminé".into());
        let files = digest.edits.len();
        let (project, pane_id) = (entry.project_id.clone(), entry.pane_id.clone());
        card_row(&entry.pane_id, theme::surface(), theme::line())
            .child(sidebar::status_glyph(&format!("home-{}", entry.pane_id), AgentState::Done, None))
            .child(self.entry_text(entry, text, None, cx))
            .when(files > 0, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.5))
                        .text_color(theme::muted())
                        .child(format!("{files} fichier{}", if files > 1 { "s" } else { "" })),
                )
                .child(diff_counts(digest.lines_added(), digest.lines_removed()))
            })
            .child(
                button(SharedString::from(format!("review-{}", entry.pane_id)), "Relire", ButtonTone::Primary)
                    .h(px(30.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_project = Some(project.clone());
                        this.review_agent = Some(pane_id.clone());
                        this.open_review(window, cx);
                    })),
            )
            .child({
                let open = entry.pane_id.clone();
                button(SharedString::from(format!("open-{}", entry.pane_id)), "Ouvrir", ButtonTone::Secondary)
                    .h(px(30.))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_entry(&open, window, cx)))
            })
            .into_any_element()
    }

    fn render_running(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let digest = entry.digest.clone().unwrap_or_default();
        let text = digest
            .current_step()
            .or(digest.last_text.clone())
            .or_else(|| entry.agent.children.first().and_then(|c| c.title.clone()))
            .unwrap_or_else(|| "Travaille…".into());
        let total = digest.todos.len();
        let done = digest.todos_done();
        let elapsed = entry.agent.since.elapsed().as_secs();
        let subagents = entry.agent.children.len();
        card_row(&entry.pane_id, theme::surface(), theme::line())
            .child(sidebar::status_glyph(&format!("home-{}", entry.pane_id), AgentState::Working, None))
            .child(self.entry_text(entry, text, None, cx))
            .when(total > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .w(px(150.))
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(theme::muted())
                                .child(format!("Étape {} sur {total}", (done + 1).min(total))),
                        )
                        .child(progress(done as f32 / total as f32, theme::working())),
                )
            })
            .when(subagents > 0 && total == 0, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.5))
                        .text_color(theme::muted())
                        .child(format!("{subagents} sous-agent{}", if subagents > 1 { "s" } else { "" })),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(84.))
                    .text_right()
                    .text_size(px(12.5))
                    .text_color(theme::muted())
                    .child(sidebar::format_duration(elapsed)),
            )
            .into_any_element()
    }

    fn render_resting(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let text = entry
            .digest
            .as_ref()
            .and_then(|d| d.last_text.clone())
            .unwrap_or_else(|| entry.agent.state_text().to_string());
        card_row(&entry.pane_id, transparent_black(), theme::line())
            .child(sidebar::status_glyph(&format!("home-{}", entry.pane_id), entry.agent.state, entry.agent.kind))
            .child(self.entry_text(entry, text, None, cx))
            .into_any_element()
    }

    /// A row's middle: the agent's title and project, then what it's at.
    fn entry_text(
        &self,
        entry: &Entry,
        text: String,
        code: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open = entry.pane_id.clone();
        div()
            .id(SharedString::from(format!("home-open-{}", entry.pane_id)))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.open_entry(&open, window, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_w_0()
                    .children(icons::agent_logo(&entry.agent.app).map(|logo| logo.size(px(14.))))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(entry.title.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.5))
                            .text_color(theme::muted())
                            .child(entry.project.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_1p5()
                    .min_w_0()
                    .text_size(px(13.))
                    .text_color(theme::muted())
                    .child(div().flex_shrink_0().child(text))
                    .when_some(code, |d, code| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::mono_family())
                                .text_color(theme::fg())
                                .child(code),
                        )
                    }),
            )
    }
}

fn section(label: &'static str, count: usize, color: Hsla) -> Div {
    div().flex().flex_col().gap_2().child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(label.to_uppercase()),
            )
            .child(sidebar::count_badge(count, color)),
    )
}

fn card_row(id: &str, bg: Hsla, border: Hsla) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("home-row-{id}")))
        .flex()
        .items_center()
        .gap_3()
        .py(px(11.))
        .pl(px(14.))
        .pr(px(12.))
        .rounded(px(12.))
        .bg(bg)
        .border_1()
        .border_color(border)
}

fn empty_line(text: &'static str) -> impl IntoElement {
    div()
        .px(px(14.))
        .py(px(12.))
        .rounded(px(12.))
        .border_1()
        .border_dashed()
        .border_color(theme::line_strong())
        .text_size(px(13.))
        .text_color(theme::muted())
        .child(text)
}

/// `+12 -3`, in the diff colors.
pub(super) fn diff_counts(added: usize, removed: usize) -> impl IntoElement {
    div()
        .flex()
        .flex_shrink_0()
        .gap_2()
        .font_family(theme::mono_family())
        .text_size(px(12.5))
        .child(div().text_color(theme::done()).child(format!("+{added}")))
        .child(div().text_color(theme::danger()).child(format!("-{removed}")))
}

/// A thin bar filled to `fraction`.
pub(super) fn progress(fraction: f32, color: Hsla) -> impl IntoElement {
    div()
        .h(px(5.))
        .w_full()
        .rounded_full()
        .bg(theme::line())
        .overflow_hidden()
        .child(div().h_full().rounded_full().bg(color).w(relative(fraction.clamp(0., 1.))))
}

/// How `kind` on `text` starts in `cwd`: a chat (the text is sent once it's open), or the agent's
/// command line in a terminal with the text as its prompt; Claude in permission `mode`.
pub(super) fn agent_start(cwd: &str, text: &str, chat: bool, mode: &str, kind: AgentKind) -> PaneStart {
    let mut args = Vec::new();
    if kind.is_claude() && mode != "default" {
        args.extend(["--permission-mode".to_string(), mode.to_string()]);
    }
    if chat {
        return PaneStart::Chat {
            agent: Some(SavedAgent { kind, session_id: None, cwd: cwd.to_string(), args }),
            not_before: None,
        };
    }
    let (program, prompt_flag) = match agents::acp::profile(kind) {
        Some(profile) => (profile.terminal, profile.terminal_prompt),
        None => ("claude", None),
    };
    let then = if cfg!(windows) { ";" } else { " &&" };
    let mut command = format!("cd {}{then} {program}", shell_quote(cwd));
    for arg in &args {
        command.push(' ');
        command.push_str(&shell_quote(arg));
    }
    if !text.is_empty() {
        if let Some(flag) = prompt_flag {
            command.push(' ');
            command.push_str(flag);
        }
        command.push(' ');
        command.push_str(&shell_quote(text));
    }
    PaneStart::Shell(Some(command))
}

/// A toggle on the launcher's row (and the scheduled task's form): accent when on.
pub(super) fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(7.))
        .border_1()
        .cursor_pointer()
        .text_size(px(12.5))
        .when(on, |d| d.border_color(theme::tint(theme::accent(), 0.45)).text_color(theme::accent()))
        .when(!on, |d| d.border_color(theme::line()).text_color(theme::muted()))
        .hover(|d| d.bg(theme::panel_2()))
        .child(label.into())
}

/// A dropdown's button, drawn like the chips.
pub(super) fn menu_chip(id: &'static str, label: String) -> gpui_kit::component::button::Button {
    gpui_kit::component::button::Button::new(id).ghost().small().label(label).text_color(theme::muted())
}

/// The frame around a `menu_chip`.
pub(super) fn framed(button: AnyElement) -> Div {
    div().flex().items_center().h(px(28.)).rounded(px(7.)).border_1().border_color(theme::line()).child(button)
}

/// Quoted for the shell the terminal runs (POSIX shells; PowerShell on Windows).
fn shell_quote(text: &str) -> String {
    if cfg!(windows) { format!("'{}'", text.replace('\'', "''")) } else { format!("'{}'", text.replace('\'', "'\\''")) }
}
