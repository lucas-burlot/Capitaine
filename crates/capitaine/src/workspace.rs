//! The window: projects on the left, the active project's tabs on the right, each tab a layout
//! of terminals split side by side or stacked.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme, TitleBar};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::{actions::*, notifications};
use agents::sessions::{self as claude_sessions, SavedAgent};
use agents::status::{self as agent_status, AgentMessage, AgentSession, AgentState, BlockKind};
use chat::{ChatOptions, ChatView, ChatViewEvent};
use files::editor::{EditorEvent, EditorView};
use files::explorer::{ExplorerEvent, FileExplorer};
use files::search::{FileSearch, SearchEvent};
use git::BranchInfo;
use git_ui::diff_view::{DiffRequest, DiffView, DiffViewEvent};
use git_ui::panel::{GitPanel, GitPanelEvent};
use pages::{ClaudeConfigPage, DockerPage, PageEvent, UsageFooter};
use store::layout::{self, LayoutNode, SplitDirection};
use store::projects::{Project, ProjectStore};
use store::session::AgentKind;
use store::session::{self, SavedPane, SavedSession, SavedTab, SavedTerminal, SavedWorkspace};
use store::settings::AgentSettings;
use store::ui_state::{UiState, WindowPlace};
use terminal::view::{TerminalView, TerminalViewEvent};
use terminal::{GridSize, StartOptions};
use ui::widgets::{icon_button, large_button};
use ui::{icons, theme};

mod commands;
mod editors;
mod events;
mod home;
mod palette;
mod pane_grid;
mod panes;
mod persistence;
mod projects;
mod rename;
mod review;
mod right_panel;
mod schedules;
mod settings;
mod sidebar;
mod tab_bar;
mod title_bar;

use pane_grid::node_at;
use sidebar::status_dot;

// What the end-to-end test and the screenshots tool drive the window with.
#[cfg(feature = "headless")]
mod hooks;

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

/// What covers the tabs: the home screen, the full-screen Git review, or a page from the header.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    /// Every agent, by what it needs from you, and a box to start a new one.
    Home,
    /// The active project's Git panel and diff, full screen.
    Review,
    ClaudeConfig,
    Docker,
    Settings,
    /// The scheduled tasks: agents that start on their own.
    Schedules,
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
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme::panel_2())
            .border_1()
            .border_color(theme::accent().opacity(0.5))
            .text_size(px(13.))
            .text_color(theme::fg())
            .child(self.name.clone())
    }
}

/// Which tabs a bulk close from a tab's menu takes.
#[derive(Clone, Copy)]
enum CloseGroup {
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

/// Bounds of each split container from its last paint, keyed by tab id and path in the layout.
type SplitBounds = std::rc::Rc<std::cell::RefCell<HashMap<(String, Vec<usize>), Bounds<Pixels>>>>;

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
    /// The box at the top of the home screen.
    launcher: Option<home::Launcher>,
    /// The Paramètres tab shown, and the agents' accounts its Comptes tab lists (read when shown).
    settings_tab: settings::SettingsTab,
    accounts: Option<Vec<agents::accounts::Account>>,
    /// The scheduled tasks, and their page's form.
    schedules: store::schedules::Schedules,
    schedules_page: schedules::SchedulesPage,
    /// The agent whose changes the review was opened for (its comments go to it).
    review_agent: Option<String>,
    review: review::ReviewState,
    palette: Option<palette::Palette>,
    palette_open: bool,
    update_card: Entity<crate::updater::UpdateCard>,
    editor_subscriptions: HashMap<String, Subscription>,
    divider_drag: Option<DividerDrag>,
    /// Bounds of each split container from its last paint, keyed by tab id and path.
    split_bounds: SplitBounds,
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
    WindowPlace {
        x: f32::from(b.origin.x),
        y: f32::from(b.origin.y),
        width: f32::from(b.size.width),
        height: f32::from(b.size.height),
        maximized,
    }
}

