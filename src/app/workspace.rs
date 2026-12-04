//! The window: projects on the left, the active project's tabs on the right, each tab a layout
//! of terminals split side by side or stacked.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme, TitleBar};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::agents::status::{self as agent_status, AgentMessage, AgentSession, AgentState, BlockKind};
use crate::agents::sessions::{self as claude_sessions, SavedAgent};
use crate::files::editor::{EditorEvent, EditorView};
use crate::files::explorer::{ExplorerEvent, FileExplorer};
use crate::files::search::{FileSearch, SearchEvent};
use crate::git::BranchInfo;
use crate::pages::{ClaudeConfigPage, DockerPage, PageEvent, UsageFooter};
use crate::git::diff_view::{DiffRequest, DiffView, DiffViewEvent};
use crate::git::panel::{GitPanel, GitPanelEvent};
use crate::app::layout::{self, LayoutNode, SplitDirection};
use crate::app::projects::{Project, ProjectStore};
use crate::app::session::{self, SavedPane, SavedSession, SavedTab, SavedTerminal, SavedWorkspace};
use crate::chat::settings::AgentSettings;
use crate::chat::{ChatOptions, ChatView, ChatViewEvent};
use crate::app::ui_state::{UiState, WindowPlace};
use crate::terminal::view::{TerminalView, TerminalViewEvent};
use crate::terminal::{GridSize, StartOptions};
use crate::app::{actions::*, notifications};
use crate::ui::{icons, theme};

/// One shell (later also a Claude chat), in a pane of a tab's layout.
pub struct Pane {
    pub id: String,
    pub project_id: String,
    pub tab_id: String,
    pub number: u32,
    pub shell_title: Option<String>,
    pub custom_title: Option<String>,
    pub unread: bool,
    pub exit_code: Option<i32>,
    pub agent: Option<AgentSession>,
    pub view: PaneView,
    /// A restored shell printing its first prompt in a background tab isn't news worth a dot.
    quiet_until: Option<Instant>,
    _subscription: Subscription,
}

pub struct Tab {
    pub id: String,
    pub project_id: String,
    pub layout: LayoutNode,
    pub active_pane: String,
    pub custom_title: Option<String>,
    /// A diff tab shows this instead of terminals (its layout holds one placeholder pane).
    pub diff: Option<Entity<DiffView>>,
    /// An editor tab: one file.
    pub editor: Option<Entity<EditorView>>,
}

/// What covers the tabs, from the sidebar's bottom buttons.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    ClaudeConfig,
    Docker,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RightView {
    Files,
    Git,
}

#[derive(Clone, PartialEq)]
enum RenameTarget {
    Project(String),
    Tab(String),
    /// An agent in the sidebar, by its pane.
    Agent(String),
}

struct Rename {
    target: RenameTarget,
    input: Entity<InputState>,
    _subscription: Subscription,
}

/// A project being dragged in the sidebar, to reorder the list.
#[derive(Clone)]
struct DraggedProject {
    id: String,
    name: String,
}

impl Render for DraggedProject {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px_2().py_1().rounded_md().bg(theme::panel_2()).border_1().border_color(theme::accent().opacity(0.5)).text_size(px(13.)).text_color(theme::fg()).child(self.name.clone())
    }
}

/// Which tabs a bulk close from a tab's menu takes.
#[derive(Clone, Copy)]
pub enum CloseGroup {
    Others,
    Right,
    Files,
    All,
}

fn is_double_click(event: &ClickEvent) -> bool {
    matches!(event, ClickEvent::Mouse(m) if m.down.click_count == 2)
}

/// A divider being dragged.
struct DividerDrag {
    tab_id: String,
    path: Vec<usize>,
    index: usize,
    direction: SplitDirection,
    split_bounds: Bounds<Pixels>,
}

pub struct Workspace {
    projects: ProjectStore,
    active_project: Option<String>,
    panes: HashMap<String, Pane>,
    /// Pane ids per project in creation order (sidebar listing).
    pane_order: HashMap<String, Vec<String>>,
    tabs: HashMap<String, Tab>,
    tab_order: HashMap<String, Vec<String>>,
    active_tab: HashMap<String, Option<String>>,
    next_number: HashMap<String, u32>,
    branches: HashMap<String, BranchInfo>,
    sidebar_open: bool,
    sidebar_width: Pixels,
    resizing_sidebar: bool,
    right_open: bool,
    right_width: Pixels,
    resizing_right: bool,
    /// One Git panel per project, made the first time it's shown.
    git_panels: HashMap<String, (Entity<GitPanel>, Subscription)>,
    right_view: RightView,
    explorers: HashMap<String, (Entity<FileExplorer>, Subscription)>,
    search: Option<(String, Entity<FileSearch>, Subscription)>,
    search_open: bool,
    page: Option<Page>,
    config_pages: HashMap<String, (Entity<ClaudeConfigPage>, Subscription)>,
    docker_page: Option<(Entity<DockerPage>, Subscription)>,
    usage: Entity<UsageFooter>,
    update_card: Entity<crate::app::updater::UpdateCard>,
    editor_subscriptions: HashMap<String, Subscription>,
    divider_drag: Option<DividerDrag>,
    /// Bounds of each split container from its last paint, keyed by tab id and path.
    split_bounds: std::rc::Rc<std::cell::RefCell<HashMap<(String, Vec<usize>), Bounds<Pixels>>>>,
    /// Restored screens and agents waiting for their pane to be created.
    restored: HashMap<String, SavedTerminal>,
    restored_meta: HashMap<String, SavedPane>,
    save_scheduled: bool,
    renaming: Option<Rename>,
    diff_subscriptions: HashMap<String, Subscription>,
    focus: FocusHandle,
    /// Notifications clicked: the id of the pane they were about.
    notification_clicks: async_channel::Sender<String>,
    /// Where the window is, to open it there next time.
    window_place: Option<WindowPlace>,
    _tasks: Vec<Task<()>>,
}

/// The window's place as it's remembered: a maximized window keeps the size it goes back to.
fn place_of(bounds: WindowBounds) -> WindowPlace {
    let (b, maximized) = match bounds {
        WindowBounds::Windowed(b) => (b, false),
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
    };
    WindowPlace { x: f32::from(b.origin.x), y: f32::from(b.origin.y), width: f32::from(b.size.width), height: f32::from(b.size.height), maximized }
}

const SAVE_DEBOUNCE: Duration = Duration::from_secs(1);
// Screens change without the workspace knowing; this bounds what a crash can lose.
const SAVE_INTERVAL: Duration = Duration::from_secs(30);
const BRANCH_POLL: Duration = Duration::from_secs(10);
const RESTORED_QUIET: Duration = Duration::from_secs(3);

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Shells title themselves `user@host: ~/dir`; the user and host are noise here.
fn clean_shell_title(title: &str) -> String {
    let title = agent_status::strip_status_glyph(title);
    if let Some((before, after)) = title.split_once(':')
        && before.contains('@')
        && !before.contains(char::is_whitespace)
    {
        return after.trim().to_string();
    }
    title.to_string()
}

/// What a pane shows: a terminal (shell, Claude's own TUI) or Capitaine's chat.
#[derive(Clone)]
pub enum PaneView {
    Terminal(Entity<TerminalView>),
    Chat(Entity<ChatView>),
}

impl PaneView {
    fn focus(&self, window: &mut Window, cx: &mut App) {
        match self {
            PaneView::Terminal(view) => view.update(cx, |view, cx| view.focus(window, cx)),
            PaneView::Chat(view) => view.update(cx, |view, cx| view.focus(window, cx)),
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            PaneView::Terminal(view) => view.clone().into_any_element(),
            PaneView::Chat(view) => view.clone().into_any_element(),
        }
    }

    pub fn is_chat(&self) -> bool {
        matches!(self, PaneView::Chat(_))
    }
}

/// How a new pane starts.
pub enum PaneStart {
    /// A shell; the command is typed once it's ready.
    Shell(Option<String>),
    /// A Claude chat, continuing a conversation when given.
    Chat { agent: Option<SavedAgent>, not_before: Option<Instant> },
}

impl Pane {
    pub fn label(&self) -> String {
        let fallback = if self.view.is_chat() { format!("Claude {}", self.number) } else { format!("Terminal {}", self.number) };
        self.custom_title.clone().or_else(|| self.shell_title.as_deref().map(clean_shell_title).filter(|t| !t.is_empty())).unwrap_or(fallback)
    }
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let projects = ProjectStore::load();
        let ui = UiState::load();
        let (notification_clicks, clicked) = async_channel::unbounded::<String>();
        let mut this = Self {
            active_project: projects.list().first().map(|p| p.id.clone()),
            projects,
            panes: HashMap::new(),
            pane_order: HashMap::new(),
            tabs: HashMap::new(),
            tab_order: HashMap::new(),
            active_tab: HashMap::new(),
            next_number: HashMap::new(),
            branches: HashMap::new(),
            sidebar_open: ui.sidebar_open,
            sidebar_width: px(ui.sidebar_width.clamp(180., 560.)),
            resizing_sidebar: false,
            right_open: ui.right_open,
            right_width: px(ui.right_width.clamp(240., 720.)),
            resizing_right: false,
            git_panels: HashMap::new(),
            right_view: if ui.right_view == "git" { RightView::Git } else { RightView::Files },
            explorers: HashMap::new(),
            search: None,
            search_open: false,
            page: None,
            config_pages: HashMap::new(),
            docker_page: None,
            usage: cx.new(UsageFooter::new),
            update_card: cx.new(crate::app::updater::UpdateCard::new),
            editor_subscriptions: HashMap::new(),
            divider_drag: None,
            split_bounds: Default::default(),
            restored: HashMap::new(),
            restored_meta: HashMap::new(),
            save_scheduled: false,
            renaming: None,
            diff_subscriptions: HashMap::new(),
            focus: cx.focus_handle(),
            notification_clicks,
            window_place: Some(place_of(window.window_bounds())),
            _tasks: Vec::new(),
        };
        this.restore(window, cx);

        // A notification clicked: the window comes forward on the agent it was about.
        this._tasks.push(cx.spawn_in(window, async move |this, cx| {
            while let Ok(pane_id) = clicked.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    window.activate_window();
                    this.page = None;
                    this.focus_pane(&pane_id, window, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
        cx.observe_window_bounds(window, |this, window, cx| {
            let place = place_of(window.window_bounds());
            if this.window_place != Some(place) {
                this.window_place = Some(place);
                this.schedule_save(cx);
            }
        })
        .detach();

        this._tasks.push(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SAVE_INTERVAL).await;
                if this.update(cx, |this, cx| this.save_now(cx)).is_err() {
                    break;
                }
            }
        }));
        this._tasks.push(cx.spawn(async move |this, cx| {
            loop {
                let Ok(paths) = this.update(cx, |this, _| this.projects.list().iter().map(|p| (p.id.clone(), p.path.clone())).collect::<Vec<_>>())
                else {
                    break;
                };
                let branches = cx
                    .background_executor()
                    .spawn(async move { paths.into_iter().filter_map(|(id, path)| crate::git::branch_info(&path).map(|b| (id, b))).collect::<HashMap<_, _>>() })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        if this.branches != branches {
                            this.branches = branches;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(BRANCH_POLL).await;
            }
        }));
        // Synchronous: the shells die with the app.
        cx.on_app_quit(|this, cx| {
            this.save_sync(cx);
            async {}
        })
        .detach();
        this
    }

    // ---- Projects -------------------------------------------------------------------------

    fn active_project(&self) -> Option<&Project> {
        self.active_project.as_deref().and_then(|id| self.projects.get(id))
    }

    fn select_project(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.active_project = Some(id.to_string());
        self.focus_active_pane(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    fn add_project(&mut self, _: &AddProject, _window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Ajouter".into()) });
        cx.spawn_in(_window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| match this.projects.add(&path) {
                Ok(project) => {
                    this.select_project(&project.id, window, cx);
                    if this.tab_order.get(&project.id).is_none_or(|t| t.is_empty()) {
                        this.new_tab(&project.id, PaneStart::Shell(None), window, cx);
                    }
                }
                Err(error) => log::error!("ajout du projet : {error:#}"),
            });
        })
        .detach();
    }

    fn remove_project(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        for tab_id in self.tab_order.remove(id).unwrap_or_default() {
            self.close_tab(&tab_id, window, cx);
        }
        self.pane_order.remove(id);
        self.active_tab.remove(id);
        if let Err(error) = self.projects.remove(id) {
            log::error!("retrait du projet : {error:#}");
        }
        if self.active_project.as_deref() == Some(id) {
            self.active_project = self.projects.list().first().map(|p| p.id.clone());
        }
        self.schedule_save(cx);
        cx.notify();
    }

