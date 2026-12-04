//! The Git panel on the right: branch and remote, commit box (with Claude writing the message),
//! staged / unstaged / conflicted changes, the merge or rebase in progress, and the stashes.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::git_ui::diff_view::DiffRequest;
use crate::git::{Branch, Change, ChangeKind, GitResult, MergeDone, MergePreview, RepoStatus, Side, Stash, StashPart};
use crate::store::ui_state::UiState;
use crate::ui::{icons, theme};

pub enum GitPanelEvent {
    OpenDiff(DiffRequest),
    /// The repository moved (commit, switch…): the sidebar's branch line should follow.
    Changed,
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
    _subscriptions: Vec<Subscription>,
    _poll: Task<()>,
}

impl EventEmitter<GitPanelEvent> for GitPanel {}

const POLL: Duration = Duration::from_secs(3);
/// Background `git fetch`, so the panel knows when there is something to pull.
const FETCH_EVERY: u32 = 60;

fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(at) => (&path[at + 1..], &path[..at]),
        None => (path, ""),
    }
}

/// Changes grouped by folder: folders first, then files, each sorted by name. Folders holding a
/// single folder are merged into one row (`src/renderer/src`).
#[derive(Clone, Debug, PartialEq)]
enum Node {
    Folder { name: String, path: String, children: Vec<Node>, changes: Vec<Change> },
    File(Change),
}

#[derive(Default)]
struct Dir {
    dirs: std::collections::BTreeMap<String, Dir>,
    files: Vec<Change>,
}

fn build_tree(changes: &[Change]) -> Vec<Node> {
    let mut root = Dir::default();
    for change in changes {
        let mut parts: Vec<&str> = change.path.split('/').collect();
        parts.pop();
        let mut dir = &mut root;
        for part in parts {
            dir = dir.dirs.entry(part.to_string()).or_default();
        }
        dir.files.push(change.clone());
    }
    convert(root, "")
}

fn convert(dir: Dir, prefix: &str) -> Vec<Node> {
    let mut nodes = Vec::new();
    for (segment, mut sub) in dir.dirs {
        let mut name = segment.clone();
        let mut path = if prefix.is_empty() { segment } else { format!("{prefix}/{segment}") };
        while sub.files.is_empty() && sub.dirs.len() == 1 {
            let (next_segment, next) = sub.dirs.pop_first().expect("one folder");
            name = format!("{name}/{next_segment}");
            path = format!("{path}/{next_segment}");
            sub = next;
        }
        let children = convert(sub, &path);
        let changes = children
            .iter()
            .flat_map(|c| match c {
                Node::File(change) => vec![change.clone()],
                Node::Folder { changes, .. } => changes.clone(),
            })
            .collect();
        nodes.push(Node::Folder { name, path, children, changes });
    }
    let mut files = dir.files;
    files.sort_by_key(|c| split_path(&c.path).0.to_lowercase());
    nodes.extend(files.into_iter().map(Node::File));
    nodes
}

fn folder_paths(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .flat_map(|n| match n {
            Node::Folder { path, children, .. } => std::iter::once(path.clone()).chain(folder_paths(children)).collect(),
            Node::File(_) => Vec::new(),
        })
        .collect()
}

fn area_key(area: Area) -> &'static str {
    match area {
        Area::Conflict => "c",
        Area::Staged => "s",
        Area::Unstaged => "u",
    }
}

fn kind_color(kind: ChangeKind) -> Hsla {
    match kind {
        ChangeKind::Added | ChangeKind::Untracked => theme::done(),
        ChangeKind::Deleted => theme::danger(),
        ChangeKind::Conflict => theme::waiting(),
        ChangeKind::Renamed | ChangeKind::Copied => theme::working(),
        _ => theme::hex(0xe5c07b),
    }
}

fn hover_action(id: impl Into<ElementId>, icon: &'static str, tooltip: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded_sm()
        .cursor_pointer()
        .text_color(theme::muted())
        .hover(|d| d.bg(theme::line()).text_color(theme::fg()))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tooltip).build(window, cx))
        .child(icons::icon(icon).size(px(13.)))
}

fn pill(id: impl Into<ElementId>, label: impl Into<SharedString>, accent: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(3.))
        .rounded_md()
        .cursor_pointer()
        .text_size(px(12.))
        .map(|d| if accent { d.bg(theme::accent().opacity(0.15)).text_color(theme::accent()).hover(|d| d.bg(theme::accent().opacity(0.25))) } else { d.text_color(theme::muted()).hover(|d| d.bg(theme::panel_2()).text_color(theme::fg())) })
        .child(label.into())
}

