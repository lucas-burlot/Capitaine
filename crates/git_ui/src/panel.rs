//! The Git panel on the right: branch and remote, commit box (with Claude writing the message),
//! staged / unstaged / conflicted changes, the merge or rebase in progress, and the stashes.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::diff_view::DiffRequest;
use git::{Branch, Change, ChangeKind, GitResult, MergeDone, MergePreview, RepoStatus, Side, Stash, StashPart};
use store::ui_state::UiState;
use ui::widgets::{pill, small_icon_button};
use ui::{icons, theme};

pub enum GitPanelEvent {
    OpenDiff(Box<DiffRequest>),
    /// The repository moved (commit, switch…): the sidebar's branch line should follow.
    Changed,
    /// A message for Claude about this branch's pull request (failed checks, reviewers' comments).
    SendToClaude(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Area {
    Conflict,
    Staged,
    Unstaged,
}

/// An AI conflict resolution: being made, ready for review, or failed.
#[derive(Clone)]
enum Resolution {
    Working,
    Ready(String, String),
    Failed(String),
}

/// "Merger source dans target ?": what it brings, and the fast-forward choice.
#[derive(Clone)]
struct MergeDialog {
    source: String,
    target: String,
    /// None while it's being read.
    preview: Option<Result<MergePreview, String>>,
    fast_forward: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Nothing,
    Push,
    Sync,
}

pub struct GitPanel {
    cwd: String,
    status: Option<RepoStatus>,
    /// The folder isn't in a git repository.
    not_a_repo: bool,
    loaded: bool,
    busy: Option<&'static str>,
    message: Option<(bool, String)>,
    commit_input: Entity<TextareaState>,
    generating: bool,
    stashes: Vec<Stash>,
    closed_sections: HashSet<&'static str>,
    branch_picker: Option<(Entity<InputState>, Vec<Branch>)>,
    /// The picker lists where the current branch can be merged into.
    merge_into: bool,
    merge: Option<MergeDialog>,
    /// The last merge, while its follow-up (push, delete the branch) is offered.
    merged: Option<MergeDone>,
    stash_form: Option<(Entity<InputState>, bool)>,
    resolutions: HashMap<String, Resolution>,
    commit_menu: bool,
    /// Stashes whose files are listed.
    expanded_stash: HashSet<String>,
    /// Changes listed as a tree of folders (remembered across launches).
    tree: bool,
    /// Folders folded in the tree, as `<area>:<path>`.
    collapsed: HashSet<String>,
    visible: bool,
    pr_panel: pull_request::PrPanel,
    _subscriptions: Vec<Subscription>,
    _poll: Task<()>,
}

impl EventEmitter<GitPanelEvent> for GitPanel {}

mod branches;
mod changes;
mod commit;
mod conflicts;
mod merge;
mod pull_request;
mod stash;
mod tree;

// What the end-to-end test and the screenshots tool drive the panel with.
#[cfg(feature = "headless")]
mod hooks;

use tree::{Node, area_key, build_tree, folder_paths};

const POLL: Duration = Duration::from_secs(3);
/// Background `git fetch`, so the panel knows when there is something to pull.
const FETCH_EVERY: u32 = 60;

fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(at) => (&path[at + 1..], &path[..at]),
        None => (path, ""),
    }
}

fn kind_color(kind: ChangeKind) -> Hsla {
    match kind {
        ChangeKind::Added | ChangeKind::Untracked => theme::done(),
        ChangeKind::Deleted => theme::danger(),
        ChangeKind::Conflict => theme::waiting(),
        ChangeKind::Renamed | ChangeKind::Copied => theme::working(),
        _ => theme::warning(),
    }
}