    fn move_project(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(index) = self.projects.list().iter().position(|p| p.id == id) else { return };
        let target = (index as isize + delta).clamp(0, self.projects.list().len() as isize - 1) as usize;
        let _ = self.projects.move_to(id, target);
        cx.notify();
    }

    /// A project dropped on another one takes its place in the list.
    pub fn drop_project(&mut self, dragged: &str, onto: &str, cx: &mut Context<Self>) {
        if dragged == onto {
            return;
        }
        let Some(target) = self.projects.list().iter().position(|p| p.id == onto) else { return };
        if let Err(error) = self.projects.move_to(dragged, target) {
            log::error!("ordre des projets : {error:#}");
        }
        cx.notify();
    }

    // ---- Renaming ---------------------------------------------------------------------------

    fn start_rename(&mut self, target: RenameTarget, initial: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        input.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.finish_rename(true, window, cx),
            _ => {}
        });
        self.renaming = Some(Rename { target, input, _subscription: subscription });
        cx.notify();
    }

    fn finish_rename(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.renaming.take() else { return };
        let value = rename.input.read(cx).value().trim().to_string();
        if commit {
            match rename.target {
                RenameTarget::Project(id) => {
                    if let Err(error) = self.projects.rename(&id, &value) {
                        log::error!("renommage du projet : {error:#}");
                    }
                }
                // An empty name gives back the automatic title. A tab holding one pane and its
                // agent in the sidebar are one name: renaming either renames both.
                RenameTarget::Tab(id) => {
                    let name = (!value.is_empty()).then_some(value);
                    match self.single_pane(&id) {
                        Some(pane) => self.name_pane(&pane, name),
                        None => {
                            if let Some(tab) = self.tabs.get_mut(&id) {
                                tab.custom_title = name;
                            }
                        }
                    }
                    self.schedule_save(cx);
                }
                RenameTarget::Agent(pane) => {
                    self.name_pane(&pane, (!value.is_empty()).then_some(value));
                    self.schedule_save(cx);
                }
            }
        }
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// The tab's only pane, when it holds just one (terminal or chat).
    fn single_pane(&self, tab_id: &str) -> Option<String> {
        let ids = self.tabs.get(tab_id)?.layout.pane_ids();
        (ids.len() == 1 && self.panes.contains_key(&ids[0])).then(|| ids[0].clone())
    }

    /// Names a pane; its tab, when it holds only that pane, takes the same name.
    fn name_pane(&mut self, pane_id: &str, name: Option<String>) {
        let Some(pane) = self.panes.get_mut(pane_id) else { return };
        pane.custom_title = name;
        let tab_id = pane.tab_id.clone();
        if self.single_pane(&tab_id).is_some()
            && let Some(tab) = self.tabs.get_mut(&tab_id)
        {
            tab.custom_title = None;
        }
    }

    fn rename_field(&self, target: &RenameTarget, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rename = self.renaming.as_ref().filter(|r| r.target == *target)?;
        Some(
            div()
                .flex_1()
                .min_w_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, window, cx| this.finish_rename(false, window, cx)))
                .child(Input::new(&rename.input).appearance(false).text_size(px(12.)))
                .into_any_element(),
        )
    }

    // ---- Tabs and panes -------------------------------------------------------------------

    fn create_pane(&mut self, project_id: &str, tab_id: &str, pane_id: Option<String>, start: PaneStart, window: &mut Window, cx: &mut Context<Self>) -> String {
        let id = pane_id.unwrap_or_else(new_id);
        let project_path = self.projects.get(project_id).map(|p| p.path.clone()).unwrap_or_default();
        let restored = self.restored.remove(&id);
        let saved_restored = restored.is_some();
        let number = match self.restored_number(&id) {
            Some(n) => n,
            None => {
                let next = self.next_number.entry(project_id.to_string()).or_insert(1);
                let n = *next;
                *next += 1;
                n
            }
        };
        let saved = self.restored_meta.remove(&id);
        // A chat saved last time comes back as a chat, on the same conversation.
        let start = match (&saved, start) {
            (Some(meta), _) if meta.view.as_deref() == Some("chat") => PaneStart::Chat { agent: restored.as_ref().and_then(|r| r.agent.clone()), not_before: None },
            (_, start) => start,
        };
        let (view, subscription) = self.make_view(&id, &project_path, restored, start, window, cx);
        // A chat is listed under its project from the start, even before it's shown.
        let agent = match &view {
            PaneView::Chat(chat) => chat.read(cx).agent_session(None),
            PaneView::Terminal(_) => None,
        };
        self.panes.insert(
            id.clone(),
            Pane {
                id: id.clone(),
                project_id: project_id.to_string(),
                tab_id: tab_id.to_string(),
                number,
                shell_title: saved.as_ref().and_then(|s| s.shell_title.clone()),
                custom_title: saved.and_then(|s| s.custom_title),
                unread: false,
                exit_code: None,
                agent,
                view,
                quiet_until: Some(Instant::now() + RESTORED_QUIET).filter(|_| saved_restored),
                _subscription: subscription,
            },
        );
        let order = self.pane_order.entry(project_id.to_string()).or_default();
        if !order.contains(&id) {
            order.push(id.clone());
        }
        id
    }

    fn make_view(&mut self, id: &str, project_path: &str, restored: Option<SavedTerminal>, start: PaneStart, window: &mut Window, cx: &mut Context<Self>) -> (PaneView, Subscription) {
        let pane_id = id.to_string();
        match start {
            PaneStart::Shell(startup) => {
                let options = StartOptions {
                    cwd: restored.as_ref().and_then(|r| r.cwd.clone()).filter(|d| crate::paths::is_dir(d)).unwrap_or(project_path.to_string()),
                    size: GridSize { cols: 100, rows: 30 },
                    restored_screen: restored.as_ref().map(|r| r.scrollback.clone()),
                    resume_agent: restored.as_ref().and_then(|r| r.agent.clone()),
                    startup_command: startup,
                };
                let view = cx.new(|cx| TerminalView::new(options, window, cx));
                let subscription = cx.subscribe_in(&view, window, move |this, _, event, window, cx| this.on_terminal_event(&pane_id, event, window, cx));
                (PaneView::Terminal(view), subscription)
            }
            PaneStart::Chat { agent, not_before } => {
                let options = ChatOptions { cwd: project_path.to_string(), agent, not_before };
                let view = cx.new(|cx| ChatView::new(options, window, cx));
                let subscription = cx.subscribe_in(&view, window, move |this, _, event, window, cx| this.on_chat_event(&pane_id, event, window, cx));
                (PaneView::Chat(view), subscription)
            }
        }
    }

    fn restored_number(&self, id: &str) -> Option<u32> {
        self.restored_meta.get(id).map(|p| p.number)
    }

    /// New tab with one terminal; `startup` is typed into its shell once ready.
    fn new_tab(&mut self, project_id: &str, start: PaneStart, window: &mut Window, cx: &mut Context<Self>) {
        self.page = None;
        let tab_id = new_id();
        let pane_id = self.create_pane(project_id, &tab_id, None, start, window, cx);
        self.tabs.insert(
            tab_id.clone(),
            Tab { id: tab_id.clone(), project_id: project_id.to_string(), layout: layout::pane(&pane_id), active_pane: pane_id, custom_title: None, diff: None, editor: None },
        );
        self.tab_order.entry(project_id.to_string()).or_default().push(tab_id.clone());
        self.active_tab.insert(project_id.to_string(), Some(tab_id));
        self.focus_active_pane(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    fn select_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(tab_id) else { return };
        self.page = None;
        self.active_project = Some(tab.project_id.clone());
        self.active_tab.insert(tab.project_id.clone(), Some(tab_id.to_string()));
        self.focus_active_pane(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// Closes a tab; an editor with unsaved changes asks first.
    fn request_close_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.tabs.get(tab_id).and_then(|t| t.editor.clone());
        let Some(editor) = editor.filter(|e| e.read(cx).dirty) else { return self.close_tab(tab_id, window, cx) };
        let name = editor.read(cx).name();
        let answer = window.prompt(PromptLevel::Warning, &format!("Enregistrer les modifications de « {name} » ?"), Some("Sinon, elles seront perdues."), &["Enregistrer", "Ne pas enregistrer", "Annuler"], cx);
        let id = tab_id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            let _ = this.update_in(cx, |this, window, cx| match choice {
                0 => {
                    editor.update(cx, |e, cx| e.save(cx));
                    if !editor.read(cx).dirty {
                        this.close_tab(&id, window, cx);
                    }
                }
                1 => this.close_tab(&id, window, cx),
                _ => {}
            });
        })
        .detach();
    }

    /// A tab where Claude works or waits on you: bulk closes leave it open.
    fn tab_busy(&self, tab_id: &str) -> bool {
        self.tabs.get(tab_id).is_some_and(|t| t.layout.pane_ids().iter().any(|id| self.panes.get(id).and_then(|p| p.agent.as_ref()).is_some_and(|a| matches!(a.state, AgentState::Working | AgentState::Blocked))))
    }

    /// The tabs a bulk close from `tab_id`'s menu would close (busy agents left out), and how many stay.
    pub fn close_group(&self, tab_id: &str, group: CloseGroup) -> (Vec<String>, usize) {
        let Some(project) = self.tabs.get(tab_id).map(|t| t.project_id.clone()) else { return (Vec::new(), 0) };
        let order = self.tab_order.get(&project).cloned().unwrap_or_default();
        let index = order.iter().position(|t| t == tab_id);
        let ids: Vec<String> = match group {
            CloseGroup::Others => order.iter().filter(|t| *t != tab_id).cloned().collect(),
            CloseGroup::Right => index.map(|i| order[i + 1..].to_vec()).unwrap_or_default(),
            CloseGroup::Files => order.iter().filter(|t| self.tabs.get(*t).is_some_and(|t| t.editor.is_some() || t.diff.is_some())).cloned().collect(),
            CloseGroup::All => order,
        };
        let closing: Vec<String> = ids.iter().filter(|t| !self.tab_busy(t)).cloned().collect();
        let kept = ids.len() - closing.len();
        (closing, kept)
    }

    /// Closes several tabs; files with unsaved changes are asked about together.
    pub fn close_tabs(&mut self, ids: Vec<String>, keep: &str, window: &mut Window, cx: &mut Context<Self>) {
        // The tab that was right-clicked comes forward when it stays, as in a browser.
        if !ids.iter().any(|t| t == keep) {
            self.select_tab(keep, window, cx);
        }
        let dirty: Vec<Entity<EditorView>> = ids.iter().filter_map(|t| self.tabs.get(t).and_then(|t| t.editor.clone())).filter(|e| e.read(cx).dirty).collect();
        if dirty.is_empty() {
            for id in ids {
                self.close_tab(&id, window, cx);
            }
            return;
        }
        let names: Vec<String> = dirty.iter().map(|e| format!("« {} »", e.read(cx).name())).collect();
        let question = if names.len() == 1 { format!("Enregistrer les modifications de {} ?", names[0]) } else { format!("Enregistrer les modifications de {} fichiers ?", names.len()) };
        let detail = if names.len() > 1 { names.join(", ") } else { "Sinon, elles seront perdues.".into() };
        let answer = window.prompt(PromptLevel::Warning, &question, Some(&detail), &["Tout enregistrer", "Ne pas enregistrer", "Annuler"], cx);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            if choice == 2 {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                for id in ids {
                    let editor = this.tabs.get(&id).and_then(|t| t.editor.clone());
                    if choice == 0
                        && let Some(editor) = editor
                    {
                        editor.update(cx, |e, cx| e.save(cx));
                        // A save that failed keeps its tab, with the error shown.
                        if editor.read(cx).dirty {
                            continue;
                        }
                    }
                    this.close_tab(&id, window, cx);
                }
            });
        })
        .detach();
    }

    fn close_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.remove(tab_id) else { return };
        self.editor_subscriptions.remove(tab_id);
        self.diff_subscriptions.remove(tab_id);
        for pane_id in tab.layout.pane_ids() {
            self.drop_pane(&pane_id);
        }
        let order = self.tab_order.entry(tab.project_id.clone()).or_default();
        let index = order.iter().position(|t| t == tab_id).unwrap_or(0);
        order.retain(|t| t != tab_id);
        if self.active_tab.get(&tab.project_id).cloned().flatten().as_deref() == Some(tab_id) {
            let next = order.get(index.min(order.len().saturating_sub(1))).cloned();
            self.active_tab.insert(tab.project_id.clone(), next);
        }
        self.focus_active_pane(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    fn drop_pane(&mut self, pane_id: &str) {
        if let Some(pane) = self.panes.remove(pane_id)
            && let Some(order) = self.pane_order.get_mut(&pane.project_id)
        {
            order.retain(|id| id != pane_id);
        }
    }

    /// Closes one pane; the tab goes with its last pane.
    fn close_pane(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.panes.get(pane_id).map(|p| p.tab_id.clone()) else { return };
        let Some(tab) = self.tabs.get_mut(&tab_id) else { return };
        match tab.layout.remove(pane_id) {
            None => return self.close_tab(&tab_id, window, cx),
            Some(layout) => {
                if tab.active_pane == pane_id {
                    tab.active_pane = layout.pane_ids().into_iter().next().unwrap_or_default();
                }
                tab.layout = layout;
            }
        }
        self.drop_pane(pane_id);
        self.focus_active_pane(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    fn current_tab(&self) -> Option<&Tab> {
        let project = self.active_project.as_ref()?;
        self.tabs.get(self.active_tab.get(project)?.as_ref()?)
    }

    fn focus_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.current_tab().and_then(|t| t.editor.clone()) {
            window.defer(cx, move |window, cx| editor.update(cx, |e, cx| e.focus(window, cx)));
            return;
        }
        let Some(pane_id) = self.current_tab().map(|t| t.active_pane.clone()) else {
            window.focus(&self.focus, cx);
            return;
        };
        if let Some(pane) = self.panes.get_mut(&pane_id) {
            pane.unread = false;
            let view = pane.view.clone();
            window.defer(cx, move |window, cx| view.focus(window, cx));
        }
    }

    fn focus_pane(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get(pane_id) else { return };
        let (project_id, tab_id) = (pane.project_id.clone(), pane.tab_id.clone());
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.active_pane = pane_id.to_string();
        }
        self.active_project = Some(project_id.clone());
        self.active_tab.insert(project_id, Some(tab_id));
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    fn is_visible(&self, pane_id: &str, window: &Window) -> bool {
        window.is_window_active() && self.current_tab().is_some_and(|t| t.layout.contains(pane_id))
    }

    fn split(&mut self, direction: SplitDirection, window: &mut Window, cx: &mut Context<Self>) {
        self.split_with(direction, None, window, cx);
    }

    fn split_with(&mut self, direction: SplitDirection, startup: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.current_tab().filter(|t| t.diff.is_none() && t.editor.is_none()) else { return };
        let (tab_id, project_id, target) = (tab.id.clone(), tab.project_id.clone(), tab.active_pane.clone());
        let pane_id = self.create_pane(&project_id, &tab_id, None, PaneStart::Shell(startup), window, cx);
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.layout = tab.layout.split(&target, &pane_id, direction);
            tab.active_pane = pane_id;
        }
        self.focus_active_pane(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    fn cycle_pane(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.current_tab() else { return };
        let ids = tab.layout.pane_ids();
        let index = ids.iter().position(|id| *id == tab.active_pane).unwrap_or(0) as isize;
        let next = ids[(index + delta).rem_euclid(ids.len() as isize) as usize].clone();
        self.focus_pane(&next, window, cx);
    }

    fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.active_project.clone() else { return };
        let order = self.tab_order.get(&project).cloned().unwrap_or_default();
        if order.is_empty() {
            return;
        }
        let current = self.active_tab.get(&project).cloned().flatten();
        let index = current.and_then(|c| order.iter().position(|t| *t == c)).unwrap_or(0) as isize;
        let next = order[(index + delta).rem_euclid(order.len() as isize) as usize].clone();
        self.select_tab(&next, window, cx);
    }

    // ---- Terminal events ------------------------------------------------------------------

    fn on_chat_event(&mut self, pane_id: &str, event: &ChatViewEvent, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.is_visible(pane_id, window);
        let Some(pane) = self.panes.get_mut(pane_id) else { return };
        match event {
            ChatViewEvent::Title(title) => {
                if pane.shell_title.is_none() {
                    pane.shell_title = Some(title.clone());
                    self.schedule_save(cx);
                }
            }
            ChatViewEvent::StatusChanged => {
                let PaneView::Chat(view) = &pane.view else { return };
                let before = pane.agent.as_ref().map(|a| (a.state, a.kind));
                pane.agent = view.read(cx).agent_session(pane.agent.as_ref());
                let after = pane.agent.as_ref().map(|a| (a.state, a.kind));
                if before != after
                    && let Some(agent) = &pane.agent
                    && !visible
                {
                    notifications::agent_changed(&pane.label(), agent, pane_id, self.notification_clicks.clone());
                }
            }
            ChatViewEvent::Focused => {
                let (tab_id, id) = (pane.tab_id.clone(), pane.id.clone());
                pane.unread = false;
                if let Some(tab) = self.tabs.get_mut(&tab_id)
                    && tab.active_pane != id
                {
                    tab.active_pane = id;
                    self.schedule_save(cx);
                }
            }
            ChatViewEvent::OpenInTerminal => {
                let id = pane_id.to_string();
                let this = cx.entity();
                window.defer(cx, move |window, cx| this.update(cx, |this, cx| this.toggle_view(&id, window, cx)));
            }
            ChatViewEvent::OpenFile(target) => {
                let (project, target) = (pane.project_id.clone(), target.clone());
                let this = cx.entity();
                window.defer(cx, move |window, cx| this.update(cx, |this, cx| this.open_file_at(&project, target.path, target.line, target.column, window, cx)));
            }
        }
        cx.notify();
    }

    fn on_terminal_event(&mut self, pane_id: &str, event: &TerminalViewEvent, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.is_visible(pane_id, window);
        let Some(pane) = self.panes.get_mut(pane_id) else { return };
        match event {
            TerminalViewEvent::TitleChanged(title) => {
                pane.shell_title = title.clone();
                self.schedule_save(cx);
            }
            TerminalViewEvent::Output => {
                let quiet = pane.quiet_until.is_some_and(|t| Instant::now() < t);
                if !visible && !quiet && !pane.unread {
                    pane.unread = true;
                } else {
                    return;
                }
            }
            TerminalViewEvent::Agent(AgentMessage::Report(report)) => {
                let before = pane.agent.as_ref().map(|a| (a.state, a.kind));
                pane.agent = agent_status::apply(pane.agent.as_ref(), report, Instant::now());
                let after = pane.agent.as_ref().map(|a| (a.state, a.kind));
                if before != after
                    && let Some(agent) = &pane.agent
                    && !visible
                {
                    let label = pane.label();
                    notifications::agent_changed(&label, agent, pane_id, self.notification_clicks.clone());
                }
            }
            TerminalViewEvent::Agent(AgentMessage::Query) => return,
            TerminalViewEvent::ProcessChanged { is_shell, .. } => {
                // Back at the shell prompt: whatever agent ran here is gone, even if it never said so.
                if *is_shell && pane.agent.is_some() {
                    pane.agent = None;
                } else {
                    return;
                }
            }
            TerminalViewEvent::Exited(code) => {
                // A clean `exit` closes the pane; a failure stays visible so the user can read it.
                if *code == 0 {
                    let id = pane_id.to_string();
                    self.close_pane(&id, window, cx);
                    return;
                }
                pane.exit_code = Some(*code);
                pane.agent = None;
            }
            TerminalViewEvent::Focused => {
                let (tab_id, id) = (pane.tab_id.clone(), pane.id.clone());
                pane.unread = false;
                if let Some(tab) = self.tabs.get_mut(&tab_id)
                    && tab.active_pane != id
                {
                    tab.active_pane = id;
                    self.schedule_save(cx);
                }
            }
        }
        cx.notify();
    }

    // ---- Session --------------------------------------------------------------------------

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saved) = session::load() else { return };
        let ws = saved.workspace;
        let known: std::collections::HashSet<String> = self.projects.list().iter().map(|p| p.id.clone()).collect();
        self.restored = saved.terminals;
        self.restored_meta = ws.terminals.clone();
        self.next_number = ws.next_terminal_number.clone();

        for project_id in self.projects.list().iter().map(|p| p.id.clone()).collect::<Vec<_>>() {
            let order = ws.tab_order.get(&project_id).cloned().unwrap_or_default();
            for tab_id in order {
                let Some(tab) = ws.tabs.get(&tab_id) else { continue };
                if !known.contains(&tab.project_id) {
                    continue;
                }
                if tab.kind == "editor" {
                    if let Some(path) = tab.file_path.as_ref().filter(|p| std::path::Path::new(p).is_file()) {
                        self.add_editor_tab(&tab.project_id, Some(tab_id.clone()), std::path::PathBuf::from(path), window, cx);
                    }
                    continue;
                }
                if tab.kind != "terminal" {
                    continue;
                }
                let mut layout = tab.layout.clone();
                // Only panes that belong to this tab.
                for id in tab.layout.pane_ids() {
                    let ok = ws.terminals.get(&id).is_some_and(|t| t.tab_id == tab_id && t.project_id == tab.project_id);
                    if !ok {
                        match layout.remove(&id) {
                            Some(l) => layout = l,
                            None => break,
                        }
                    }
                }
                let ids = layout.pane_ids();
                if ids.is_empty() || !ids.iter().all(|id| ws.terminals.contains_key(id)) {
                    continue;
                }
                for id in &ids {
                    self.create_pane(&tab.project_id, &tab_id, Some(id.clone()), PaneStart::Shell(None), window, cx);
                }
                let active_pane = if ids.contains(&tab.active_pane_id) { tab.active_pane_id.clone() } else { ids[0].clone() };
                self.tabs.insert(tab_id.clone(), Tab { id: tab_id.clone(), project_id: tab.project_id.clone(), layout, active_pane, custom_title: tab.custom_title.clone(), diff: None, editor: None });
                self.tab_order.entry(tab.project_id.clone()).or_default().push(tab_id.clone());
            }
            let active = ws.active_tab_by_project.get(&project_id).cloned().flatten().filter(|t| self.tabs.contains_key(t));
            let first = self.tab_order.get(&project_id).and_then(|o| o.first().cloned());
            self.active_tab.insert(project_id.clone(), active.or(first));
        }
        // Numbers never go back below what is open.
        for pane in self.panes.values() {
            let next = self.next_number.entry(pane.project_id.clone()).or_insert(1);
            *next = (*next).max(pane.number + 1);
        }
        if let Some(active) = ws.active_project_id.filter(|id| known.contains(id)) {
            self.active_project = Some(active);
        }
        self.restored.clear();
        self.restored_meta.clear();
        self.focus_active_pane(window, cx);
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.save_scheduled {
            return;
        }
        self.save_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| {
                this.save_scheduled = false;
                this.save_now(cx);
            });
        })
        .detach();
    }

    /// Workspace layout, screens and shell pids; the slow part (directories, agents) is done after.
    fn capture(&mut self, cx: &mut Context<Self>) -> (SavedWorkspace, HashMap<String, (String, Option<u32>, Option<SavedAgent>)>) {
        let mut ws = SavedWorkspace {
            terminal_order: self.pane_order.clone(),
            // Diff tabs point at changes that may be gone next time; they aren't kept.
            tab_order: self.tab_order.iter().map(|(p, ids)| (p.clone(), ids.iter().filter(|id| self.tabs.get(*id).is_some_and(|t| t.diff.is_none())).cloned().collect())).collect(),
            active_tab_by_project: self.active_tab.iter().map(|(p, t)| (p.clone(), t.clone().filter(|id| self.tabs.get(id).is_some_and(|t| t.diff.is_none())))).collect(),
            next_terminal_number: self.next_number.clone(),
            active_project_id: self.active_project.clone(),
            ..Default::default()
        };
        for tab in self.tabs.values().filter(|t| t.diff.is_none()) {
            ws.tabs.insert(
                tab.id.clone(),
                SavedTab {
                    id: tab.id.clone(),
                    project_id: tab.project_id.clone(),
                    kind: if tab.editor.is_some() { "editor" } else { "terminal" }.into(),
                    file_path: tab.editor.as_ref().map(|e| e.read(cx).path.to_string_lossy().into_owned()),
                    layout: tab.layout.clone(),
                    active_pane_id: tab.active_pane.clone(),
                    custom_title: tab.custom_title.clone(),
                },
            );
        }
        let mut screens = HashMap::new();
        for pane in self.panes.values() {
            ws.terminals.insert(
                pane.id.clone(),
                SavedPane {
                    id: pane.id.clone(),
                    project_id: pane.project_id.clone(),
                    tab_id: pane.tab_id.clone(),
                    number: pane.number,
                    view: Some(if pane.view.is_chat() { "chat" } else { "shell" }.into()),
                    shell_title: pane.shell_title.clone(),
                    custom_title: pane.custom_title.clone(),
                },
            );
            let (scrollback, pid, relaunched) = match &pane.view {
                PaneView::Terminal(view) => view.update(cx, |view, _| {
                    let scrollback = view.snapshot();
                    let session = view.session();
                    (scrollback, session.and_then(|s| s.shell_pid), session.and_then(|s| s.relaunched_agent()))
                }),
                // A chat keeps its conversation, to resume it.
                PaneView::Chat(view) => (String::new(), None, Some(view.read(cx).agent())),
            };
            screens.insert(pane.id.clone(), (scrollback, pid, relaunched));
        }
        (ws, screens)
    }

    fn cwds(&self, cx: &App) -> HashMap<String, Option<String>> {
        self.panes
            .iter()
            .map(|(id, pane)| {
                let cwd = match &pane.view {
                    PaneView::Terminal(view) => view.read(cx).session().and_then(|s| s.cwd()),
                    PaneView::Chat(view) => Some(view.read(cx).cwd.clone()),
                };
                (id.clone(), cwd)
            })
            .collect()
    }

    fn finish_session(ws: SavedWorkspace, screens: HashMap<String, (String, Option<u32>, Option<SavedAgent>)>, cwds: HashMap<String, Option<String>>) -> SavedSession {
        let shells: HashMap<String, u32> = screens.iter().filter_map(|(id, (_, pid, _))| pid.map(|p| (id.clone(), p))).collect();
        let agents = claude_sessions::find_agents(&shells);
        let terminals = screens
            .into_iter()
            .map(|(id, (scrollback, _, relaunched))| {
                let agent = agents.get(&id).cloned().or(relaunched);
                let cwd = cwds.get(&id).cloned().flatten();
                (id, SavedTerminal { cwd, scrollback: session::trim_scrollback(scrollback), agent })
            })
            .collect();
        let saved_at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        SavedSession { version: 1, saved_at, workspace: ws, terminals }
    }

    /// The layout (panels, widths, window) for next launch.
    pub fn save_ui(&self) {
        let (sidebar_open, sidebar_width, right_open, right_width) = (self.sidebar_open, f32::from(self.sidebar_width), self.right_open, f32::from(self.right_width));
        let right_view = if self.right_view == RightView::Git { "git" } else { "files" };
        let window = self.window_place;
        UiState::update(|s| {
            s.sidebar_open = sidebar_open;
            s.sidebar_width = sidebar_width;
            s.right_open = right_open;
            s.right_width = right_width;
            s.right_view = right_view.into();
            if window.is_some() {
                s.window = window;
            }
        });
    }

    fn save_now(&mut self, cx: &mut Context<Self>) {
        self.save_ui();
        let (ws, screens) = self.capture(cx);
        let cwds = self.cwds(cx);
        cx.background_executor()
            .spawn(async move {
                session::save(&Self::finish_session(ws, screens, cwds));
            })
            .detach();
    }

    fn save_sync(&mut self, cx: &mut Context<Self>) {
        self.save_ui();
        let (ws, screens) = self.capture(cx);
        let cwds = self.cwds(cx);
        session::save(&Self::finish_session(ws, screens, cwds));
    }

    /// Opens a terminal tab in the active project; `startup` is typed into its shell once ready.
    pub fn open_tab(&mut self, startup: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.active_project.clone() {
            self.new_tab(&project, PaneStart::Shell(startup), window, cx);
        }
    }

    /// Adds a project by path and selects it (the screenshot tool; the app goes through the folder picker).
    pub fn add_project_path(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(project) = self.projects.add(path) {
            self.select_project(&project.id, window, cx);
        }
    }

    /// Shows the Skills et agents page (`true`) or the Docker page (the screenshot tool).
    pub fn show_page(&mut self, claude: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_page(if claude { Page::ClaudeConfig } else { Page::Docker }, window, cx);
    }

    /// Checks for an update now (the screenshot tool, with a fixture).
    pub fn check_update(&mut self, cx: &mut Context<Self>) {
        self.update_card.update(cx, |card, cx| card.check_now(cx));
    }

    /// Shows the file explorer in the right panel.
    pub fn show_files(&mut self, cx: &mut Context<Self>) {
        self.right_open = true;
        self.right_view = RightView::Files;
        self.schedule_save(cx);
        cx.notify();
    }

    /// Opens a file of the active project, by project-relative path (the screenshot tool).
    pub fn open_project_file(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.active_project().cloned() else { return };
        let path = std::path::Path::new(&project.path).join(rel);
        self.open_file(&project.id, path.clone(), window, cx);
        if let Some((explorer, _)) = self.explorers.get(&project.id) {
            explorer.update(cx, |e, cx| e.reveal(&path, cx));
        }
    }

    /// Opens the file search, with `query` typed (the screenshot tool).
    pub fn find_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_find_file(&FindFile, window, cx);
    }

    /// The editor in the active tab, if it is one.
    pub fn active_editor(&self) -> Option<Entity<EditorView>> {
        self.current_tab().and_then(|t| t.editor.clone())
    }

    /// Shows or hides the right panel, on its Git view.
    pub fn set_right_panel(&mut self, open: bool, cx: &mut Context<Self>) {
        self.right_open = open;
        self.right_view = RightView::Git;
        self.schedule_save(cx);
        cx.notify();
    }

    /// The active project's Git panel, if it was shown.
    pub fn active_git_panel(&self) -> Option<Entity<GitPanel>> {
        self.git_panels.get(self.active_project.as_ref()?).map(|(p, _)| p.clone())
    }

    /// The chat in the active pane, if it is one.
    pub fn active_chat(&self) -> Option<Entity<ChatView>> {
        match self.current_tab().and_then(|t| self.panes.get(&t.active_pane)).map(|p| &p.view) {
            Some(PaneView::Chat(chat)) => Some(chat.clone()),
            _ => None,
        }
    }

    /// Splits the active pane; `startup` is typed into the new shell once ready.
    pub fn split_active(&mut self, direction: SplitDirection, startup: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.split_with(direction, startup, window, cx);
    }

    // ---- For the end-to-end test (bin/e2e.rs) -------------------------------------------------

    /// The terminal in the active pane, if it is one.
    pub fn active_terminal(&self) -> Option<Entity<TerminalView>> {
        match self.current_tab().and_then(|t| self.panes.get(&t.active_pane)).map(|p| &p.view) {
            Some(PaneView::Terminal(view)) => Some(view.clone()),
            _ => None,
        }
    }

    pub fn active_pane_id(&self) -> Option<String> {
        self.current_tab().map(|t| t.active_pane.clone())
    }

    /// How many panes the active tab is split into.
    pub fn tab_pane_count(&self) -> usize {
        self.current_tab().map(|t| t.layout.pane_ids().len()).unwrap_or(0)
    }

    /// The active project's tabs, in order.
    pub fn tab_ids(&self) -> Vec<String> {
        self.active_project.as_ref().and_then(|p| self.tab_order.get(p)).cloned().unwrap_or_default()
    }

    /// What the agents of the active project are doing.
    pub fn agent_states(&self) -> Vec<AgentState> {
        let Some(project) = &self.active_project else { return Vec::new() };
        self.pane_order.get(project).into_iter().flatten().filter_map(|id| self.panes.get(id)?.agent.as_ref().map(|a| a.state)).collect()
    }

    /// Renames as the field does once Enter is pressed: the agent of `pane_id` in the sidebar, or
    /// (`tab`) the tab holding it.
    pub fn rename_for_test(&mut self, pane_id: &str, tab: bool, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.panes.get(pane_id).map(|p| p.tab_id.clone()) else { return };
        let target = if tab { RenameTarget::Tab(tab_id) } else { RenameTarget::Agent(pane_id.to_string()) };
        self.start_rename(target, String::new(), window, cx);
        if let Some(rename) = &self.renaming {
            rename.input.update(cx, |state, cx| state.set_value(name.to_string(), window, cx));
        }
        self.finish_rename(true, window, cx);
    }

    /// The pane's name, as the sidebar and its tab show it.
    pub fn pane_label(&self, pane_id: &str) -> Option<String> {
        self.panes.get(pane_id).map(|p| p.label())
    }

    /// A tab's own name, when it has one.
    pub fn tab_custom_title(&self, tab_id: &str) -> Option<String> {
        self.tabs.get(tab_id).and_then(|t| t.custom_title.clone())
    }

    pub fn project_ids(&self) -> Vec<String> {
        self.projects.list().iter().map(|p| p.id.clone()).collect()
    }

    pub fn select_project_id(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.select_project(id, window, cx);
    }

    /// The number on the Git tab: files changed in the active project.
    pub fn git_change_count(&self) -> u32 {
        self.active_project.as_ref().and_then(|p| self.branches.get(p)).map(|b| b.changes).unwrap_or(0)
    }

    /// As if the notification about `pane_id` had been clicked.
    pub fn notification_clicked(&self, pane_id: &str) {
        let _ = self.notification_clicks.try_send(pane_id.to_string());
    }

    pub fn update_card(&self) -> Entity<crate::app::updater::UpdateCard> {
        self.update_card.clone()
    }

    pub fn right_panel(&self) -> (bool, bool) {
        (self.right_open, self.right_view == RightView::Git)
    }

    // ---- Actions --------------------------------------------------------------------------

    fn on_new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.active_project.clone() {
            self.new_tab(&project, PaneStart::Shell(None), window, cx);
        }
    }

    fn on_new_agent(&mut self, _: &NewAgent, window: &mut Window, cx: &mut Context<Self>) {
        let chat = AgentSettings::load().chat;
        self.new_agent(chat, window, cx);
    }

    /// New tab running Claude, as a chat or in a terminal.
    pub fn new_agent(&mut self, chat: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.active_project.clone() else { return };
        let start = if chat { PaneStart::Chat { agent: None, not_before: None } } else { PaneStart::Shell(Some("claude".into())) };
        self.new_tab(&project, start, window, cx);
    }

    fn on_toggle_agent_view(&mut self, _: &ToggleAgentView, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.current_tab().map(|t| t.active_pane.clone()) {
            self.toggle_view(&pane, window, cx);
        }
    }

    /// Shows the pane the other way (chat ↔ terminal), carrying the Claude conversation over: one
    /// side stops, the other resumes the same session with `--resume <id>`.
    pub fn toggle_view(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get(pane_id) else { return };
        let project_path = self.projects.get(&pane.project_id).map(|p| p.path.clone()).unwrap_or_default();
        let start = match &pane.view {
            PaneView::Chat(chat) => {
                if let Some(blocker) = chat.read(cx).switch_blocker() {
                    return self.toast(blocker, window, cx);
                }
                let agent = chat.update(cx, |chat, _| {
                    chat.stop();
                    chat.agent()
                });
                let restored = SavedTerminal { cwd: Some(agent.cwd.clone()), scrollback: String::new(), agent: Some(agent) };
                self.restored.insert(pane_id.to_string(), restored);
                PaneStart::Shell(None)
            }
            PaneView::Terminal(terminal) => {
                if pane.agent.as_ref().is_some_and(|a| a.state == AgentState::Working) {
                    return self.toast("Claude travaille dans ce terminal : attends la fin de son tour avant de basculer.", window, cx);
                }
                let session = terminal.read(cx).session().cloned();
                let found = session.as_ref().and_then(|s| s.shell_pid).and_then(|pid| {
                    let shells = HashMap::from([(pane_id.to_string(), pid)]);
                    claude_sessions::find_agents(&shells).remove(pane_id)
                });
                let cwd = session.as_ref().and_then(|s| s.cwd()).unwrap_or(project_path.clone());
                let agent = found.unwrap_or(SavedAgent { session_id: None, cwd, args: Vec::new() });
                // Time for the terminal's Claude to die once its shell is killed, before the chat resumes it.
                let not_before = agent.session_id.is_some().then(|| Instant::now() + Duration::from_millis(1200));
                PaneStart::Chat { agent: Some(agent), not_before }
            }
        };
        let restored = self.restored.remove(pane_id);
        let (view, subscription) = self.make_view(pane_id, &project_path, restored, start, window, cx);
        if let Some(pane) = self.panes.get_mut(pane_id) {
            // The old view goes: a terminal's shell (and the Claude in it) is killed with it.
            pane.agent = match &view {
                PaneView::Chat(chat) => chat.read(cx).agent_session(None),
                PaneView::Terminal(_) => None,
            };
            pane.view = view;
            pane._subscription = subscription;
            pane.exit_code = None;
            pane.shell_title = None;
        }
        self.focus_pane(pane_id, window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    fn toast(&mut self, message: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::WindowExt as _;
        window.push_notification(message, cx);
    }

    fn on_close(&mut self, _: &ClosePane, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.current_tab().filter(|t| t.editor.is_some() || t.diff.is_some()).map(|t| t.id.clone()) {
            return self.request_close_tab(&tab, window, cx);
        }
        if let Some(pane) = self.current_tab().map(|t| t.active_pane.clone()) {
            self.close_pane(&pane, window, cx);
        }
    }

    fn on_split_right(&mut self, _: &SplitRight, window: &mut Window, cx: &mut Context<Self>) {
        self.split(SplitDirection::Row, window, cx);
    }

    fn on_split_down(&mut self, _: &SplitDown, window: &mut Window, cx: &mut Context<Self>) {
        self.split(SplitDirection::Column, window, cx);
    }

    fn on_next_pane(&mut self, _: &NextPane, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_pane(1, window, cx);
    }

    fn on_prev_pane(&mut self, _: &PrevPane, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_pane(-1, window, cx);
    }

    fn on_next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(1, window, cx);
    }

    fn on_prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(-1, window, cx);
    }

    fn on_toggle_right_panel(&mut self, _: &ToggleRightPanel, _: &mut Window, cx: &mut Context<Self>) {
        self.right_open = !self.right_open;
        self.schedule_save(cx);
        cx.notify();
    }

    /// The project's Git panel, made the first time.
    fn git_panel(&mut self, project_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<GitPanel>> {
        if let Some((panel, _)) = self.git_panels.get(project_id) {
            return Some(panel.clone());
        }
        let path = self.projects.get(project_id)?.path.clone();
        let panel = cx.new(|cx| GitPanel::new(path, window, cx));
        let id = project_id.to_string();
        let subscription = cx.subscribe_in(&panel, window, move |this, _, event: &GitPanelEvent, window, cx| match event {
            GitPanelEvent::OpenDiff(request) => this.open_diff(&id, request, window, cx),
            GitPanelEvent::Changed => this.refresh_branch(&id, cx),
        });
        self.git_panels.insert(project_id.to_string(), (panel.clone(), subscription));
        Some(panel)
    }

    fn refresh_branch(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.projects.get(project_id).map(|p| p.path.clone()) else { return };
        let id = project_id.to_string();
        cx.spawn(async move |this, cx| {
            let info = cx.background_executor().spawn(async move { crate::git::branch_info(&path) }).await;
            let _ = this.update(cx, |this, cx| {
                match info {
                    Some(info) => this.branches.insert(id, info),
                    None => this.branches.remove(&id),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a diff tab, or brings the one showing the same change forward (reloaded).
    fn open_diff(&mut self, project_id: &str, request: &DiffRequest, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self.tab_order.get(project_id).into_iter().flatten().find(|id| self.tabs.get(*id).and_then(|t| t.diff.as_ref()).is_some_and(|d| d.read(cx).key == request.key)).cloned();
        if let Some(tab_id) = existing {
            // A fresh proposal or a changed file: show the current one.
            self.close_tab(&tab_id, window, cx);
        }
        let request = DiffRequest {
            key: request.key.clone(),
            title: request.title.clone(),
            repo_root: request.repo_root.clone(),
            path: request.path.clone(),
            original: request.original.clone(),
            modified: request.modified.clone(),
            resolution: request.resolution.clone(),
        };
        let view = cx.new(|cx| DiffView::new(request, cx));
        let tab_id = new_id();
        let project = project_id.to_string();
        let tab = tab_id.clone();
        let subscription = cx.subscribe_in(&view, window, move |this, _, event: &DiffViewEvent, window, cx| {
            let panel = this.git_panels.get(&project).map(|(p, _)| p.clone());
            match event {
                DiffViewEvent::AcceptResolution { path, content } => {
                    if let Some(panel) = panel {
                        panel.update(cx, |panel, cx| panel.accept_resolution(path.clone(), content.clone(), cx));
                    }
                }
                DiffViewEvent::RejectResolution { path } => {
                    if let Some(panel) = panel {
                        panel.update(cx, |panel, cx| panel.reject_resolution(path.clone(), cx));
                    }
                }
            }
            this.close_tab(&tab, window, cx);
        });
        self.diff_subscriptions.insert(tab_id.clone(), subscription);
        self.tabs.insert(tab_id.clone(), Tab { id: tab_id.clone(), project_id: project_id.to_string(), layout: layout::pane(&tab_id), active_pane: tab_id.clone(), custom_title: None, diff: Some(view), editor: None });
        self.tab_order.entry(project_id.to_string()).or_default().push(tab_id.clone());
        self.select_tab(&tab_id, window, cx);
    }

    fn explorer(&mut self, project_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<FileExplorer>> {
        if let Some((explorer, _)) = self.explorers.get(project_id) {
            return Some(explorer.clone());
        }
        let path = self.projects.get(project_id)?.path.clone();
        let explorer = cx.new(|cx| FileExplorer::new(std::path::PathBuf::from(path), cx));
        let id = project_id.to_string();
        let subscription = cx.subscribe_in(&explorer, window, move |this, _, event: &ExplorerEvent, window, cx| match event {
            ExplorerEvent::OpenFile(path) => this.open_file(&id, path.clone(), window, cx),
            ExplorerEvent::Moved { from, to } => this.files_moved(from, to.as_deref(), window, cx),
            ExplorerEvent::InsertPath(path) => this.insert_path(path, window, cx),
        });
        self.explorers.insert(project_id.to_string(), (explorer.clone(), subscription));
        Some(explorer)
    }

    /// Opens a file in an editor tab, or brings its tab forward.
    pub fn open_file(&mut self, project_id: &str, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self.tab_order.get(project_id).into_iter().flatten().find(|id| self.tabs.get(*id).and_then(|t| t.editor.as_ref()).is_some_and(|e| e.read(cx).path == path)).cloned();
        let tab_id = match existing {
            Some(id) => id,
            None => self.add_editor_tab(project_id, None, path, window, cx),
        };
        self.select_tab(&tab_id, window, cx);
    }

    /// Opens a file in an editor tab, the cursor on a 1-based line when given.
    pub fn open_file_at(&mut self, project_id: &str, path: std::path::PathBuf, line: Option<u32>, column: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file(project_id, path, window, cx);
        if let Some(line) = line
            && let Some(editor) = self.active_editor()
        {
            editor.update(cx, |e, cx| e.go_to(line, column, window, cx));
        }
    }

    fn add_editor_tab(&mut self, project_id: &str, tab_id: Option<String>, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) -> String {
        let tab_id = tab_id.unwrap_or_else(new_id);
        let editor = cx.new(|cx| EditorView::new(path, window, cx));
        let subscription = cx.subscribe_in(&editor, window, |_, _, event: &EditorEvent, _, cx| match event {
            EditorEvent::DirtyChanged => cx.notify(),
            EditorEvent::Focused => {}
        });
        self.editor_subscriptions.insert(tab_id.clone(), subscription);
        self.tabs.insert(tab_id.clone(), Tab { id: tab_id.clone(), project_id: project_id.to_string(), layout: layout::pane(&tab_id), active_pane: tab_id.clone(), custom_title: None, diff: None, editor: Some(editor) });
        let order = self.tab_order.entry(project_id.to_string()).or_default();
        if !order.contains(&tab_id) {
            order.push(tab_id.clone());
        }
        self.schedule_save(cx);
        tab_id
    }

    /// Types a path into the active pane: quoted in a terminal, as an `@` mention in a chat.
    pub fn insert_path(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.current_tab().filter(|t| t.editor.is_none() && t.diff.is_none()).and_then(|t| self.panes.get(&t.active_pane)).map(|p| p.view.clone());
        match pane {
            Some(PaneView::Terminal(view)) => {
                let text = crate::terminal::shell::quote_paths(&[path.to_string_lossy().into_owned()]);
                view.update(cx, |view, cx| {
                    view.paste(&text);
                    view.focus(window, cx);
                });
            }
            Some(PaneView::Chat(view)) => view.update(cx, |view, cx| view.mention(path, window, cx)),
            None => self.toast("Aucun terminal actif : ouvre ou sélectionne un onglet de terminal.", window, cx),
        }
    }

    /// A file or folder was renamed or trashed: its editor tabs (and those of files inside) follow.
    fn files_moved(&mut self, from: &std::path::Path, to: Option<&std::path::Path>, window: &mut Window, cx: &mut Context<Self>) {
        let mut closing = Vec::new();
        for tab in self.tabs.values() {
            let Some(editor) = &tab.editor else { continue };
            let path = editor.read(cx).path.clone();
            let Ok(rest) = path.strip_prefix(from) else { continue };
            match to {
                Some(to) => {
                    let next = if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) };
                    editor.update(cx, |e, cx| e.set_path(next, cx));
                }
                None => closing.push(tab.id.clone()),
            }
        }
        for id in closing {
            self.close_tab(&id, window, cx);
        }
        self.schedule_save(cx);
    }

    fn on_find_file(&mut self, _: &FindFile, window: &mut Window, cx: &mut Context<Self>) {
        // Pressed again: closes it.
        if self.search_open {
            self.search_open = false;
            self.focus_active_pane(window, cx);
            cx.notify();
            return;
        }
        let Some(project) = self.active_project().cloned() else { return };
        if self.search.as_ref().is_some_and(|(id, _, _)| *id == project.id) {
            let (_, search, _) = self.search.as_ref().unwrap();
            let search = search.clone();
            search.update(cx, |s, cx| s.reset(window, cx));
            search.update(cx, |s, cx| s.focus(window, cx));
            self.search_open = true;
            cx.notify();
            return;
        }
        let search = cx.new(|cx| FileSearch::new(project.path.clone(), window, cx));
        let id = project.id.clone();
        let subscription = cx.subscribe_in(&search, window, move |this, _, event: &SearchEvent, window, cx| {
            this.search_open = false;
            if let SearchEvent::Open(path) = event {
                this.open_file(&id, path.clone(), window, cx);
            } else {
                this.focus_active_pane(window, cx);
            }
            cx.notify();
        });
        search.update(cx, |s, cx| s.focus(window, cx));
        self.search = Some((project.id, search, subscription));
        self.search_open = true;
        cx.notify();
    }

    fn on_toggle_preview(&mut self, _: &TogglePreview, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.current_tab().and_then(|t| t.editor.clone()) {
            editor.update(cx, |e, cx| e.toggle_preview(cx));
        }
    }

    fn render_right_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.right_open;
        let project = self.active_project.clone();
        let view = self.right_view;
        // Panels not shown stop polling.
        for (id, (panel, _)) in &self.git_panels {
            let visible = open && view == RightView::Git && project.as_deref() == Some(id.as_str());
            panel.update(cx, |panel, cx| panel.set_visible(visible, cx));
        }
        for (id, (explorer, _)) in &self.explorers {
            let visible = open && view == RightView::Files && project.as_deref() == Some(id.as_str());
            explorer.update(cx, |explorer, cx| explorer.set_visible(visible, cx));
        }
        if !open {
            return None;
        }
        let project = project?;
        let panel: AnyElement = match view {
            RightView::Git => {
                let panel = self.git_panel(&project, window, cx)?;
                panel.update(cx, |panel, cx| panel.set_visible(true, cx));
                panel.into_any_element()
            }
            RightView::Files => {
                let explorer = self.explorer(&project, window, cx)?;
                explorer.update(cx, |explorer, cx| explorer.set_visible(true, cx));
                explorer.into_any_element()
            }
        };
        let tab = |id: &'static str, icon: &'static str, label: &'static str, which: RightView, cx: &mut Context<Self>| {
            let active = view == which;
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_1()
                .px_1p5()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .text_size(px(12.))
                .when(active, |d| d.bg(theme::panel_2()).text_color(theme::accent()))
                .when(!active, |d| d.text_color(theme::muted()).hover(|d| d.bg(theme::panel_2()).text_color(theme::fg())))
                .child(icons::icon(icon).size(px(13.)).text_color(if active { theme::accent() } else { theme::muted() }))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.right_view = which;
                    this.schedule_save(cx);
                    cx.notify();
                }))
        };
        let files_tab = tab("right-files", "folder-open", "Fichiers", RightView::Files, cx);
        // How many files changed, like the sidebar's branch line.
        let changes = self.branches.get(&project).map(|b| b.changes).unwrap_or(0);
        let git_tab = tab("right-git", "git-branch", "Git", RightView::Git, cx).when(changes > 0, |d| {
            d.child(div().rounded_full().px_1p5().bg(theme::accent().opacity(0.15)).text_size(px(10.)).text_color(theme::accent()).child(if changes > 999 { "999+".to_string() } else { changes.to_string() }))
        });
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .h_full()
                .w(self.right_width)
                .bg(theme::panel())
                .border_l_1()
                .border_color(theme::line())
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1()
                        .h(px(34.))
                        .px_2()
                        .border_b_1()
                        .border_color(theme::line())
                        .child(files_tab)
                        .child(git_tab)
                        .child(div().flex_1())
                        .child(icon_button("close-right", "close", "Fermer le panneau").on_click(cx.listener(|this, _, _, cx| {
                            this.right_open = false;
                            this.schedule_save(cx);
                            cx.notify();
                        }))),
                )
                .child(div().flex_1().min_h_0().child(panel))
                .child(
                    div()
                        .id("right-resize")
                        .absolute()
                        .top_0()
                        .left(px(-3.))
                        .w(px(6.))
                        .h_full()
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            this.resizing_right = true;
                            cx.stop_propagation();
                        })),
                )
                .into_any_element(),
        )
    }

    fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        self.schedule_save(cx);
        cx.notify();
    }

    fn on_copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(PaneView::Terminal(view)) = self.current_tab().and_then(|t| self.panes.get(&t.active_pane)).map(|p| p.view.clone()) {
            view.update(cx, |view, cx| view.copy(cx));
        }
    }

    fn on_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        match self.current_tab().and_then(|t| self.panes.get(&t.active_pane)).map(|p| p.view.clone()) {
            Some(PaneView::Terminal(view)) => view.update(cx, |view, _| view.paste(&text)),
            Some(PaneView::Chat(view)) => view.update(cx, |view, cx| view.insert(&text, window, cx)),
            None => {}
        }
    }

    // ---- Rendering ------------------------------------------------------------------------

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let projects: Vec<Project> = self.projects.list().to_vec();
        let waiting = self.panes.values().filter(|p| p.agent.as_ref().is_some_and(|a| a.state == AgentState::Blocked)).count();
        let working = self.panes.values().filter(|p| p.agent.as_ref().is_some_and(|a| a.state == AgentState::Working)).count();

        div()
            .id("sidebar")
            .relative()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h_full()
            .w(self.sidebar_width)
            .bg(theme::panel())
            .border_r_1()
            .border_color(theme::line())
            .child(
                div()
                    .flex()
                    .h_8()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .pl_3()
                    .pr_2()
                    .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child("PROJETS"))
                    .child(
                        icon_button("add-project", "folder-plus", "Ajouter un projet")
                            .on_click(cx.listener(|this, _, window, cx| this.add_project(&AddProject, window, cx))),
                    ),
            )
            .child(
                div()
                    .id("project-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .pb_2()
                    .children(projects.iter().map(|project| self.render_project(project, cx)))
                    .when(projects.is_empty(), |this| {
                        this.child(div().px_2().py_3().text_size(px(12.)).text_color(theme::faint()).child("Aucun projet. Ajoute un dossier pour commencer."))
                    }),
            )
            .child(self.render_page_nav(cx))
            .when(waiting + working > 0, |this| {
                this.child(
                    div()
                        .flex()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(theme::line())
                        .text_size(px(11.))
                        .when(waiting > 0, |this| this.child(div().text_color(theme::waiting()).child(format!("{waiting} en attente"))))
                        .when(working > 0, |this| this.child(div().text_color(theme::working()).child(format!("{working} au travail")))),
                )
            })
            // Drag handle on the right edge.
            .child(
                div()
                    .id("sidebar-resize")
                    .absolute()
                    .top_0()
                    .right(px(-3.))
                    .w(px(6.))
                    .h_full()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.resizing_sidebar = true;
                        cx.stop_propagation();
                    })),
            )
    }

    fn render_page_nav(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(project) = self.active_project() else { return div().into_any_element() };
        let running = self.docker_page.as_ref().map(|(p, _)| p.read(cx).running_for(&project.path)).unwrap_or(0);
        let item = |id: &'static str, icon: &'static str, label: &'static str, page: Page, badge: Option<String>, cx: &mut Context<Self>| {
            let open = self.page == Some(page);
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .text_size(px(13.))
                .when(open, |d| d.bg(theme::panel_2()).text_color(theme::fg()))
                .when(!open, |d| d.text_color(theme::muted()).hover(|d| d.bg(theme::panel_2()).text_color(theme::fg())))
                .child(icons::icon(icon).size(px(14.)).text_color(if open { theme::accent() } else { theme::muted() }))
                .child(div().flex_1().child(label))
                .when_some(badge, |d, b| d.child(div().rounded_full().px_1p5().bg(theme::done().opacity(0.15)).text_size(px(11.)).text_color(theme::done()).child(b)))
                .on_click(cx.listener(move |this, _, window, cx| this.toggle_page(page, window, cx)))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px_2()
            .py_1p5()
            .border_t_1()
            .border_color(theme::line())
            .child(item("page-claude", "sparkles", "Skills et agents", Page::ClaudeConfig, None, cx))
            .child(item("page-docker", "container", "Docker", Page::Docker, (running > 0).then(|| running.to_string()), cx))
            .into_any_element()
    }

    fn toggle_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Some(page) {
            self.page = None;
            self.focus_active_pane(window, cx);
        } else {
            self.page = Some(page);
            if page == Page::ClaudeConfig
                && let Some(project) = self.active_project.clone()
                && let Some((p, _)) = self.config_pages.get(&project)
            {
                // Read again each time it's shown.
                p.update(cx, |p, cx| p.reload(cx));
            }
        }
        cx.notify();
    }

    fn on_page_event(&mut self, event: &PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.active_project.clone() else { return };
        match event {
            PageEvent::OpenFile(path) => self.open_file(&project, path.clone(), window, cx),
            PageEvent::ContainerShell { command, title } => {
                self.new_tab(&project, PaneStart::Shell(Some(command.clone())), window, cx);
                if let Some(tab) = self.current_tab().map(|t| t.id.clone())
                    && let Some(tab) = self.tabs.get_mut(&tab)
                {
                    tab.custom_title = Some(title.clone());
                }
            }
        }
    }

    /// The page covering the tabs, made the first time it's shown.
    fn render_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let project = self.active_project().cloned()?;
        Some(match page {
            Page::ClaudeConfig => {
                if !self.config_pages.contains_key(&project.id) {
                    let view = cx.new(|cx| ClaudeConfigPage::new(project.path.clone(), window, cx));
                    let sub = cx.subscribe_in(&view, window, |this, _, event: &PageEvent, window, cx| this.on_page_event(event, window, cx));
                    self.config_pages.insert(project.id.clone(), (view, sub));
                }
                self.config_pages[&project.id].0.clone().into_any_element()
            }
            Page::Docker => {
                if self.docker_page.is_none() {
                    let view = cx.new(|cx| DockerPage::new(project.path.clone(), cx));
                    let sub = cx.subscribe_in(&view, window, |this, _, event: &PageEvent, window, cx| this.on_page_event(event, window, cx));
                    self.docker_page = Some((view, sub));
                }
                let view = self.docker_page.as_ref().unwrap().0.clone();
                view.update(cx, |v, cx| v.set_project(project.path.clone(), cx));
                view.into_any_element()
            }
        })
    }

    fn render_project(&self, project: &Project, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = self.active_project.as_deref() == Some(project.id.as_str());
        let pane_ids = self.pane_order.get(&project.id).cloned().unwrap_or_default();
        let panes: Vec<&Pane> = pane_ids.iter().filter_map(|id| self.panes.get(id)).collect();
        let unread = panes.iter().any(|p| p.unread);
        let urgent = if panes.iter().any(|p| p.agent.as_ref().is_some_and(|a| a.state == AgentState::Blocked)) {
            Some(AgentState::Blocked)
        } else if panes.iter().any(|p| p.agent.as_ref().is_some_and(|a| a.state == AgentState::Working)) {
            Some(AgentState::Working)
        } else {
            None
        };
        let id = project.id.clone();
        let initial: String = project.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let branch = self.branches.get(&project.id).cloned();
        let count = panes.len();

        let row = div()
            .id(SharedString::from(format!("project-{}", project.id)))
            .flex()
            .items_center()
            .gap_2()
            .mb(px(2.))
            .px_2()
            .py(px(6.))
            .rounded_md()
            .cursor_pointer()
            .text_color(if active { theme::fg() } else { theme::muted() })
            .when(active, |this| this.bg(theme::panel_2()))
            .hover(|this| this.bg(theme::panel_2()).text_color(theme::fg()))
            .tooltip({
                let path = project.path.clone();
                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
            })
            // Dragged onto another project: takes its place.
            .on_drag(DraggedProject { id: project.id.clone(), name: project.name.clone() }, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .drag_over::<DraggedProject>(|style, _, _, _| style.bg(theme::accent().opacity(0.12)))
            .on_drop(cx.listener({
                let id = id.clone();
                move |this, dragged: &DraggedProject, _, cx| this.drop_project(&dragged.id, &id, cx)
            }))
            .on_click(cx.listener({
                let id = id.clone();
                let name = project.name.clone();
                move |this, event, window, cx| {
                    this.select_project(&id, window, cx);
                    if is_double_click(event) {
                        this.start_rename(RenameTarget::Project(id.clone()), name.clone(), window, cx);
                    }
                }
            }))
            .child(
                div()
                    .flex()
                    .size_5()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .bg(if active { theme::accent() } else { theme::line() })
                    .text_color(if active { theme::bg() } else { theme::muted() })
                    .child(initial),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(match self.rename_field(&RenameTarget::Project(project.id.clone()), cx) {
                        Some(field) => field,
                        None => div().truncate().text_size(px(13.)).child(project.name.clone()).into_any_element(),
                    })
                    .when_some(branch, |this, info| {
                        let id = id.clone();
                        this.child(
                            div()
                                .id(SharedString::from(format!("branch-line-{id}")))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.select_project(&id, window, cx);
                                    this.right_open = true;
                                    this.schedule_save(cx);
                                    cx.notify();
                                }))
                                .child(render_branch(&info)),
                        )
                    }),
            )
            .when_some(urgent, |this, state| this.child(status_dot(state, None)))
            .when(unread, |this| this.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(theme::accent())))
            .when(count > 0, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(icons::icon("square-terminal").size(px(10.)).text_color(theme::faint()))
                        .child(count.to_string()),
                )
            })
            .context_menu({
                let id = id.clone();
                let name = project.name.clone();
                let path = project.path.clone();
                let entity = cx.entity();
                move |menu, _, _| {
                    let (up, down, reveal, remove) = (id.clone(), id.clone(), path.clone(), id.clone());
                    let (e1, e2, e3, e4) = (entity.clone(), entity.clone(), entity.clone(), entity.clone());
                    let (rename, name) = (id.clone(), name.clone());
                    menu.item(PopupMenuItem::new("Renommer").on_click(move |_, window, cx| {
                        e4.update(cx, |this, cx| this.start_rename(RenameTarget::Project(rename.clone()), name.clone(), window, cx))
                    }))
                    .item(PopupMenuItem::new("Monter").on_click(move |_, _, cx| e1.update(cx, |this, cx| this.move_project(&up, -1, cx))))
                        .item(PopupMenuItem::new("Descendre").on_click(move |_, _, cx| e2.update(cx, |this, cx| this.move_project(&down, 1, cx))))
                        .item(PopupMenuItem::new(if cfg!(target_os = "macos") { "Afficher dans le Finder" } else { "Ouvrir l'emplacement" }).on_click(
                            move |_, _, cx| cx.reveal_path(std::path::Path::new(&reveal)),
                        ))
                        .separator()
                        .item(PopupMenuItem::new("Retirer de la liste").on_click(move |_, window, cx| e3.update(cx, |this, cx| this.remove_project(&remove, window, cx))))
                }
            });

        div().child(row).children(panes.into_iter().filter_map(|pane| {
            let agent = pane.agent.as_ref()?;
            Some(self.render_agent(pane, agent, cx))
        }))
    }

    /// An agent under its project: its state, the question it waits on, its subagents.
    fn render_agent(&self, pane: &Pane, agent: &AgentSession, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pane_id = pane.id.clone();
        let name = agent_status::display_name(&agent.app);
        let label = format!("{name} · {}", pane.label());
        let title = pane.label();
        let entity = cx.entity();
        let elapsed = agent.since.elapsed().as_secs();
        let state = agent_status::state_label(agent.state, agent.kind);
        let state_line = if agent.state == AgentState::Working && elapsed >= 5 { format!("{state} · {}", format_duration(elapsed)) } else { state.to_string() };
        let message = agent.msg.as_deref().filter(|_| agent.state == AgentState::Blocked).map(agent_status::message_text).map(String::from);
        let tone = state_color(agent.state);

        div()
            .id(SharedString::from(format!("agent-{pane_id}")))
            .ml_4()
            .mb(px(2.))
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|this| this.bg(theme::panel_2()))
            .on_click(cx.listener({
                let (pane_id, title) = (pane_id.clone(), title.clone());
                move |this, event, window, cx| {
                    // Double-click: rename it, as a project or a tab.
                    if is_double_click(event) {
                        this.start_rename(RenameTarget::Agent(pane_id.clone()), title.clone(), window, cx);
                    } else {
                        this.focus_pane(&pane_id, window, cx);
                    }
                }
            }))
            .context_menu({
                let (pane_id, title) = (pane_id.clone(), title.clone());
                move |menu, _, _| {
                    let (e1, e2, id1, id2, title) = (entity.clone(), entity.clone(), pane_id.clone(), pane_id.clone(), title.clone());
                    menu.item(PopupMenuItem::new("Renommer").on_click(move |_, window, cx| e1.update(cx, |this, cx| this.start_rename(RenameTarget::Agent(id1.clone()), title.clone(), window, cx))))
                        .item(PopupMenuItem::new("Aller à l’agent").on_click(move |_, window, cx| e2.update(cx, |this, cx| this.focus_pane(&id2, window, cx))))
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(status_dot(agent.state, agent.kind))
                    .child(match self.rename_field(&RenameTarget::Agent(pane_id.clone()), cx) {
                        Some(field) => field,
                        None => div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::fg()).child(label).into_any_element(),
                    }),
            )
            .child(div().pl(px(14.)).text_size(px(11.)).text_color(tone).child(state_line))
            .when_some(message, |this, msg| this.child(div().pl(px(14.)).text_size(px(11.)).text_color(theme::muted()).line_clamp(2).child(msg)))
            .children(agent.children.iter().map(|child| {
                let depth = child.id.matches('/').count();
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl(px(14. + 10. * depth as f32))
                    .text_size(px(11.))
                    .text_color(theme::muted())
                    .child("↳")
                    .child(status_dot(child.state, child.kind))
                    .child(div().truncate().child(child.title.clone().unwrap_or_else(|| "Sous-agent".into())))
            }))
    }

    fn render_tab_bar(&self, project_id: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let order = self.tab_order.get(project_id).cloned().unwrap_or_default();
        let active = self.active_tab.get(project_id).cloned().flatten();
        div()
            .id("tab-bar")
            .flex()
            .flex_shrink_0()
            .h(px(34.))
            .items_end()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::line())
            .child(
                div()
                    .id("tabs")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_end()
                    .overflow_x_scroll()
                    .children(order.iter().filter_map(|tab_id| {
                        let tab = self.tabs.get(tab_id)?;
                        Some(self.render_tab(tab, active.as_deref() == Some(tab_id.as_str()), cx))
                    })),
            )
            .child(
                div()
                    .flex()
                    .h_full()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child(icon_button("new-agent", "bot", "Nouvel agent Claude").on_click(cx.listener(|this, _, window, cx| this.on_new_agent(&NewAgent, window, cx))))
                    .child({
                        let entity = cx.entity();
                        let chat = AgentSettings::load().chat;
                        gpui_kit::component::button::Button::new("agent-view")
                            .ghost()
                            .xsmall()
                            .icon(gpui_kit::component::IconName::ChevronDown)
                            .tooltip("Ouvrir les agents en chat ou en terminal")
                            .dropdown_menu(move |menu, _, _| {
                                let (e1, e2) = (entity.clone(), entity.clone());
                                menu.item(PopupMenuItem::new("Nouvel agent en chat").checked(chat).on_click(move |_, window, cx| {
                                    AgentSettings::update(|s| s.chat = true);
                                    e1.update(cx, |this, cx| this.new_agent(true, window, cx));
                                }))
                                .item(PopupMenuItem::new("Nouvel agent dans un terminal").checked(!chat).on_click(move |_, window, cx| {
                                    AgentSettings::update(|s| s.chat = false);
                                    e2.update(cx, |this, cx| this.new_agent(false, window, cx));
                                }))
                            })
                    })
                    .child(icon_button("new-terminal", "plus", "Nouveau terminal").on_click(cx.listener(|this, _, window, cx| this.on_new_terminal(&NewTerminal, window, cx))))
                    .child(icon_button("split-right", "columns-2", "Diviser à droite").on_click(cx.listener(|this, _, window, cx| this.split(SplitDirection::Row, window, cx))))
                    .child(icon_button("split-down", "rows-2", "Diviser en bas").on_click(cx.listener(|this, _, window, cx| this.split(SplitDirection::Column, window, cx))))
                    .child(div().mx_1().h(px(16.)).w(px(1.)).bg(theme::line()))
                    .child({
                        let open = self.right_open;
                        icon_button("toggle-right", if open { "panel-right-close" } else { "panel-right-open" }, if open { "Masquer l’explorateur et Git" } else { "Afficher l’explorateur et Git" })
                            .when(open, |d| d.text_color(theme::accent()))
                            .on_click(cx.listener(|this, _, window, cx| this.on_toggle_right_panel(&ToggleRightPanel, window, cx)))
                    }),
            )
    }

    fn render_tab(&self, tab: &Tab, active: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ids = tab.layout.pane_ids();
        let panes: Vec<&Pane> = ids.iter().filter_map(|id| self.panes.get(id)).collect();
        let title = tab.custom_title.clone().unwrap_or_else(|| match (&tab.diff, &tab.editor) {
            (_, Some(editor)) => {
                let e = editor.read(cx);
                if e.dirty { format!("{} ●", e.name()) } else { e.name() }
            }
            (Some(diff), _) => diff.read(cx).title.clone(),
            _ => panes.iter().find(|p| p.id == tab.active_pane).or(panes.first()).map(|p| p.label()).unwrap_or_default(),
        });
        let editor_name = tab.editor.as_ref().map(|e| e.read(cx).name());
        let is_diff = tab.diff.is_some();
        let unread = !active && panes.iter().any(|p| p.unread);
        let agent = panes.iter().filter_map(|p| p.agent.as_ref()).min_by_key(|a| match a.state {
            AgentState::Blocked => 0,
            AgentState::Working => 1,
            _ => 2,
        });
        let tab_id = tab.id.clone();
        let close_id = tab.id.clone();
        let count = ids.len();

        div()
            .id(SharedString::from(format!("tab-{}", tab.id)))
            .group("tab")
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(30.))
            .max_w(px(220.))
            .px_3()
            .border_r_1()
            .border_color(theme::line())
            .rounded_t_md()
            .cursor_pointer()
            .text_size(px(12.))
            .when(active, |this| this.bg(theme::bg()).text_color(theme::fg()))
            .when(!active, |this| this.text_color(theme::muted()).hover(|this| this.text_color(theme::fg())))
            .on_click(cx.listener({
                let title = title.clone();
                move |this, event, window, cx| {
                    this.select_tab(&tab_id, window, cx);
                    if is_double_click(event) {
                        this.start_rename(RenameTarget::Tab(tab_id.clone()), title.clone(), window, cx);
                    }
                }
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.request_close_tab(&close_id, window, cx)))
            .context_menu({
                let entity = cx.entity();
                let tab_id = tab.id.clone();
                let is_terminal = tab.editor.is_none() && tab.diff.is_none();
                let file = tab.editor.as_ref().map(|e| e.read(cx).path.clone());
                let project_root = self.projects.get(&tab.project_id).map(|p| std::path::PathBuf::from(&p.path));
                let groups: Vec<(CloseGroup, &'static str, Vec<String>, usize)> = [
                    (CloseGroup::Others, "Fermer les autres"),
                    (CloseGroup::Right, "Fermer les onglets à droite"),
                    (CloseGroup::Files, "Fermer tous les fichiers"),
                    (CloseGroup::All, "Tout fermer"),
                ]
                .into_iter()
                .map(|(group, label)| {
                    let (ids, kept) = self.close_group(&tab.id, group);
                    (group, label, ids, kept)
                })
                .collect();
                let title = title.clone();
                move |menu, _, _| {
                    let (e1, id1) = (entity.clone(), tab_id.clone());
                    let mut menu = menu.item(PopupMenuItem::new("Fermer").on_click(move |_, window, cx| e1.update(cx, |this, cx| this.request_close_tab(&id1, window, cx))));
                    for (_, label, ids, kept) in &groups {
                        let (e, ids, keep) = (entity.clone(), ids.clone(), tab_id.clone());
                        let label = if *kept > 0 { format!("{label} (garde {kept} agent{s} actif{s})", s = if *kept > 1 { "s" } else { "" }) } else { label.to_string() };
                        menu = menu.item(PopupMenuItem::new(label).disabled(ids.is_empty()).on_click(move |_, window, cx| e.update(cx, |this, cx| this.close_tabs(ids.clone(), &keep, window, cx))));
                    }
                    if is_terminal || file.is_some() {
                        menu = menu.separator();
                    }
                    if is_terminal {
                        let (e, id, title) = (entity.clone(), tab_id.clone(), title.clone());
                        menu = menu.item(PopupMenuItem::new("Renommer").on_click(move |_, window, cx| e.update(cx, |this, cx| this.start_rename(RenameTarget::Tab(id.clone()), title.clone(), window, cx))));
                    }
                    if let Some(file) = &file {
                        let absolute = file.to_string_lossy().into_owned();
                        menu = menu.item(PopupMenuItem::new("Copier le chemin").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(absolute.clone()))));
                        if let Some(relative) = project_root.as_ref().and_then(|root| file.strip_prefix(root).ok()).map(|r| r.to_string_lossy().into_owned()) {
                            menu = menu.item(PopupMenuItem::new("Copier le chemin relatif").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(relative.clone()))));
                        }
                    }
                    menu
                }
            })
            .child(match (agent, editor_name) {
                (_, Some(name)) => crate::files::icons::file_icon(&name, false, false).size(px(13.)).into_any_element(),
                (Some(agent), None) => status_dot(agent.state, agent.kind).into_any_element(),
                (None, None) => icons::icon(if is_diff { "file-pen" } else if panes.iter().any(|p| p.view.is_chat()) { "message-square" } else { "square-terminal" })
                    .size(px(12.))
                    .text_color(if active { theme::accent() } else { theme::faint() })
                    .into_any_element(),
            })
            .child(match self.rename_field(&RenameTarget::Tab(tab.id.clone()), cx) {
                Some(field) => field,
                None => div().truncate().child(title).into_any_element(),
            })
            .when(count > 1, |this| this.child(div().text_color(theme::faint()).text_size(px(11.)).child(count.to_string())))
            .when(unread, |this| this.child(div().size(px(6.)).rounded_full().bg(theme::accent())))
            .child(
                div()
                    .id(SharedString::from(format!("close-{}", tab.id)))
                    .rounded_sm()
                    .p(px(2.))
                    .invisible()
                    .group_hover("tab", |this| this.visible())
                    .hover(|this| this.bg(theme::line()))
                    .child(icons::icon("close").size(px(11.)).text_color(theme::muted()))
                    .on_click(cx.listener({
                        let id = tab.id.clone();
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.request_close_tab(&id, window, cx);
                        }
                    })),
            )
    }

    fn render_layout(&self, tab: &Tab, node: &LayoutNode, path: Vec<usize>, cx: &mut Context<Self>) -> AnyElement {
        match node {
            LayoutNode::Pane { id } => self.render_pane(tab, id, cx).into_any_element(),
            LayoutNode::Split { direction, children, sizes } => {
                let row = *direction == SplitDirection::Row;
                let key = (tab.id.clone(), path.clone());
                let bounds_store = self.split_bounds.clone();
                let mut container = div()
                    .relative()
                    .flex()
                    .size_full()
                    .when(row, |d| d.flex_row())
                    .when(!row, |d| d.flex_col())
                    .child(
                        canvas(move |bounds, _, _| bounds_store.borrow_mut().insert(key, bounds), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    );
                for (i, (child, size)) in children.iter().zip(sizes).enumerate() {
                    if i > 0 {
                        let (tab_id, p, dir) = (tab.id.clone(), path.clone(), *direction);
                        let store = self.split_bounds.clone();
                        container = container.child(
                            div()
                                .id(SharedString::from(format!("divider-{}-{:?}-{i}", tab.id, path)))
                                .flex_shrink_0()
                                .bg(theme::line())
                                .when(row, |d| d.w(px(1.)).h_full().cursor(CursorStyle::ResizeLeftRight))
                                .when(!row, |d| d.h(px(1.)).w_full().cursor(CursorStyle::ResizeUpDown))
                                .hover(|d| d.bg(theme::accent()))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    let Some(split_bounds) = store.borrow().get(&(tab_id.clone(), p.clone())).copied() else { return };
                                    this.divider_drag = Some(DividerDrag { tab_id: tab_id.clone(), path: p.clone(), index: i - 1, direction: dir, split_bounds });
                                    cx.stop_propagation();
                                })),
                        );
                    }
                    let mut child_path = path.clone();
                    child_path.push(i);
                    let element = self.render_layout(tab, child, child_path, cx);
                    let cell = div().min_w_0().min_h_0().overflow_hidden().flex_basis(relative(*size)).flex_grow(1.).flex_shrink(1.).child(element);
                    container = container.child(cell);
                }
                container.into_any_element()
            }
        }
    }

    fn render_pane(&self, tab: &Tab, pane_id: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Some(pane) = self.panes.get(pane_id) else { return div().into_any_element() };
        if let PaneView::Chat(chat) = &pane.view {
            chat.update(cx, |chat, cx| chat.shown(cx));
        }
        let split = tab.layout.pane_ids().len() > 1;
        let focused = tab.active_pane == pane_id;
        let id = pane_id.to_string();
        let close = pane_id.to_string();
        div()
            .flex()
            .flex_col()
            .size_full()
            .when(split, |this| {
                this.child(
                    div()
                        .id(SharedString::from(format!("pane-header-{pane_id}")))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .h(px(24.))
                        .px_2()
                        .border_b_1()
                        .text_size(px(11.))
                        .when(focused, |d| d.border_color(theme::accent().opacity(0.5)).bg(theme::panel_2()).text_color(theme::fg()))
                        .when(!focused, |d| d.border_color(theme::line()).bg(theme::panel()).text_color(theme::faint()))
                        .on_click(cx.listener(move |this, _, window, cx| this.focus_pane(&id, window, cx)))
                        .child(match &pane.agent {
                            Some(agent) => status_dot(agent.state, agent.kind).into_any_element(),
                            None => icons::icon(if pane.view.is_chat() { "message-square" } else { "square-terminal" }).size(px(11.)).into_any_element(),
                        })
                        .child(div().flex_1().min_w_0().truncate().child(pane.label()))
                        .when(pane.unread && !focused, |d| d.child(div().size(px(6.)).rounded_full().bg(theme::accent())))
                        .child(
                            div()
                                .id(SharedString::from(format!("pane-close-{pane_id}")))
                                .rounded_sm()
                                .p(px(2.))
                                .hover(|d| d.bg(theme::line()))
                                .child(icons::icon("close").size(px(11.)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_pane(&close, window, cx);
                                })),
                        ),
                )
            })
            .child(div().flex_1().min_h_0().child(pane.view.element()))
            .when_some(pane.exit_code, |this, code| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .px_3()
                        .py_1()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .border_t_1()
                        .border_color(theme::line())
                        .child(format!("Processus terminé avec le code {code}")),
                )
            })
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let has_project = self.active_project.is_some();
        div()
            .flex()
            .flex_col()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .text_color(theme::muted())
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child("Capitaine"))
            .child(div().text_size(px(13.)).child(if has_project {
                "Lance un agent Claude ou ouvre un terminal."
            } else {
                "Ajoute un projet pour commencer."
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(has_project, |this| {
                        this.child(text_button("empty-agent", "bot", "Nouvel agent", true).on_click(cx.listener(|this, _, window, cx| this.on_new_agent(&NewAgent, window, cx))))
                            .child(text_button("empty-terminal", "square-terminal", "Nouveau terminal", false).on_click(cx.listener(|this, _, window, cx| this.on_new_terminal(&NewTerminal, window, cx))))
                    })
                    .when(!has_project, |this| {
                        this.child(text_button("empty-project", "folder-plus", "Ajouter un projet", true).on_click(cx.listener(|this, _, window, cx| this.add_project(&AddProject, window, cx))))
                    }),
            )
    }
}

