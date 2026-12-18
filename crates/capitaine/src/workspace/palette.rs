//! The search over everything (Ctrl K): the app's actions, every agent, the projects and the active
//! project's files, in one list; Enter runs the one picked.

use std::time::Instant;

use gpui_kit::component::input::{Input, InputEvent, InputState};

use super::*;

/// The palette's state, kept between openings (the file list is read again when stale).
pub(super) struct Palette {
    input: Entity<InputState>,
    selected: usize,
    /// The active project's files: (project id, paths relative to it, read at).
    files: Option<(String, Vec<String>, Instant)>,
    _subscription: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Home,
    NewAgent(AgentKind),
    NewTerminal,
    Review,
    Skills,
    Docker,
    Settings,
    Schedules,
    AddProject,
    FindFile,
    Sidebar,
    RightPanel,
    SwitchView,
    Updates,
}

const COMMANDS: [(&str, Command); 16] = [
    ("Accueil", Command::Home),
    ("Nouvel agent Claude", Command::NewAgent(AgentKind::Claude)),
    ("Nouvel agent Gemini", Command::NewAgent(AgentKind::Gemini)),
    ("Nouvel agent Codex", Command::NewAgent(AgentKind::Codex)),
    ("Nouveau terminal", Command::NewTerminal),
    ("Revue Git du projet", Command::Review),
    ("Skills et agents", Command::Skills),
    ("Docker", Command::Docker),
    ("Tâches planifiées", Command::Schedules),
    ("Paramètres", Command::Settings),
    ("Ajouter un projet", Command::AddProject),
    ("Retrouver un fichier", Command::FindFile),
    ("Afficher ou masquer la barre latérale", Command::Sidebar),
    ("Afficher ou masquer le panneau de droite", Command::RightPanel),
    ("Basculer l’agent entre chat et terminal", Command::SwitchView),
    ("Rechercher les mises à jour", Command::Updates),
];