const SAVE_DEBOUNCE: Duration = Duration::from_secs(1);
// Screens change without the workspace knowing; this bounds what a crash can lose.
const SAVE_INTERVAL: Duration = Duration::from_secs(30);
const BRANCH_POLL: Duration = Duration::from_secs(10);
/// How often the terminals' processes are looked through for agents that don't report.
const PROGRAM_POLL: Duration = Duration::from_secs(3);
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
        let fallback =
            if self.view.is_chat() { format!("Claude {}", self.number) } else { format!("Terminal {}", self.number) };
        self.custom_title
            .clone()
            .or_else(|| self.shell_title.as_deref().map(clean_shell_title).filter(|t| !t.is_empty()))
            .unwrap_or(fallback)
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
            right_view: match ui.right_view.as_str() {
                "git" => RightView::Git,
                _ => RightView::Files,
            },
            explorers: HashMap::new(),
            search: None,
            search_open: false,
            page: None,
            config_pages: HashMap::new(),
            docker_page: None,
            usage: cx.new(UsageFooter::new),
            launcher: None,
            settings_tab: Default::default(),
            accounts: None,
            schedules: store::schedules::Schedules::load(),
            schedules_page: Default::default(),
            review_agent: None,
            review: Default::default(),
            palette: None,
            palette_open: false,
            update_card: cx.new(crate::updater::UpdateCard::new),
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
        this.start_schedule_timer(window, cx);
        // Nothing to come back to: the home screen, to start an agent.
        if this.tabs.is_empty() && !this.projects.list().is_empty() {
            this.page = Some(Page::Home);
        }

        // A notification clicked: the window comes forward on the agent it was about.
        this._tasks.push(cx.spawn_in(window, async move |this, cx| {
            while let Ok(pane_id) = clicked.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    window.activate_window();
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
        // The agents that don't report their state (Gemini, Codex) are found in the terminals' processes.
        this._tasks.push(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRAM_POLL).await;
                let Ok(shells) = this.update(cx, |this, cx| this.terminal_shells(cx)) else { break };
                let found =
                    cx.background_executor().spawn(async move { claude_sessions::find_programs(&shells) }).await;
                if this.update(cx, |this, cx| this.apply_programs(found, cx)).is_err() {
                    break;
                }
            }
        }));
        this._tasks.push(cx.spawn(async move |this, cx| {
            loop {
                let Ok(paths) = this.update(cx, |this, _| {
                    this.projects.list().iter().map(|p| (p.id.clone(), p.path.clone())).collect::<Vec<_>>()
                }) else {
                    break;
                };
                let branches = cx
                    .background_executor()
                    .spawn(async move {
                        paths
                            .into_iter()
                            .filter_map(|(id, path)| git::branch_info(&path).map(|b| (id, b)))
                            .collect::<HashMap<_, _>>()
                    })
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
            _ if page.is_some() => {
                div().flex().flex_col().flex_1().min_w_0().h_full().children(page).into_any_element()
            }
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
        let title =
            project.as_ref().map(|p| format!("{} — {}", p.name, store::paths::tildify(&p.path))).unwrap_or_default();
        window.set_window_title(&if title.is_empty() {
            "Capitaine".to_string()
        } else {
            format!("{title} · Capitaine")
        });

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
            .on_action(cx.listener(Self::on_next_problem))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.toggle_page(Page::Settings, window, cx)))
            .on_action(cx.listener(|this, _: &GoHome, window, cx| this.go_home(window, cx)))
            .on_action(cx.listener(|this, _: &OpenReview, window, cx| this.open_review(window, cx)))
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)))
            .on_action(cx.listener(|this, _: &CheckForUpdates, _, cx| {
                this.update_card.update(cx, |card, cx| card.check_on_demand(cx))
            }))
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
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.resizing_sidebar || this.resizing_right || this.divider_drag.is_some() {
                        this.resizing_right = false;
                        this.resizing_sidebar = false;
                        this.divider_drag = None;
                        this.schedule_save(cx);
                    }
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::fg())
            .child(self.render_header(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.sidebar_open, |this| this.child(self.render_sidebar(cx)))
                    .child(content)
                    .children(right),
            )
            .when(self.search_open, |this| this.children(self.search.as_ref().map(|(_, s, _)| s.clone())))
            .children(self.render_palette(cx))
            .children(self.render_delete_schedule(cx))
    }
}