impl Workspace {
    /// The title bar's ⋯ button: the app menus (see `actions::menus`), as one popup.
    fn render_app_menu(&self) -> impl IntoElement {
        let focus = self.focus.clone();
        gpui_kit::component::button::Button::new("app-menu").ghost().xsmall().icon(gpui_kit::component::IconName::Ellipsis).tooltip("Menu").dropdown_menu(move |mut menu, _, _| {
            menu = menu.action_context(focus.clone());
            for (i, group) in menus().into_iter().enumerate() {
                if i > 0 {
                    menu = menu.separator();
                }
                for item in group.items {
                    match item {
                        gpui_kit::MenuItem::Action { name, action, .. } => menu = menu.menu(name, action),
                        gpui_kit::MenuItem::Separator => menu = menu.separator(),
                        _ => {}
                    }
                }
            }
            menu.separator().item(PopupMenuItem::new(format!("Capitaine {}", crate::app::updater::current_version())).disabled(true))
        })
    }
}

fn format_duration(secs: u64) -> String {
    if secs < 60 { format!("{secs} s") } else { format!("{} min", secs / 60) }
}

fn state_color(state: AgentState) -> Hsla {
    match state {
        AgentState::Working => theme::working(),
        AgentState::Blocked => theme::waiting(),
        AgentState::Done => theme::done(),
        AgentState::Error => theme::danger(),
        AgentState::Idle => theme::faint(),
    }
}