/// One line of the list.
#[derive(Clone)]
enum Item {
    Command(&'static str, Command),
    Agent {
        pane_id: String,
        title: String,
        project: String,
        state: AgentState,
        kind: Option<BlockKind>,
        /// Its state as the list says it.
        label: &'static str,
        app: String,
    },
    Project {
        id: String,
        name: String,
    },
    File {
        project_id: String,
        path: String,
    },
}

const FILES_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(5);
const SHOWN: usize = 40;

fn score(text: &str, query: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    files::fuzzy_score(&text.to_lowercase(), query)
}

impl Workspace {
    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            return self.close_palette(window, cx);
        }
        if self.palette.is_none() {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("Rechercher un fichier, un agent, une action"));
            let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    if let Some(p) = this.palette.as_mut() {
                        p.selected = 0;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.run_selected(window, cx),
                _ => {}
            });
            self.palette = Some(Palette { input, selected: 0, files: None, _subscription: subscription });
        }
        self.search_open = false;
        self.palette_open = true;
        self.load_palette_files(cx);
        if let Some(palette) = &mut self.palette {
            palette.selected = 0;
            let input = palette.input.clone();
            input.update(cx, |state, cx| state.set_value("", window, cx));
            window.focus(&input.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    #[cfg(feature = "headless")]
    pub(super) fn set_palette_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = &self.palette {
            palette.input.update(cx, |state, cx| state.set_value(query.to_string(), window, cx));
        }
    }

    /// The active project's files, read in the background when missing or stale.
    fn load_palette_files(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.active_project().cloned() else { return };
        let fresh = self
            .palette
            .as_ref()
            .and_then(|p| p.files.as_ref())
            .is_some_and(|(id, _, at)| *id == project.id && at.elapsed() < FILES_MAX_AGE);
        if fresh {
            return;
        }
        cx.spawn(async move |this, cx| {
            let root = project.path.clone();
            let files = cx.background_executor().spawn(async move { files::project_files(&root) }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(p) = this.palette.as_mut() {
                    p.files = Some((project.id.clone(), files, Instant::now()));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What the query finds: agents, projects and actions first, then files.
    fn palette_items(&self, cx: &App) -> Vec<Item> {
        let Some(palette) = &self.palette else { return Vec::new() };
        let query = palette.input.read(cx).value().trim().to_lowercase();
        let mut scored: Vec<(usize, Item)> = Vec::new();
        for project in self.projects.list() {
            for pane_id in self.pane_order.get(&project.id).into_iter().flatten() {
                let Some(pane) = self.panes.get(pane_id) else { continue };
                let Some(agent) = &pane.agent else { continue };
                let title = pane.label();
                if let Some(s) = score(&format!("{title} {}", project.name), &query) {
                    scored.push((
                        s,
                        Item::Agent {
                            pane_id: pane.id.clone(),
                            title,
                            project: project.name.clone(),
                            state: agent.state,
                            kind: agent.kind,
                            label: agent.state_text(),
                            app: agent.app.clone(),
                        },
                    ));
                }
            }
        }
        if !query.is_empty() {
            for project in self.projects.list() {
                if let Some(s) = score(&project.name, &query) {
                    scored.push((s + 1, Item::Project { id: project.id.clone(), name: project.name.clone() }));
                }
            }
        }
        for (label, command) in COMMANDS {
            if let Some(s) = score(label, &query) {
                scored.push((s + 2, Item::Command(label, command)));
            }
        }
        scored.sort_by_key(|(s, _)| *s);
        let mut items: Vec<Item> = scored.into_iter().map(|(_, i)| i).collect();
        if !query.is_empty()
            && let Some((project_id, files, _)) = &palette.files
        {
            let query = query.replace(' ', "");
            let mut found: Vec<(usize, &String)> =
                files.iter().filter_map(|f| files::fuzzy_score(&f.to_lowercase(), &query).map(|s| (s, f))).collect();
            found.sort_by_key(|(s, f)| (*s, f.len()));
            items.extend(
                found
                    .into_iter()
                    .take(SHOWN)
                    .map(|(_, f)| Item::File { project_id: project_id.clone(), path: f.clone() }),
            );
        }
        items.truncate(SHOWN);
        items
    }

    #[cfg(feature = "headless")]
    pub(super) fn palette_item_labels(&self, cx: &App) -> Vec<String> {
        self.palette_items(cx)
            .into_iter()
            .map(|item| match item {
                Item::Command(label, _) => label.to_string(),
                Item::Agent { title, .. } => title,
                Item::Project { name, .. } => name,
                Item::File { path, .. } => path,
            })
            .collect()
    }

    fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.palette_items(cx);
        let selected = self.palette.as_ref().map(|p| p.selected).unwrap_or(0);
        if let Some(item) = items.get(selected.min(items.len().saturating_sub(1))).cloned() {
            self.run_item(item, window, cx);
        }
    }

    fn run_item(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        match item {
            Item::Agent { pane_id, .. } => self.focus_pane(&pane_id, window, cx),
            Item::Project { id, .. } => {
                self.page = None;
                self.select_project(&id, window, cx);
            }
            Item::File { project_id, path } => {
                if let Some(root) = self.projects.get(&project_id).map(|p| p.path.clone()) {
                    self.open_file(&project_id, std::path::Path::new(&root).join(path), window, cx);
                }
            }
            Item::Command(_, command) => match command {
                Command::Home => self.go_home(window, cx),
                Command::NewAgent(kind) => self.new_agent_of(kind, AgentSettings::load().chat, window, cx),
                Command::NewTerminal => self.on_new_terminal(&NewTerminal, window, cx),
                Command::Review => self.open_review(window, cx),
                Command::Skills => self.toggle_page(Page::ClaudeConfig, window, cx),
                Command::Docker => self.toggle_page(Page::Docker, window, cx),
                Command::Settings => self.toggle_page(Page::Settings, window, cx),
                Command::Schedules => self.open_schedules(window, cx),
                Command::AddProject => self.add_project(&AddProject, window, cx),
                Command::FindFile => self.on_find_file(&FindFile, window, cx),
                Command::Sidebar => self.on_toggle_sidebar(&ToggleSidebar, window, cx),
                Command::RightPanel => self.on_toggle_right_panel(&ToggleRightPanel, window, cx),
                Command::SwitchView => self.on_toggle_agent_view(&ToggleAgentView, window, cx),
                Command::Updates => self.update_card.update(cx, |card, cx| card.check_on_demand(cx)),
            },
        }
        cx.notify();
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.palette_open {
            return None;
        }
        let palette = self.palette.as_ref()?;
        let items = self.palette_items(cx);
        let count = items.len();
        let selected = palette.selected.min(count.saturating_sub(1));
        let rows: Vec<AnyElement> = items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                let (glyph, label, detail, kind): (AnyElement, String, Option<String>, String) = match &item {
                    Item::Command(label, _) => (
                        icons::icon("chevron-right").size(px(14.)).into_any_element(),
                        label.to_string(),
                        None,
                        "Action".into(),
                    ),
                    Item::Agent { pane_id, title, project, state, kind, label, app } => (
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(sidebar::status_glyph(&format!("palette-{pane_id}"), *state, *kind))
                            .children(icons::agent_logo(app).map(|logo| logo.size(px(13.))))
                            .into_any_element(),
                        title.clone(),
                        Some(project.clone()),
                        label.to_string(),
                    ),
                    Item::Project { name, .. } => {
                        (icons::icon("folder").size(px(14.)).into_any_element(), name.clone(), None, "Projet".into())
                    }
                    Item::File { path, .. } => {
                        let name = path.rsplit('/').next().unwrap_or(path).to_string();
                        let dir = path.rsplit_once('/').map(|(d, _)| d.to_string());
                        (
                            ui::file_icons::file_icon(&name, false, false).size(px(16.)).into_any_element(),
                            name,
                            dir,
                            "Fichier".into(),
                        )
                    }
                };
                div()
                    .id(SharedString::from(format!("palette-item-{i}")))
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(38.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(i == selected, |d| d.bg(theme::raised()))
                    .hover(|d| d.bg(theme::panel_2()))
                    .on_click(cx.listener(move |this, _, window, cx| this.run_item(item.clone(), window, cx)))
                    .child(div().flex().w(px(16.)).justify_center().child(glyph))
                    .child(div().flex_shrink_0().max_w(relative(0.6)).truncate().child(label))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::mono_family())
                            .text_size(px(11.5))
                            .text_color(theme::faint())
                            .child(detail.unwrap_or_default()),
                    )
                    .child(div().flex_shrink_0().text_size(px(12.)).text_color(theme::muted()).child(kind))
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .id("palette")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(108.))
                .bg(theme::bg().opacity(0.72))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_palette(window, cx)))
                .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "up" => {
                            if let Some(p) = this.palette.as_mut() {
                                p.selected = p.selected.saturating_sub(1);
                            }
                        }
                        "down" => {
                            if let Some(p) = this.palette.as_mut() {
                                p.selected = (p.selected + 1).min(count.saturating_sub(1));
                            }
                        }
                        "escape" => this.close_palette(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(600.))
                        .max_h(px(520.))
                        .flex()
                        .flex_col()
                        .rounded(px(14.))
                        .bg(theme::surface())
                        .border_1()
                        .border_color(theme::line_strong())
                        .shadow_lg()
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .h(px(50.))
                                .px(px(14.))
                                .border_b_1()
                                .border_color(theme::line())
                                .text_color(theme::muted())
                                .child(icons::icon("search").size(px(16.)))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&palette.input).appearance(false).text_size(px(14.5))),
                                ),
                        )
                        .child(
                            div()
                                .id("palette-list")
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .p_2()
                                .overflow_y_scroll()
                                .children(rows)
                                .when(count == 0, |d| {
                                    d.child(
                                        div()
                                            .px(px(10.))
                                            .py(px(12.))
                                            .text_size(px(13.))
                                            .text_color(theme::muted())
                                            .child("Rien ne correspond."),
                                    )
                                }),
                        ),
                )
                .into_any_element(),
        )
    }
}