impl GitPanel {
    pub fn new(cwd: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let commit_input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 8).placeholder(if cfg!(target_os = "macos") { "Message de commit (⌘Entrée pour commiter)" } else { "Message de commit (Ctrl+Entrée pour commiter)" }));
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
            _subscriptions: vec![subscription],
            _poll: poll,
        };
        this.refresh(cx);
        this
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible && !self.visible {
            self.refresh(cx);
        }
        self.visible = visible;
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let (status, stashes) = cx
                .background_executor()
                .spawn(async move {
                    let status = crate::git::status(&cwd);
                    let stashes = status.as_ref().map(|s| crate::git::stashes(&s.repo_root)).unwrap_or_default();
                    (status, stashes)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let changed = this.status != status;
                this.not_a_repo = status.is_none();
                this.loaded = true;
                this.status = status;
                this.stashes = stashes;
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
                let _ = crate::git::fetch(&root);
            })
            .detach();
    }

    fn root(&self) -> Option<String> {
        self.status.as_ref().map(|s| s.repo_root.clone())
    }

    /// Runs a git action in the background, then shows its outcome and refreshes.
    fn act(&mut self, label: &'static str, cx: &mut Context<Self>, action: impl FnOnce(&str) -> GitResult<String> + Send + 'static) {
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

    fn stage(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.quiet(cx, move |root| crate::git::stage(root, &paths));
    }

    fn unstage(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.quiet(cx, move |root| crate::git::unstage(root, &paths));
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

    fn commit(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.commit_input.read(cx).value().to_string();
        let Some(status) = &self.status else { return };
        let all = status.staged.is_empty();
        let input = self.commit_input.clone();
        let Some(root) = self.root() else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("Commit…");
        self.message = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut text = crate::git::commit(&root, &message, all, false)?;
                    match after {
                        After::Nothing => {}
                        After::Push => text = format!("{text} · {}", crate::git::push(&root)?),
                        After::Sync => {
                            let (pulled, conflicts) = crate::git::pull(&root)?;
                            if conflicts {
                                return Ok(format!("{text} · {pulled}"));
                            }
                            text = format!("{text} · {}", crate::git::push(&root)?);
                        }
                    }
                    Ok::<_, String>(text)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match result {
                    Ok(text) => {
                        input.update(cx, |state, cx| state.set_value("", window, cx));
                        this.message = Some((true, text));
                    }
                    Err(error) => this.message = Some((false, error)),
                }
                this.refresh(cx);
                cx.emit(GitPanelEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    fn generate_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(status)) = (self.root(), &self.status) else { return };
        let all = status.staged.is_empty();
        self.generating = true;
        self.message = None;
        cx.notify();
        let input = self.commit_input.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async move { crate::git::ai::commit_message(&root, all) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.generating = false;
                match result {
                    Ok(text) => input.update(cx, |state, cx| state.set_value(text, window, cx)),
                    Err(error) => this.message = Some((false, error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_change(&mut self, change: &Change, area: Area, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        let path = change.path.clone();
        let (original, modified, area_label) = match area {
            Area::Staged => (Side::Head(change.orig_path.clone().unwrap_or(path.clone())), Side::Index(path.clone()), "indexé"),
            // The working copy holds the conflict markers to resolve.
            Area::Conflict => (Side::Head(path.clone()), Side::Worktree(path.clone()), "conflit"),
            Area::Unstaged if change.kind == ChangeKind::Untracked => (Side::Empty, Side::Worktree(path.clone()), "nouveau"),
            Area::Unstaged => (Side::Index(path.clone()), Side::Worktree(path.clone()), "modifié"),
        };
        let key = format!("{area_label}::{path}");
        let (name, _) = split_path(&path);
        cx.emit(GitPanelEvent::OpenDiff(DiffRequest { key, title: format!("{name} ({area_label})"), repo_root: root, path, original, modified, resolution: None }));
    }

    /// "Merger source dans target ?", as the branch picker opens it (the end-to-end test).
    #[cfg(feature = "headless")]
    pub fn start_merge(&mut self, source: &str, target: &str, cx: &mut Context<Self>) {
        self.open_merge(source.to_string(), target.to_string(), cx);
    }

    /// The confirmation's Merger button.
    #[cfg(feature = "headless")]
    pub fn confirm_merge(&mut self, cx: &mut Context<Self>) {
        self.run_merge(cx);
    }

    /// The follow-up's "Supprimer <branche>" button.
    #[cfg(feature = "headless")]
    pub fn delete_merged_branch(&mut self, cx: &mut Context<Self>) {
        self.delete_merged(cx);
    }

    #[cfg(feature = "headless")]
    /// The merge being confirmed: (commits it brings, can fast-forward), once read.
    pub fn merge_preview(&self) -> Option<Result<MergePreview, String>> {
        self.merge.as_ref()?.preview.clone()
    }

    #[cfg(feature = "headless")]
    /// The last merge, while its follow-up is offered.
    pub fn merged(&self) -> Option<MergeDone> {
        self.merged.clone()
    }

    #[cfg(feature = "headless")]
    pub fn status(&self) -> Option<RepoStatus> {
        self.status.clone()
    }

    #[cfg(feature = "headless")]
    /// The outcome last shown (ok, text).
    pub fn last_message(&self) -> Option<(bool, String)> {
        self.message.clone()
    }

    #[cfg(feature = "headless")]
    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    #[cfg(feature = "headless")]
    /// Opens the diff of the first change listed (the screenshot tool).
    pub fn open_first_change(&mut self, cx: &mut Context<Self>) {
        let Some(status) = self.status.clone() else { return };
        if let Some(change) = status.conflicts.first() {
            return self.open_change(change, Area::Conflict, cx);
        }
        if let Some(change) = status.unstaged.iter().find(|c| c.kind != ChangeKind::Untracked).or(status.unstaged.first()) {
            return self.open_change(change, Area::Unstaged, cx);
        }
        if let Some(change) = status.staged.first() {
            self.open_change(change, Area::Staged, cx);
        }
    }

    fn open_stash_file(&mut self, stash: &Stash, path: String, untracked: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        let reference = stash.reference.clone();
        let original = if untracked { Side::Empty } else { Side::Stash { reference: reference.clone(), part: StashPart::Base, path: path.clone() } };
        let modified = Side::Stash { reference, part: if untracked { StashPart::Untracked } else { StashPart::Changes }, path: path.clone() };
        let (name, _) = split_path(&path);
        cx.emit(GitPanelEvent::OpenDiff(DiffRequest { key: format!("stash:{}:{path}", stash.hash), title: format!("{name} (stash)"), repo_root: root, path, original, modified, resolution: None }));
    }

    fn resolve_with_ai(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        self.resolutions.insert(path.clone(), Resolution::Working);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let r = root.clone();
            let result = cx.background_executor().spawn(async move { crate::git::ai::resolve_conflict(&r, &p) }).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((content, explanation)) => {
                        this.resolutions.insert(path.clone(), Resolution::Ready(content.clone(), explanation));
                        this.review_resolution(&path, cx);
                    }
                    Err(error) => {
                        this.resolutions.insert(path.clone(), Resolution::Failed(error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn review_resolution(&mut self, path: &str, cx: &mut Context<Self>) {
        let (Some(root), Some(Resolution::Ready(content, explanation))) = (self.root(), self.resolutions.get(path).cloned()) else { return };
        if !explanation.is_empty() {
            self.message = Some((true, explanation));
        }
        let (name, _) = split_path(path);
        cx.emit(GitPanelEvent::OpenDiff(DiffRequest {
            key: format!("resolution::{path}"),
            title: format!("{name} (proposition de Claude)"),
            repo_root: root,
            path: path.to_string(),
            original: Side::Worktree(path.to_string()),
            modified: Side::Text(content.clone()),
            resolution: Some(content),
        }));
    }

    /// The resolution was accepted in its diff tab: write it and stage the file.
    pub fn accept_resolution(&mut self, path: String, content: String, cx: &mut Context<Self>) {
        self.resolutions.remove(&path);
        self.act("Application…", cx, move |root| crate::git::write_resolution(root, &path, &content).map(|_| format!("Résolution appliquée : {path}")));
    }

    pub fn reject_resolution(&mut self, path: String, cx: &mut Context<Self>) {
        self.resolutions.remove(&path);
        cx.notify();
    }

    fn open_branch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Changer de branche, ou nommer une nouvelle…"));
        let sub = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => {
                let query = input.read(cx).value().trim().to_string();
                let exact = this.branch_picker.as_ref().and_then(|(_, list)| list.iter().find(|b| b.name == query).cloned());
                match exact {
                    Some(branch) => this.switch_to(branch.name, cx),
                    None if !query.is_empty() => this.create_branch(query, cx),
                    None => {}
                }
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        self._subscriptions.push(sub);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.branch_picker = Some((input, Vec::new()));
        let Some(root) = self.root() else { return };
        cx.spawn(async move |this, cx| {
            let list = cx.background_executor().spawn(async move { crate::git::branches(&root).unwrap_or_default() }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some((_, branches)) = &mut this.branch_picker {
                    *branches = list;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks before merging `source` into `target`, with what it would bring.
    fn open_merge(&mut self, source: String, target: String, cx: &mut Context<Self>) {
        self.branch_picker = None;
        self.merge_into = false;
        self.merge = Some(MergeDialog { source: source.clone(), target: target.clone(), preview: None, fast_forward: UiState::load().merge_fast_forward });
        cx.notify();
        let Some(root) = self.root() else { return };
        cx.spawn(async move |this, cx| {
            let (s, t) = (source.clone(), target.clone());
            let preview = cx.background_executor().spawn(async move { crate::git::merge_preview(&root, &s, &t) }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dialog) = &mut this.merge
                    && dialog.source == source
                    && dialog.target == target
                {
                    dialog.preview = Some(preview);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn run_merge(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.merge.take() else { return };
        let Some(root) = self.root() else { return };
        let fast_forward = dialog.fast_forward;
        UiState::update(|s| s.merge_fast_forward = fast_forward);
        self.busy = Some("Merge…");
        self.message = None;
        self.merged = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { crate::git::merge_branch(&root, &dialog.source, &dialog.target, fast_forward) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(outcome) => {
                        this.message = Some((true, outcome.message));
                        this.merged = outcome.done;
                    }
                    Err(error) => this.message = Some((false, error)),
                }
                this.refresh(cx);
                cx.emit(GitPanelEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    /// After a merge: deletes the merged branch, and the remote branch it tracked.
    fn delete_merged(&mut self, cx: &mut Context<Self>) {
        let Some(done) = self.merged.clone() else { return };
        let Some(root) = self.root() else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("Suppression de la branche…");
        self.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let name = done.source.clone();
            let also_remote = done.source_upstream.is_some();
            let result = cx.background_executor().spawn(async move { crate::git::delete_branch(&root, &name, also_remote) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(message) => {
                        this.message = Some((true, message));
                        if let Some(merged) = &mut this.merged {
                            merged.deleted = true;
                        }
                    }
                    Err(error) => this.message = Some((false, error)),
                }
                this.refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn switch_to(&mut self, name: String, cx: &mut Context<Self>) {
        self.branch_picker = None;
        self.act("Changement de branche…", cx, move |root| crate::git::switch_branch(root, &name));
    }

    fn create_branch(&mut self, name: String, cx: &mut Context<Self>) {
        self.branch_picker = None;
        self.act("Création de la branche…", cx, move |root| crate::git::create_branch(root, &name, None));
    }

    fn open_stash_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Message du stash (optionnel)"));
        let sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save_stash(Vec::new(), cx);
            }
        });
        self._subscriptions.push(sub);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.stash_form = Some((input, true));
        cx.notify();
    }

    /// Stashes from the form, or (without it) the given paths alone, named after `label`.
    fn save_stash(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.save_stash_named(paths, String::new(), cx);
    }

    fn save_stash_named(&mut self, paths: Vec<String>, label: String, cx: &mut Context<Self>) {
        let (message, untracked) = match &self.stash_form {
            Some((input, untracked)) => (input.read(cx).value().to_string(), *untracked),
            None => (label, true),
        };
        self.stash_form = None;
        self.act("Stash…", cx, move |root| crate::git::stash_push(root, &message, untracked, &paths));
    }

    // ---- Rendering ------------------------------------------------------------------------

    fn render_header(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(status) = self.status.clone() else { return div() };
        let branch = status.branch.clone().unwrap_or_else(|| "HEAD détachée".into());
        let sync = if status.upstream.is_none() && status.branch.is_some() && status.has_remote {
            Some(pill("publish", "Publier", true).on_click(cx.listener(|this, _, _, cx| this.act("Publication…", cx, crate::git::push))).into_any_element())
        } else if status.ahead > 0 && status.behind > 0 {
            Some(
                pill("sync", format!("↓{} ↑{} Synchroniser", status.behind, status.ahead), true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act("Synchronisation…", cx, |root| {
                            let (pulled, conflicts) = crate::git::pull(root)?;
                            if conflicts {
                                return Ok(pulled);
                            }
                            Ok(format!("{pulled} · {}", crate::git::push(root)?))
                        })
                    }))
                    .into_any_element(),
            )
        } else {
            None
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_2()
            .border_b_1()
            .border_color(theme::line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("branch")
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(theme::panel_2()))
                            .tooltip({
                                let tip: SharedString = match &status.upstream {
                                    Some(u) => format!("Suit {u}\nClic : changer de branche ou en créer une").into(),
                                    None => "Pas de branche distante\nClic : changer de branche ou en créer une".into(),
                                };
                                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.merge_into = false;
                                this.merge = None;
                                if this.branch_picker.take().is_none() {
                                    this.open_branch_picker(window, cx);
                                }
                                cx.notify();
                            }))
                            .child(icons::icon("git-branch").size(px(13.)).text_color(theme::accent()))
                            .child(div().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(branch))
                            .child(icons::icon("chevron-down").size(px(11.))),
                    )
                    .when(status.upstream.is_some(), |d| {
                        d.child(pill("pull", format!("↓{}", status.behind), status.behind > 0).on_click(cx.listener(|this, _, _, cx| {
                            this.act("Récupération…", cx, |root| crate::git::pull(root).map(|(m, _)| m))
                        })))
                        .child(pill("push", format!("↑{}", status.ahead), status.ahead > 0).on_click(cx.listener(|this, _, _, cx| this.act("Envoi…", cx, crate::git::push))))
                    })
                    .child(hover_action("refresh", "refresh-cw", "Rafraîchir et récupérer les branches distantes (fetch)").on_click(cx.listener(|this, _, _, cx| {
                        if this.status.as_ref().is_some_and(|s| s.has_remote) {
                            this.act("Fetch…", cx, crate::git::fetch);
                        } else {
                            this.refresh(cx);
                        }
                    }))),
            )
            .children(sync)
    }

    fn render_branch_picker(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let (input, branches) = self.branch_picker.clone()?;
        let query = input.read(cx).value().trim().to_lowercase();
        let current = self.status.as_ref().and_then(|s| s.branch.clone());
        let merge_into = self.merge_into && current.is_some();
        let matches: Vec<Branch> = branches
            .iter()
            .filter(|b| query.is_empty() || b.name.to_lowercase().contains(&query))
            // "Merger dans…": the other local branches.
            .filter(|b| !merge_into || (!b.remote && !b.current))
            .take(40)
            .cloned()
            .collect();
        let exact = branches.iter().any(|b| b.name.to_lowercase() == query);
        let typed = input.read(cx).value().trim().to_string();
        let footer = current.clone().map(|current| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(theme::line())
                .text_size(px(11.))
                .text_color(theme::faint())
                .child(div().flex_1().truncate().child(if merge_into { format!("Merger {current} dans quelle branche ?") } else { "Clic : basculer · Entrée : créer".to_string() }))
                .child(
                    pill("merge-into", if merge_into { "Retour".to_string() } else { "Merger dans…".to_string() }, false)
                        .when(!merge_into, |d| d.child(icons::icon("git-merge").size(px(11.))))
                        .tooltip({
                            let tip: SharedString = format!("Merger {current} dans une autre branche").into();
                            move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.merge_into = !this.merge_into;
                            cx.notify();
                        })),
                )
        });
        Some(
            div()
                .mx_2()
                .mb_2()
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(theme::line())
                .bg(theme::panel_2())
                .child(div().p_1().child(Input::new(&input).small()))
                .when(!typed.is_empty() && !exact && !merge_into, |d| {
                    let name = typed.clone();
                    d.child(
                        div()
                            .id("create-branch")
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(theme::accent())
                            .hover(|d| d.bg(theme::line()))
                            .child(format!("+ Créer la branche « {typed} »"))
                            .on_click(cx.listener(move |this, _, _, cx| this.create_branch(name.clone(), cx))),
                    )
                })
                .child(div().id("branches").max_h(px(260.)).overflow_y_scroll().children(matches.into_iter().map(|branch| {
                    let name = branch.name.clone();
                    let merge = branch.name.clone();
                    let is_current = branch.current;
                    let target = current.clone().unwrap_or_default();
                    div()
                        .id(SharedString::from(format!("branch-{}", branch.name)))
                        .group("branch-row")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .hover(|d| d.bg(theme::line()))
                        .on_click(cx.listener({
                            let current = current.clone();
                            move |this, _, _, cx| match (&current, merge_into) {
                                (Some(current), true) => this.open_merge(current.clone(), name.clone(), cx),
                                _ => this.switch_to(name.clone(), cx),
                            }
                        }))
                        .child(icons::icon(if branch.remote { "globe" } else { "git-branch" }).size(px(11.)).text_color(if is_current { theme::accent() } else { theme::faint() }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().text_color(if is_current { theme::accent() } else { theme::fg() }).child(branch.name.clone()))
                                .child(div().truncate().text_size(px(11.)).text_color(theme::faint()).child(branch.subject.clone())),
                        )
                        .when(!is_current && current.is_some() && !merge_into, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("merge-{}", branch.name)))
                                    .invisible()
                                    .group_hover("branch-row", |d| d.visible())
                                    .px_1p5()
                                    .rounded_sm()
                                    .text_size(px(11.))
                                    .text_color(theme::muted())
                                    .hover(|d| d.bg(theme::panel()).text_color(theme::fg()))
                                    .tooltip({
                                        let tip: SharedString = format!("Merger {merge} dans {target}").into();
                                        move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                                    })
                                    .child("Merger")
                                    .on_click(cx.listener({
                                        let merge = branch.name.clone();
                                        let target = target.clone();
                                        move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.open_merge(merge.clone(), target.clone(), cx);
                                        }
                                    })),
                            )
                        })
                })))
                .when(matches_empty_hint(merge_into, &branches), |d| d.child(div().px_2().py_1().text_size(px(12.)).text_color(theme::faint()).child("Aucune autre branche locale.")))
                .children(footer),
        )
    }

    /// "Merger source dans target ?", with the commits it brings and the fast-forward choice.
    fn render_merge_dialog(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let dialog = self.merge.clone()?;
        let status = self.status.clone().unwrap_or_default();
        let switching = status.branch.as_deref() != Some(dialog.target.as_str());
        let uncommitted = status.staged.len() + status.conflicts.len() + status.unstaged.iter().filter(|c| c.kind != ChangeKind::Untracked).count();
        let blocked = (switching && uncommitted > 0) || status.operation.is_some();
        let preview = dialog.preview.clone();
        let up_to_date = matches!(preview, Some(Ok(p)) if p.commits == 0);
        let can_merge = matches!(preview, Some(Ok(_))) && !up_to_date && !blocked;
        let can_ff = matches!(preview, Some(Ok(p)) if p.can_fast_forward) && !up_to_date;
        let (source, target) = (dialog.source.clone(), dialog.target.clone());
        let summary = match &preview {
            None => "Lecture des commits…".to_string(),
            Some(Err(error)) => error.clone(),
            Some(Ok(_)) if up_to_date => format!("Rien à merger : {target} contient déjà tout {source}."),
            Some(Ok(p)) => format!("{} de {source} à intégrer.", if p.commits > 1 { format!("{} commits", p.commits) } else { "1 commit".into() }),
        };
        let warning = |text: String| {
            div()
                .flex()
                .gap_1p5()
                .rounded_sm()
                .border_1()
                .border_color(theme::waiting().opacity(0.3))
                .bg(theme::waiting().opacity(0.08))
                .px_2()
                .py_1p5()
                .text_size(px(12.))
                .text_color(theme::waiting())
                .child(icons::icon("triangle-alert").size(px(12.)).text_color(theme::waiting()))
                .child(div().min_w_0().child(text))
        };
        Some(
            div()
                .mx_2()
                .mb_2()
                .flex()
                .flex_col()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(theme::line())
                .bg(theme::panel_2())
                .p_3()
                .text_size(px(13.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(icons::icon("git-merge").size(px(14.)).text_color(theme::accent()))
                        .child(div().min_w_0().child(format!("Merger {source} dans {target}"))),
                )
                .child(div().text_size(px(12.)).text_color(if matches!(preview, Some(Err(_))) { theme::danger() } else { theme::muted() }).child(summary))
                .when(switching && !blocked, |d| d.child(div().text_size(px(12.)).text_color(theme::muted()).child(format!("Capitaine passera d’abord sur {target}."))))
                .when(status.operation.is_some(), |d| d.child(warning("Termine ou annule d’abord l’opération en cours.".into())))
                .when(status.operation.is_none() && switching && uncommitted > 0, |d| {
                    d.child(warning(format!("Il faut passer sur {target} : commite ou stashe d’abord tes {uncommitted} modification{} en cours.", if uncommitted > 1 { "s" } else { "" })))
                })
                .when(can_ff, |d| {
                    d.child(
                        div()
                            .id("merge-ff")
                            .flex()
                            .items_start()
                            .gap_2()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(theme::muted())
                            .child(div().mt(px(2.)).size(px(12.)).flex_shrink_0().rounded_sm().border_1().border_color(theme::faint()).when(dialog.fast_forward, |d| d.bg(theme::accent()).border_color(theme::accent())))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child("Avance rapide, sans commit de merge")
                                    .child(div().text_size(px(11.)).text_color(theme::faint()).child(format!("{target} n’a pas bougé depuis : ses commits suivront simplement ceux de {source}."))),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(dialog) = &mut this.merge {
                                    dialog.fast_forward = !dialog.fast_forward;
                                }
                                cx.notify();
                            })),
                    )
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_1()
                        .child(pill("merge-back", "Retour", false).on_click(cx.listener(|this, _, _, cx| {
                            this.merge = None;
                            cx.notify();
                        })))
                        .child(
                            pill("merge-confirm", "Merger", true)
                                .when(!can_merge, |d| d.opacity(0.4))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if can_merge {
                                        this.run_merge(cx);
                                    }
                                })),
                        ),
                ),
        )
    }

    /// After a merge: push the branch that received it, delete the merged one (and its remote
    /// branch). Goes once both are done, dismissed, or another branch is checked out.
    fn render_merge_follow_up(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let merged = self.merged.clone()?;
        let status = self.status.clone()?;
        if status.branch.as_deref() != Some(merged.target.as_str()) || status.operation.is_some() {
            return None;
        }
        let can_push = status.has_remote && (status.upstream.is_none() || status.ahead > 0);
        let can_delete = merged.source_is_local && !merged.deleted;
        if !can_push && !can_delete {
            return None;
        }
        let busy = self.busy.is_some();
        Some(
            div()
                .mx_2()
                .mt_2()
                .flex()
                .flex_col()
                .gap_1p5()
                .rounded_md()
                .border_1()
                .border_color(theme::done().opacity(0.3))
                .bg(theme::done().opacity(0.08))
                .px_2p5()
                .py_2()
                .text_size(px(12.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_1p5()
                        .text_color(theme::done())
                        .child(icons::icon("git-merge").size(px(13.)).text_color(theme::done()))
                        .child(div().flex_1().min_w_0().child(format!("{} mergée dans {}{}", merged.source, merged.target, if merged.deleted { " · branche supprimée" } else { "" })))
                        .child(hover_action("merge-dismiss", "close", "Fermer").on_click(cx.listener(|this, _, _, cx| {
                            this.merged = None;
                            cx.notify();
                        }))),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .pl(px(19.))
                        .when(can_push, |d| {
                            let tip: SharedString = match &status.upstream {
                                Some(u) => format!("Pousser vers {u}").into(),
                                None => "Publier la branche sur le dépôt distant".into(),
                            };
                            d.child(
                                pill("merge-push", format!("Pousser {}", merged.target), true)
                                    .when(busy, |d| d.opacity(0.5))
                                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                                    .on_click(cx.listener(|this, _, _, cx| this.act("Envoi…", cx, crate::git::push))),
                            )
                        })
                        .when(can_delete, |d| {
                            let label = match &merged.source_upstream {
                                Some(u) => format!("Supprimer {} (et {u})", merged.source),
                                None => format!("Supprimer {}", merged.source),
                            };
                            d.child(pill("merge-delete", label, false).when(busy, |d| d.opacity(0.5)).on_click(cx.listener(|this, _, _, cx| this.delete_merged(cx))))
                        }),
                ),
        )
    }

    fn render_operation(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let status = self.status.clone()?;
        let (operation, label) = status.operation.clone()?;
        let conflicts: Vec<String> = status.conflicts.iter().map(|c| c.path.clone()).collect();
        let remaining = conflicts.len();
        Some(
            div()
                .mx_2()
                .mt_2()
                .flex()
                .flex_col()
                .gap_1p5()
                .rounded_md()
                .border_1()
                .border_color(theme::waiting().opacity(0.4))
                .bg(theme::waiting().opacity(0.06))
                .px_2p5()
                .py_2()
                .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(format!("{} en cours", operation.label())))
                .child(div().truncate().text_size(px(11.)).text_color(theme::muted()).child(label))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .when(remaining > 0, |d| {
                            d.child(pill("resolve-all", "Résoudre avec l’IA", true).child(icons::icon("sparkles").size(px(12.)).text_color(theme::accent())).on_click(cx.listener(move |this, _, _, cx| {
                                for path in conflicts.clone() {
                                    if !this.resolutions.contains_key(&path) {
                                        this.resolve_with_ai(path, cx);
                                    }
                                }
                            })))
                        })
                        .child(pill("abort", "Annuler", false).on_click(cx.listener(|this, _, _, cx| this.act("Annulation…", cx, |root| crate::git::finish_operation(root, true).map(|(m, _)| m)))))
                        .child(
                            pill("continue", if operation == crate::git::Operation::Merge { "Créer le commit de fusion" } else { "Continuer" }, remaining == 0)
                                .when(remaining > 0, |d| d.opacity(0.5))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if remaining == 0 {
                                        this.act("Suite…", cx, |root| crate::git::finish_operation(root, false).map(|(m, _)| m));
                                    }
                                })),
                        ),
                ),
        )
    }

    fn render_commit_box(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(status) = &self.status else { return div() };
        let staged = status.staged.len();
        let changes = status.unstaged.len();
        let label = if staged > 0 { format!("Commiter ({staged})") } else if changes > 0 { format!("Tout commiter ({changes})") } else { "Commiter".into() };
        let disabled = (staged == 0 && changes == 0) || !status.conflicts.is_empty() || self.busy.is_some();
        let has_remote = status.has_remote;
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_2()
            .py_2()
            .child(
                div()
                    .relative()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::bg())
                    .when(self.generating, |d| d.border_color(theme::accent().opacity(0.5)))
                    .child(div().pb_5().child(Textarea::new(&self.commit_input).appearance(false).text_size(px(13.))))
                    .child(
                        div()
                            .absolute()
                            .bottom_1()
                            .right_1()
                            .child(if self.generating {
                                Spinner::new().xsmall().color(theme::accent()).into_any_element()
                            } else {
                                hover_action("generate", "sparkles", "Générer le message avec Claude").on_click(cx.listener(|this, _, window, cx| this.generate_message(window, cx))).into_any_element()
                            }),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .gap_1()
                    .child(
                        div()
                            .id("commit")
                            .flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .py_1()
                            .rounded_md()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .bg(theme::accent())
                            .text_color(theme::bg())
                            .map(|d| if disabled { d.opacity(0.4) } else { d.cursor_pointer().hover(|d| d.bg(theme::hex(0xe9cea4))) })
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !disabled {
                                    this.commit(After::Nothing, window, cx);
                                }
                            })),
                    )
                    .when(has_remote, |d| {
                        d.child(
                            div()
                                .id("commit-menu")
                                .flex()
                                .items_center()
                                .px_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(theme::accent())
                                .text_color(theme::bg())
                                .when(disabled, |d| d.opacity(0.4))
                                .child(icons::icon("chevron-down").size(px(12.)).text_color(theme::bg()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !disabled {
                                        this.commit_menu = !this.commit_menu;
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(self.commit_menu, |d| {
                        let item = |id: &'static str, label: &'static str, after: After| {
                            div()
                                .id(id)
                                .px_2()
                                .py_1()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .hover(|d| d.bg(theme::line()))
                                .child(label)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.commit_menu = false;
                                    this.commit(after, window, cx);
                                }))
                        };
                        d.child(
                            div()
                                .absolute()
                                .top_full()
                                .right_0()
                                .mt_1()
                                .w(px(200.))
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(theme::line())
                                .bg(theme::panel_2())
                                .shadow_lg()
                                .child(item("commit-push", "Commiter et pousser", After::Push))
                                .child(item("commit-sync", "Commiter et synchroniser", After::Sync)),
                        )
                    }),
            )
    }

    fn render_section(&mut self, key: &'static str, title: &'static str, changes: Vec<Change>, area: Area, cx: &mut Context<Self>) -> Option<Div> {
        if changes.is_empty() {
            return None;
        }
        let open = !self.closed_sections.contains(key);
        let paths: Vec<String> = changes.iter().map(|c| c.path.clone()).collect();
        let count = changes.len();
        let tree = self.tree.then(|| build_tree(&changes));
        let folders: Vec<String> = tree.as_deref().map(folder_paths).unwrap_or_default().into_iter().map(|p| format!("{}:{p}", area_key(area))).collect();
        let is_tree = self.tree;
        let header = div()
            .id(SharedString::from(format!("section-{key}")))
            .group("section")
            .flex()
            .items_center()
            .gap_1()
            .h(px(26.))
            .px_2()
            .cursor_pointer()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::muted())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.closed_sections.remove(key) {
                    this.closed_sections.insert(key);
                }
                cx.notify();
            }))
            .child(icons::icon(if open { "chevron-down" } else { "chevron-right" }).size(px(11.)))
            .child(title.to_uppercase())
            .child(div().rounded_full().bg(theme::line()).px_1p5().text_size(px(10.)).child(count.to_string()))
            .child(div().flex_1())
            .child(div().flex().invisible().group_hover("section", |d| d.visible()).when(!folders.is_empty(), |d| {
                d.child(hover_action(SharedString::from(format!("collapse-{key}")), "chevrons-up-down", "Replier tous les dossiers").on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.collapsed.extend(folders.clone());
                    cx.notify();
                })))
            })
            .child(hover_action(SharedString::from(format!("view-{key}")), if is_tree { "list" } else { "list-tree" }, if is_tree { "Afficher en liste" } else { "Afficher par dossiers" }).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.tree = !this.tree;
                let tree = this.tree;
                UiState::update(|s| s.git_tree = tree);
                cx.notify();
            })))
            .map(|d| match area {
                Area::Staged => d.child(hover_action("unstage-all", "minus", "Tout désindexer").on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.unstage(paths.clone(), cx);
                }))),
                Area::Unstaged => d
                    .child(hover_action("stash-all", "archive", "Mettre les modifications de côté (stash)…").on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_stash_form(window, cx);
                    })))
                    .child(hover_action("stage-all", "plus", "Tout indexer").on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.stage(paths.clone(), cx);
                    }))),
                Area::Conflict => d,
            }));
        let rows: Vec<AnyElement> = match (open, tree) {
            (false, _) => Vec::new(),
            (true, Some(nodes)) => self.render_nodes(&nodes, area, 0, cx),
            (true, None) => changes.iter().map(|c| self.render_change(c, area, None, cx)).collect(),
        };
        Some(div().flex().flex_col().child(header).children(rows))
    }

    fn render_nodes(&mut self, nodes: &[Node], area: Area, depth: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for node in nodes {
            match node {
                Node::File(change) => rows.push(self.render_change(change, area, Some(depth), cx)),
                Node::Folder { name, path, children, changes } => {
                    let key = format!("{}:{path}", area_key(area));
                    let expanded = !self.collapsed.contains(&key);
                    rows.push(self.render_folder(name, path, changes, area, depth, expanded, key, cx));
                    if expanded {
                        rows.extend(self.render_nodes(children, area, depth + 1, cx));
                    }
                }
            }
        }
        rows
    }

    #[allow(clippy::too_many_arguments)]
    fn render_folder(&mut self, name: &str, path: &str, changes: &[Change], area: Area, depth: usize, expanded: bool, key: String, cx: &mut Context<Self>) -> AnyElement {
        let paths: Vec<String> = changes.iter().map(|c| c.path.clone()).collect();
        let count = changes.len();
        let id = format!("folder-{key}");
        let folder = path.to_string();
        div()
            .id(SharedString::from(id))
            .group("folder")
            .flex()
            .items_center()
            .gap_1()
            .h(px(22.))
            .pl(px(10. + depth as f32 * 12.))
            .pr_1()
            .cursor_pointer()
            .text_size(px(12.))
            .hover(|d| d.bg(theme::panel_2()))
            .tooltip({
                let tip: SharedString = format!("{path}\n{count} fichier{s} modifié{s}", s = if count > 1 { "s" } else { "" }).into();
                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed.remove(&key) {
                    this.collapsed.insert(key.clone());
                }
                cx.notify();
            }))
            .child(icons::icon(if expanded { "chevron-down" } else { "chevron-right" }).size(px(11.)).text_color(theme::faint()))
            .child(crate::ui::file_icons::file_icon(name.rsplit('/').next().unwrap_or(name), true, expanded).size(px(14.)))
            .child(div().min_w_0().flex_1().truncate().text_color(theme::fg()).child(name.to_string()))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .invisible()
                    .group_hover("folder", |d| d.visible())
                    .map(|d| {
                        let (p1, p2) = (paths.clone(), paths.clone());
                        let id = |what: &str| SharedString::from(format!("{what}-{}-{folder}", area_key(area)));
                        match area {
                            Area::Staged => d.child(hover_action(id("unstage-dir"), "minus", "Désindexer le dossier").on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.unstage(p1.clone(), cx);
                            }))),
                            Area::Unstaged => d
                                .child(hover_action(id("stash-dir"), "archive", "Stasher ce dossier seul (le reste ne bouge pas)").on_click(cx.listener({
                                    let folder = folder.clone();
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.stash_form = None;
                                        this.save_stash_named(p2.clone(), folder.clone(), cx);
                                    }
                                })))
                                .child(hover_action(id("stage-dir"), "plus", "Indexer le dossier").on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.stage(p1.clone(), cx);
                                }))),
                            Area::Conflict => d.child(hover_action(id("resolved-dir"), "check", "Marquer tout le dossier comme résolu (indexer les fichiers tels quels)").on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.stage(p1.clone(), cx);
                            }))),
                        }
                    }),
            )
            .child(div().flex_shrink_0().w(px(18.)).text_right().text_size(px(11.)).text_color(theme::faint()).child(count.to_string()))
            .into_any_element()
    }

    /// One changed file; `depth` in the folder tree (indented, without its folder beside the name).
    fn render_change(&mut self, change: &Change, area: Area, depth: Option<usize>, cx: &mut Context<Self>) -> AnyElement {
        let (name, dir) = split_path(&change.path);
        let path = change.path.clone();
        let id = format!("{}-{}", match area {
            Area::Conflict => "c",
            Area::Staged => "s",
            Area::Unstaged => "u",
        }, change.path);
        let resolution = self.resolutions.get(&change.path).cloned();
        let open_change = change.clone();
        let markers = matches!(change.conflict_code.as_deref(), Some("UU") | Some("AA"));
        div()
            .id(SharedString::from(id))
            .group("change")
            .flex()
            .items_center()
            .when(depth.is_none(), |d| d.gap_1p5().pl(px(22.)))
            // In the tree: under the folder's chevron, the file's icon in place of its folder.
            .when_some(depth, |d, depth| d.gap_1().pl(px(10. + depth as f32 * 12.)).child(div().w(px(11.)).flex_shrink_0()).child(crate::ui::file_icons::file_icon(name, false, false).size(px(14.))))
            .h(px(if depth.is_some() { 22. } else { 24. }))
            .pr_1()
            .cursor_pointer()
            .text_size(px(12.))
            .hover(|d| d.bg(theme::panel_2()))
            .tooltip({
                let tip: SharedString = format!("{}{}\nClic : voir le diff", change.orig_path.as_ref().map(|o| format!("{o} → ")).unwrap_or_default(), change.path).into();
                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| this.open_change(&open_change, area, cx)))
            .child(
                div()
                    .min_w_0()
                    .when(depth.is_some(), |d| d.flex_1())
                    .flex_shrink(1.)
                    .truncate()
                    .text_color(if change.kind == ChangeKind::Deleted { theme::muted() } else { theme::fg() })
                    .when(change.kind == ChangeKind::Deleted, |d| d.line_through())
                    .child(name.to_string()),
            )
            .when(depth.is_none(), |d| d.child(div().min_w_0().flex_1().truncate().text_size(px(11.)).text_color(theme::faint()).child(dir.to_string())))
            .when_some(resolution, |d, r| {
                d.child(match r {
                    Resolution::Working => div().flex_shrink_0().child(Spinner::new().xsmall().color(theme::accent())).into_any_element(),
                    Resolution::Failed(error) => div()
                        .id(SharedString::from(format!("failed-{path}")))
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(theme::danger())
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("Résolution IA impossible : {error}")).build(window, cx))
                        .child("échec")
                        .into_any_element(),
                    Resolution::Ready(..) => {
                        let p = path.clone();
                        div()
                            .id(SharedString::from(format!("ready-{path}")))
                            .flex_shrink_0()
                            .px_1()
                            .rounded_sm()
                            .text_size(px(11.))
                            .text_color(theme::accent())
                            .hover(|d| d.bg(theme::line()))
                            .child("À relire")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.review_resolution(&p, cx);
                            }))
                            .into_any_element()
                    }
                })
            })
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .invisible()
                    .group_hover("change", |d| d.visible())
                    .map(|d| {
                        let (p1, p2, p3) = (path.clone(), path.clone(), path.clone());
                        match area {
                            Area::Staged => d.child(hover_action(SharedString::from(format!("unstage-{path}")), "minus", "Désindexer").on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.unstage(vec![p1.clone()], cx);
                            }))),
                            Area::Unstaged => d
                                .child(hover_action(SharedString::from(format!("stash-{path}")), "archive", "Stasher ce fichier seul (le reste ne bouge pas)").on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.stash_form = None;
                                    this.save_stash_named(vec![p2.clone()], p2.clone(), cx);
                                })))
                                .child(hover_action(SharedString::from(format!("stage-{path}")), "plus", "Indexer").on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.stage(vec![p1.clone()], cx);
                                }))),
                            Area::Conflict => d
                                .when(markers, |d| {
                                    d.child(hover_action(SharedString::from(format!("ai-{path}")), "sparkles", "Résoudre avec l’IA (tu valides la proposition avant qu’elle soit appliquée)").on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.resolve_with_ai(p3.clone(), cx);
                                    })))
                                })
                                .child(hover_action(SharedString::from(format!("ours-{path}")), "arrow-left", "Garder ma version (HEAD)").on_click(cx.listener({
                                    let p = path.clone();
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let p = p.clone();
                                        this.act("Résolution…", cx, move |root| crate::git::take_side(root, &p, false).map(|_| format!("Ta version gardée : {p}")));
                                    }
                                })))
                                .child(hover_action(SharedString::from(format!("theirs-{path}")), "arrow-right", "Garder la version entrante").on_click(cx.listener({
                                    let p = path.clone();
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let p = p.clone();
                                        this.act("Résolution…", cx, move |root| crate::git::take_side(root, &p, true).map(|_| format!("Version entrante gardée : {p}")));
                                    }
                                })))
                                .child(hover_action(SharedString::from(format!("resolved-{path}")), "check", "Marquer comme résolu (indexer le fichier tel quel)").on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.stage(vec![p2.clone()], cx);
                                }))),
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_1()
                    .text_size(px(11.))
                    .when_some(change.added.filter(|n| *n > 0), |d, n| d.child(div().text_color(theme::done()).child(format!("+{n}"))))
                    .when_some(change.removed.filter(|n| *n > 0), |d, n| d.child(div().text_color(theme::danger()).child(format!("−{n}"))))
                    .child(div().w(px(12.)).text_center().font_weight(FontWeight::SEMIBOLD).text_color(kind_color(change.kind)).child(change.kind.letter())),
            )
            .into_any_element()
    }

    fn render_stashes(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.stashes.is_empty() {
            return None;
        }
        let open = !self.closed_sections.contains("stash");
        let stashes = self.stashes.clone();
        let root = self.root().unwrap_or_default();
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("section-stash")
                        .flex()
                        .items_center()
                        .gap_1()
                        .h(px(26.))
                        .px_2()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::muted())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.closed_sections.remove("stash") {
                                this.closed_sections.insert("stash");
                            }
                            cx.notify();
                        }))
                        .child(icons::icon(if open { "chevron-down" } else { "chevron-right" }).size(px(11.)))
                        .child("STASH")
                        .child(div().rounded_full().bg(theme::line()).px_1p5().text_size(px(10.)).child(stashes.len().to_string())),
                )
                .when(open, |d| {
                    d.children(stashes.into_iter().map(|stash| {
                        let key = format!("stash-open-{}", stash.hash);
                        let expanded = self.expanded_stash.contains(&stash.hash);
                        let files = if expanded { super_stash_files(&root, &stash) } else { Vec::new() };
                        let (s1, s2, s3, s4) = (stash.clone(), stash.clone(), stash.clone(), stash.clone());
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id(SharedString::from(key))
                                    .group("stash")
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .h(px(24.))
                                    .pl(px(22.))
                                    .pr_1()
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .hover(|d| d.bg(theme::panel_2()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.expanded_stash.remove(&s4.hash) {
                                            this.expanded_stash.insert(s4.hash.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(icons::icon("archive").size(px(11.)).text_color(theme::faint()))
                                    .child(div().flex_1().min_w_0().truncate().child(if stash.message.is_empty() { stash.reference.clone() } else { stash.message.clone() }))
                                    .when_some(stash.branch.clone(), |d, b| d.child(div().text_size(px(11.)).text_color(theme::faint()).child(b)))
                                    .child(
                                        div()
                                            .flex()
                                            .invisible()
                                            .group_hover("stash", |d| d.visible())
                                            .child(hover_action(SharedString::from(format!("apply-{}", stash.hash)), "check", "Appliquer (le stash reste dans la liste)").on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                let s = s1.clone();
                                                this.act("Application du stash…", cx, move |root| crate::git::stash_apply(root, &s, false).map(|(m, _)| m));
                                            })))
                                            .child(hover_action(SharedString::from(format!("pop-{}", stash.hash)), "arrow-down", "Appliquer et supprimer (pop)").on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                let s = s2.clone();
                                                this.act("Application du stash…", cx, move |root| crate::git::stash_apply(root, &s, true).map(|(m, _)| m));
                                            })))
                                            .child(hover_action(SharedString::from(format!("drop-{}", stash.hash)), "delete", "Supprimer ce stash").on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                let s = s3.clone();
                                                this.act("Suppression du stash…", cx, move |root| crate::git::stash_drop(root, &s));
                                            }))),
                                    ),
                            )
                            .children(files.into_iter().map(|(path, untracked)| {
                                let (name, dir) = split_path(&path);
                                let (name, dir) = (name.to_string(), dir.to_string());
                                let s = stash.clone();
                                div()
                                    .id(SharedString::from(format!("stash-file-{}-{path}", stash.hash)))
                                    .flex()
                                    .gap_1p5()
                                    .h(px(22.))
                                    .items_center()
                                    .pl(px(40.))
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .hover(|d| d.bg(theme::panel_2()))
                                    .on_click(cx.listener(move |this, _, _, cx| this.open_stash_file(&s, path.clone(), untracked, cx)))
                                    .child(div().truncate().child(name))
                                    .child(div().truncate().text_size(px(11.)).text_color(theme::faint()).child(dir))
                            }))
                    }))
                }),
        )
    }
}