fn status_dot(state: AgentState, kind: Option<BlockKind>) -> impl IntoElement {
    let label = agent_status::state_label(state, kind);
    div()
        .size(px(8.))
        .flex_shrink_0()
        .rounded_full()
        .bg(state_color(state))
        .when(state == AgentState::Idle, |d| d.bg(transparent_black()).border_1().border_color(theme::faint()))
        .id(SharedString::from(label))
}

fn render_branch(info: &BranchInfo) -> impl IntoElement {
    let label = info.branch.clone().unwrap_or_else(|| "HEAD détachée".into());
    div()
        .flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .text_size(px(11.))
        .text_color(theme::faint())
        .child(icons::icon("git-branch").size(px(10.)).text_color(theme::faint()))
        .child(div().min_w_0().truncate().child(label))
        .when(info.ahead > 0, |d| d.child(format!("↑{}", info.ahead)))
        .when(info.behind > 0, |d| d.child(format!("↓{}", info.behind)))
        .when(info.changes > 0, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .text_color(theme::muted())
                    .child(icons::icon("file-pen").size(px(9.)).text_color(theme::muted()))
                    .child(info.changes.to_string()),
            )
        })
}

fn icon_button(id: &'static str, icon: &'static str, tooltip: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded_md()
        .cursor_pointer()
        .text_color(theme::muted())
        .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tooltip).build(window, cx))
        .child(icons::icon(icon).size(px(15.)))
}