impl GitPanel {
    pub fn new(cwd: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let commit_input = cx.new(|cx| {
            TextareaState::new(window, cx).auto_grow(2, 8).placeholder(if cfg!(target_os = "macos") {
                "Message de commit (⌘Entrée pour commiter)"
            } else {
                "Message de commit (Ctrl+Entrée pour commiter)"
            })
        });
        let subscription = cx.subscribe_in(&commit_input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { secondary: true, .. } = event {
                this.commit(After::Nothing, window, cx);
            }
        });
        let poll = cx.spawn(async move |this, cx| {
            let mut tick = 0u32;
            loop {
                let visible = this.update(cx, |this, _| this.visible).unwrap_or(false);
                if visible {
                    if tick % FETCH_EVERY == FETCH_EVERY - 1 {
                        let _ = this.update(cx, |this, cx| this.background_fetch(cx));
                    }
                    if tick % pull_request::PR_EVERY == pull_request::PR_EVERY - 1 {
                        let _ = this.update(cx, |this, cx| this.refresh_pr(cx));
                    }
                    if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                        break;
                    }
                    tick += 1;
                }
                cx.background_executor().timer(POLL).await;
            }
        });
        let mut this = Self {
            cwd,
            status: None,
            not_a_repo: false,
            loaded: false,
            busy: None,
            message: None,
            commit_input,
            generating: false,
            stashes: Vec::new(),
            closed_sections: HashSet::new(),
            branch_picker: None,
            merge_into: false,
            merge: None,
            merged: None,
            stash_form: None,
            resolutions: HashMap::new(),
            commit_menu: false,
            expanded_stash: HashSet::new(),
            tree: UiState::load().git_tree,
            collapsed: HashSet::new(),
            visible: false,
            pr_panel: Default::default(),
            _subscriptions: vec![subscription],
            _poll: poll,
        };
        this.refresh(cx);
        this
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible && !self.visible {
            self.refresh(cx);
            self.refresh_pr(cx);
        }
        self.visible = visible;
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let (status, stashes) = cx
                .background_executor()
                .spawn(async move {
                    let status = git::status(&cwd);
                    let stashes = status.as_ref().map(|s| git::stashes(&s.repo_root)).unwrap_or_default();
                    (status, stashes)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let changed = this.status != status;
                this.not_a_repo = status.is_none();
                this.loaded = true;
                this.status = status;
                this.stashes = stashes;
                // Another branch, or the first look: its pull request.
                let branch = this.status.as_ref().and_then(|s| s.branch.clone());
                if this.visible && (changed && branch != this.pr_panel_branch()) {
                    this.refresh_pr(cx);
                }
                if changed {
                    cx.emit(GitPanelEvent::Changed);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn background_fetch(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.status.as_ref().filter(|s| s.has_remote).map(|s| s.repo_root.clone()) else { return };
        cx.background_executor()
            .spawn(async move {
                let _ = git::fetch(&root);
            })
            .detach();
    }

    fn root(&self) -> Option<String> {
        self.status.as_ref().map(|s| s.repo_root.clone())
    }

    /// Runs a git action in the background, then shows its outcome and refreshes.
    fn act(
        &mut self,
        label: &'static str,
        cx: &mut Context<Self>,
        action: impl FnOnce(&str) -> GitResult<String> + Send + 'static,
    ) {
        let Some(root) = self.root() else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(label);
        self.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { action(&root) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.message = Some(match result {
                    Ok(message) => (true, message),
                    Err(error) => (false, error),
                });
                this.refresh(cx);
                cx.emit(GitPanelEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    /// An action whose success needs no message (staging).
    fn quiet(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&str) -> GitResult<()> + Send + 'static) {
        let Some(root) = self.root() else { return };
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { action(&root) }).await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.message = Some((false, error));
                }
                this.refresh(cx);
            });
        })
        .detach();
    }
}

impl Render for GitPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.not_a_repo {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .p_4()
                .text_size(px(12.))
                .text_color(theme::muted())
                .child("Ce dossier n’est pas un dépôt git.")
                .into_any_element()
        } else if !self.loaded {
            div().flex().justify_center().p_4().child(Spinner::new()).into_any_element()
        } else {
            let status = self.status.clone().unwrap_or_default();
            let clean = status.staged.is_empty() && status.unstaged.is_empty() && status.conflicts.is_empty();
            div()
                .id("git-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pb_2()
                .children(self.render_pull_request(cx))
                .children(self.render_operation(cx))
                .children(self.render_merge_follow_up(cx))
                .child(self.render_commit_box(cx))
                .when_some(self.stash_form.clone(), |d, (input, untracked)| {
                    d.child(
                        div()
                            .mx_2()
                            .mb_2()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .rounded_md()
                            .border_1()
                            .border_color(theme::line())
                            .p_2()
                            .child(Input::new(&input).small())
                            .child(
                                div()
                                    .id("stash-untracked")
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .text_color(theme::muted())
                                    .child(
                                        div()
                                            .size(px(12.))
                                            .rounded_sm()
                                            .border_1()
                                            .border_color(theme::faint())
                                            .when(untracked, |d| d.bg(theme::accent()).border_color(theme::accent())),
                                    )
                                    .child("Inclure les nouveaux fichiers")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some((_, u)) = &mut this.stash_form {
                                            *u = !*u;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(
                                        pill("stash-save", "Stasher", true)
                                            .on_click(cx.listener(|this, _, _, cx| this.save_stash(Vec::new(), cx))),
                                    )
                                    .child(pill("stash-cancel", "Annuler", false).on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.stash_form = None;
                                            cx.notify();
                                        },
                                    ))),
                            ),
                    )
                })
                .children(self.render_section("conflicts", "Conflits", status.conflicts.clone(), Area::Conflict, cx))
                .children(self.render_section("staged", "Indexés", status.staged.clone(), Area::Staged, cx))
                .children(self.render_section("unstaged", "Modifications", status.unstaged.clone(), Area::Unstaged, cx))
                .when(clean, |d| {
                    d.child(
                        div().px_3().py_2().text_size(px(12.)).text_color(theme::faint()).child("Aucun changement."),
                    )
                })
                .when(status.truncated, |d| {
                    d.child(
                        div()
                            .px_3()
                            .py_1()
                            .text_size(px(11.))
                            .text_color(theme::faint())
                            .child("Liste tronquée : trop de fichiers modifiés."),
                    )
                })
                .children(self.render_stashes(cx))
                .into_any_element()
        };
        let header = if self.not_a_repo { div() } else { self.render_header(cx) };
        let picker = self.render_branch_picker(cx);
        let merge = self.render_merge_dialog(cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .children(picker)
            .children(merge)
            .when_some(self.busy, |d, label| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .text_size(px(12.))
                        .text_color(theme::muted())
                        .child(Spinner::new().xsmall())
                        .child(label),
                )
            })
            .when_some(self.message.clone(), |d, (ok, text)| {
                d.child(
                    div()
                        .id("git-message")
                        .mx_2()
                        .mt_1()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .map(|d| {
                            if ok {
                                d.text_color(theme::done()).bg(theme::done().opacity(0.08))
                            } else {
                                d.text_color(theme::danger_text()).bg(theme::danger().opacity(0.08))
                            }
                        })
                        .child(text)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.message = None;
                            cx.notify();
                        })),
                )
            })
            .child(body)
    }
}