/// "Merger dans…" with no other local branch to offer.
fn matches_empty_hint(merge_into: bool, branches: &[Branch]) -> bool {
    merge_into && !branches.is_empty() && !branches.iter().any(|b| !b.remote && !b.current)
}

/// The files a stash holds (its untracked ones flagged), read on demand.
fn super_stash_files(root: &str, stash: &Stash) -> Vec<(String, bool)> {
    let mut files: Vec<(String, bool)> = crate::git::git(root, &["diff", "--name-only", "-z", &format!("{}^1", stash.reference), &stash.reference])
        .map(|s| s.split('\0').filter(|p| !p.is_empty()).map(|p| (p.to_string(), false)).collect())
        .unwrap_or_default();
    if let Some(untracked) = crate::git::git(root, &["ls-tree", "-r", "--name-only", "-z", &format!("{}^3", stash.reference)]) {
        files.extend(untracked.split('\0').filter(|p| !p.is_empty()).map(|p| (p.to_string(), true)));
    }
    files
}

impl Render for GitPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.not_a_repo {
            div().flex().flex_col().items_center().gap_2().p_4().text_size(px(12.)).text_color(theme::muted()).child("Ce dossier n’est pas un dépôt git.").into_any_element()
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
                                    .child(div().size(px(12.)).rounded_sm().border_1().border_color(theme::faint()).when(untracked, |d| d.bg(theme::accent()).border_color(theme::accent())))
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
                                    .child(pill("stash-save", "Stasher", true).on_click(cx.listener(|this, _, _, cx| this.save_stash(Vec::new(), cx))))
                                    .child(pill("stash-cancel", "Annuler", false).on_click(cx.listener(|this, _, _, cx| {
                                        this.stash_form = None;
                                        cx.notify();
                                    }))),
                            ),
                    )
                })
                .children(self.render_section("conflicts", "Conflits", status.conflicts.clone(), Area::Conflict, cx))
                .children(self.render_section("staged", "Indexés", status.staged.clone(), Area::Staged, cx))
                .children(self.render_section("unstaged", "Modifications", status.unstaged.clone(), Area::Unstaged, cx))
                .when(clean, |d| d.child(div().px_3().py_2().text_size(px(12.)).text_color(theme::faint()).child("Aucun changement.")))
                .when(status.truncated, |d| d.child(div().px_3().py_1().text_size(px(11.)).text_color(theme::faint()).child("Liste tronquée : trop de fichiers modifiés.")))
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
                d.child(div().flex().items_center().gap_2().px_3().py_1().text_size(px(12.)).text_color(theme::muted()).child(Spinner::new().xsmall()).child(label))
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
                        .map(|d| if ok { d.text_color(theme::done()).bg(theme::done().opacity(0.08)) } else { d.text_color(theme::hex(0xfca5a5)).bg(theme::danger().opacity(0.08)) })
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

#[cfg(test)]
mod tests {
    use super::{Node, build_tree, folder_paths};
    use crate::git::{Change, ChangeKind};

    fn change(path: &str) -> Change {
        Change { path: path.into(), orig_path: None, kind: ChangeKind::Modified, added: None, removed: None, conflict_code: None }
    }

    #[test]
    fn groups_changes_by_folder() {
        let tree = build_tree(&[change("src/renderer/src/a.ts"), change("src/renderer/src/b.ts"), change("README.md"), change("src/main/x.ts")]);
        let Node::Folder { name, children, changes, .. } = &tree[0] else { panic!("folder first") };
        assert_eq!((name.as_str(), changes.len()), ("src", 3));
        // `renderer` holds only `src`: one row.
        assert!(matches!(&children[1], Node::Folder { name, path, .. } if name == "renderer/src" && path == "src/renderer/src"));
        assert!(matches!(&tree[1], Node::File(c) if c.path == "README.md"));
        assert_eq!(folder_paths(&tree), vec!["src", "src/main", "src/renderer/src"]);
    }
}