fn text_button(id: &'static str, icon: &'static str, label: &'static str, primary: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .text_size(px(13.))
        .when(primary, |d| d.bg(theme::accent()).text_color(theme::bg()).hover(|d| d.bg(theme::hex(0xe9cea4))))
        .when(!primary, |d| d.bg(theme::panel_2()).text_color(theme::fg()).hover(|d| d.bg(theme::line())))
        .child(icons::icon(icon).size(px(14.)))
        .child(label)
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let project = self.active_project().cloned();
        let tab = self.current_tab().map(|t| (t.id.clone(), t.layout.clone()));
        let _ = cx.theme();

        if let Some((docker, _)) = &self.docker_page {
            let visible = self.page == Some(Page::Docker);
            docker.update(cx, |d, cx| d.set_visible(visible, cx));
        }
        let page = self.page.and_then(|page| self.render_page(page, window, cx));
        let content = match (&project, tab) {
            (Some(_), _) if page.is_some() => div().flex().flex_col().flex_1().min_w_0().h_full().children(page).into_any_element(),
            (Some(project), Some((tab_id, layout))) => {
                let tab = self.tabs.get(&tab_id).expect("current tab");
                let body = match (&tab.diff, &tab.editor) {
                    (_, Some(editor)) => editor.clone().into_any_element(),
                    (Some(diff), _) => diff.clone().into_any_element(),
                    _ => self.render_layout(tab, &layout, Vec::new(), cx),
                };
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_tab_bar(&project.id, cx))
                    .child(div().flex_1().min_h_0().child(body))
                    .into_any_element()
            }
            (Some(project), None) => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.render_tab_bar(&project.id, cx))
                .child(self.render_empty(cx))
                .into_any_element(),
            (None, _) => div().flex_1().h_full().child(self.render_empty(cx)).into_any_element(),
        };

        let right = self.render_right_panel(window, cx);
        let title = project.as_ref().map(|p| format!("{} — {}", p.name, crate::paths::tildify(&p.path))).unwrap_or_default();
        window.set_window_title(&if title.is_empty() { "Capitaine".to_string() } else { format!("{title} · Capitaine") });

        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::add_project))
            .on_action(cx.listener(Self::on_new_terminal))
            .on_action(cx.listener(Self::on_new_agent))
            .on_action(cx.listener(Self::on_close))
            .on_action(cx.listener(Self::on_split_right))
            .on_action(cx.listener(Self::on_split_down))
            .on_action(cx.listener(Self::on_next_pane))
            .on_action(cx.listener(Self::on_prev_pane))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_prev_tab))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_toggle_agent_view))
            .on_action(cx.listener(Self::on_toggle_right_panel))
            .on_action(cx.listener(Self::on_find_file))
            .on_action(cx.listener(Self::on_toggle_preview))
            .on_action(cx.listener(|this, _: &CheckForUpdates, _, cx| this.update_card.update(cx, |card, cx| card.check_on_demand(cx))))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                let window_width = |_: &MouseMoveEvent| window.viewport_size().width;
                if event.pressed_button != Some(MouseButton::Left) {
                    this.resizing_right = false;
                    this.resizing_sidebar = false;
                    this.divider_drag = None;
                    return;
                }
                if this.resizing_sidebar {
                    this.sidebar_width = event.position.x.clamp(px(180.), px(560.));
                    cx.notify();
                }
                if this.resizing_right {
                    let width = window_width(event) - event.position.x;
                    this.right_width = width.clamp(px(240.), px(720.));
                    cx.notify();
                }
                if let Some(drag) = &this.divider_drag {
                    let b = drag.split_bounds;
                    let fraction = match drag.direction {
                        SplitDirection::Row => (event.position.x - b.origin.x) / b.size.width,
                        SplitDirection::Column => (event.position.y - b.origin.y) / b.size.height,
                    };
                    if let Some(tab) = this.tabs.get_mut(&drag.tab_id)
                        && let Some(LayoutNode::Split { sizes, .. }) = node_at(&tab.layout, &drag.path)
                    {
                        let next = layout::drag_sizes(sizes, drag.index, fraction);
                        tab.layout.resize(&drag.path, next);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.resizing_sidebar || this.resizing_right || this.divider_drag.is_some() {
                    this.resizing_right = false;
                    this.resizing_sidebar = false;
                    this.divider_drag = None;
                    this.schedule_save(cx);
                }
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::fg())
            .child(
                TitleBar::new().child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icons::logo().size(px(16.)))
                        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("Capitaine"))
                        .when_some(project, |this, p| this.child(div().text_size(px(12.)).text_color(theme::faint()).child(p.name)))
                        .child({
                            let open = self.sidebar_open;
                            icon_button("toggle-sidebar", "panel-left", if open { "Masquer la barre latérale" } else { "Afficher la barre latérale" })
                                .when(!open, |d| d.text_color(theme::accent()))
                                .on_click(cx.listener(|this, _, window, cx| this.on_toggle_sidebar(&ToggleSidebar, window, cx)))
                        })
                        // Linux and Windows have no menu bar: the app's menus are behind ⋯.
                        .when(!cfg!(target_os = "macos"), |this| this.child(self.render_app_menu())),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.sidebar_open, |this| this.child(self.render_sidebar(cx)))
                    .child(content)
                    .children(right),
            )
            .child(self.usage.clone())
            .child(self.update_card.clone())
            .when(self.search_open, |this| this.children(self.search.as_ref().map(|(_, s, _)| s.clone())))
    }
}

fn node_at<'a>(node: &'a LayoutNode, path: &[usize]) -> Option<&'a LayoutNode> {
    let mut cursor = node;
    for index in path {
        let LayoutNode::Split { children, .. } = cursor else { return None };
        cursor = children.get(*index)?;
    }
    Some(cursor)
}
