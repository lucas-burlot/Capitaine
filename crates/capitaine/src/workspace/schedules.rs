//! Scheduled tasks: agents that start on their own, on the days and at the time chosen (a review
//! of the project, the tests, sorting the issues…). The page lists them and edits them; a timer starts
//! the ones that are due, in a tab of their project, without taking the window from what you're
//! doing, and a notification says so.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::switch::Switch;
use jiff::ZonedDateTime;
use jiff::civil::DateTime;
use store::schedules::{self, DAY_LETTERS, EVERY_DAY, ScheduledTask, WEEKDAYS};
use store::settings::{PERMISSION_MODES, mode_label};
use ui::widgets::{ButtonTone, badge, button, empty_state, icon_tile, kbd, page_column, page_header, section_label};

use super::home::{agent_start, chip, framed, menu_chip};
use super::*;

/// How often the timer looks for tasks that are due.
const POLL: Duration = Duration::from_secs(20);
const WIDTH: f32 = 880.;

/// The example the page offers when there is no task yet.
const EXAMPLE_NAME: &str = "Point sur le projet";
const EXAMPLE_PROMPT: &str = "Fais le point sur le projet : ce qui a changé depuis la dernière fois \
(commits, branches), l'état des tests, et les TODO ou FIXME récents. Ne modifie rien. Termine par trois \
lignes : ce que je devrais regarder en premier, et pourquoi.";

/// The page's state: the form when it's open, the tasks making their isolated copy, and why a
/// task's last start failed.
#[derive(Default)]
pub(super) struct SchedulesPage {
    form: Option<Form>,
    busy: HashSet<String>,
    errors: HashMap<String, String>,
    /// The task whose deletion is being confirmed, and the dialog's focus (Échap, Entrée).
    deleting: Option<(String, FocusHandle)>,
}

/// The form of a new task, or of the one being changed.
struct Form {
    /// The task being changed; None for a new one.
    id: Option<String>,
    name: Entity<InputState>,
    prompt: Entity<TextareaState>,
    time: Entity<InputState>,
    project: Option<String>,
    days: [bool; 7],
    agent: AgentKind,
    chat: bool,
    isolated: bool,
    mode: String,
    error: Option<String>,
}

fn local_now() -> DateTime {
    ZonedDateTime::now().datetime()
}

impl Workspace {
    /// Starts the timer that runs the tasks when they're due (and, at launch, those whose time
    /// came earlier today while the app was closed).
    pub(super) fn start_schedule_timer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._tasks.push(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if this.update_in(cx, |this, window, cx| this.run_due_schedules(local_now(), window, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// Starts the tasks due at `now`, each once.
    pub(super) fn run_due_schedules(&mut self, now: DateTime, window: &mut Window, cx: &mut Context<Self>) {
        for task in self.schedules.take_due(now) {
            self.run_schedule(task, false, window, cx);
        }
    }

    /// Starts a task's agent: in the background when the timer starts it, in front when it's
    /// started by hand.
    fn run_schedule(&mut self, task: ScheduledTask, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(&task.project_id).cloned() else {
            self.schedules_page.errors.insert(task.id.clone(), "Son projet n'est plus dans Capitaine.".into());
            cx.notify();
            return;
        };
        self.schedules_page.errors.remove(&task.id);
        if !task.isolated {
            return self.start_scheduled(&task, &project, project.path.clone(), show, window, cx);
        }
        self.schedules_page.busy.insert(task.id.clone());
        cx.notify();
        let (path, id, name) = (project.path.clone(), project.id.clone(), task.name.clone());
        cx.spawn_in(window, async move |this, cx| {
            let made = cx.background_executor().spawn(async move { crate::worktrees::create(&path, &id, &name) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.schedules_page.busy.remove(&task.id);
                match made {
                    Ok(dir) => {
                        let dir = dir.to_string_lossy().into_owned();
                        this.start_scheduled(&task, &project, dir, show, window, cx);
                    }
                    Err(error) => {
                        log::error!("tâche planifiée « {} » : copie isolée impossible : {error:#}", task.name);
                        this.schedules_page
                            .errors
                            .insert(task.id.clone(), format!("Copie isolée impossible : {error}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn start_scheduled(
        &mut self,
        task: &ScheduledTask,
        project: &Project,
        cwd: String,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = agent_start(&cwd, &task.prompt, task.chat, &task.mode, task.agent);
        let pane_id = if show {
            self.active_project = Some(project.id.clone());
            self.new_tab(&project.id, start, window, cx);
            self.current_tab().map(|t| t.active_pane.clone())
        } else {
            Some(self.open_background_tab(&project.id, start, window, cx))
        };
        let Some(pane_id) = pane_id else { return };
        if task.chat
            && !task.prompt.is_empty()
            && let Some(PaneView::Chat(chat)) = self.panes.get(&pane_id).map(|p| p.view.clone())
        {
            chat.update(cx, |chat, cx| chat.send(&task.prompt, cx));
        }
        self.name_pane(&pane_id, Some(task.name.clone()));
        if !show {
            if let Some(pane) = self.panes.get_mut(&pane_id) {
                pane.unread = true;
            }
            notifications::scheduled_started(&task.name, &project.name, &pane_id, self.notification_clicks.clone());
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// A new tab in a project, without showing it: the page, the project and the tab in front stay.
    fn open_background_tab(
        &mut self,
        project_id: &str,
        start: PaneStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let tab_id = new_id();
        let pane_id = self.create_pane(project_id, &tab_id, None, start, window, cx);
        self.tabs.insert(
            tab_id.clone(),
            Tab {
                id: tab_id.clone(),
                project_id: project_id.to_string(),
                layout: layout::pane(&pane_id),
                active_pane: pane_id.clone(),
                custom_title: None,
                diff: None,
                editor: None,
            },
        );
        self.tab_order.entry(project_id.to_string()).or_default().push(tab_id.clone());
        let active = self.active_tab.entry(project_id.to_string()).or_default();
        if active.as_ref().is_none_or(|t| !self.tabs.contains_key(t)) {
            *active = Some(tab_id);
        }
        pane_id
    }

    pub(super) fn open_schedules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Some(Page::Schedules) {
            self.toggle_page(Page::Schedules, window, cx);
        }
    }

    /// Opens the form: on a task to change it, or on a new one (the example when asked).
    fn open_form(&mut self, task: Option<ScheduledTask>, example: bool, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = AgentSettings::load();
        let blank = ScheduledTask {
            id: new_id(),
            name: if example { EXAMPLE_NAME.into() } else { String::new() },
            project_id: self.active_project.clone().unwrap_or_default(),
            prompt: if example { EXAMPLE_PROMPT.into() } else { String::new() },
            time: jiff::civil::Time::new(8, 30, 0, 0).expect("08:30"),
            days: WEEKDAYS,
            agent: defaults.agent,
            chat: true,
            isolated: false,
            // A review reads and doesn't write: Plan keeps it from changing anything.
            mode: if example { "plan".into() } else { defaults.permission_mode.unwrap_or_else(|| "default".into()) },
            enabled: true,
            settled_until: None,
            last_run: None,
        };
        let editing = task.is_some();
        let task = task.unwrap_or(blank);
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Point sur le projet, tests, tri des issues…")
                .default_value(task.name.clone())
        });
        let time = cx.new(|cx| {
            InputState::new(window, cx).placeholder("08:30").default_value(schedules::format_time(task.time))
        });
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 12)
                .placeholder("Ce que l'agent doit faire, comme tu le lui écrirais.")
        });
        prompt.update(cx, |state, cx| state.set_value(task.prompt.clone(), window, cx));
        let focus = if editing || example { prompt.read(cx).focus_handle(cx) } else { name.read(cx).focus_handle(cx) };
        window.focus(&focus, cx);
        self.schedules_page.form = Some(Form {
            id: editing.then(|| task.id.clone()),
            name,
            prompt,
            time,
            project: Some(task.project_id).filter(|p| !p.is_empty()),
            days: task.days,
            agent: task.agent,
            chat: task.chat,
            isolated: task.isolated,
            mode: task.mode,
            error: None,
        });
        cx.notify();
    }

    /// The form, on the example (the screenshot tool).
    #[cfg(feature = "headless")]
    pub(super) fn schedules_page_form_example(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_form(None, true, window, cx);
    }

    pub(super) fn close_form(&mut self, cx: &mut Context<Self>) {
        self.schedules_page.form = None;
        cx.notify();
    }

    /// Saves the form's task, when it's complete.
    fn save_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.schedules_page.form.as_mut() else { return };
        let name = form.name.read(cx).value().trim().to_string();
        let prompt = form.prompt.read(cx).value().trim().to_string();
        let time = schedules::parse_time(&form.time.read(cx).value());
        let project = form.project.clone().filter(|p| self.projects.get(p).is_some());
        let error = match (&project, time) {
            _ if name.is_empty() => Some("Donne-lui un nom."),
            _ if prompt.is_empty() => Some("Écris ce que l'agent doit faire."),
            (None, _) => Some("Choisis le projet où il travaille."),
            (_, None) => Some("L'heure s'écrit 08:30 (ou 8h30)."),
            _ if !form.days.contains(&true) => Some("Choisis au moins un jour."),
            _ => None,
        };
        if let Some(error) = error {
            form.error = Some(error.into());
            cx.notify();
            return;
        }
        let id = form.id.clone().unwrap_or_else(new_id);
        let previous = self.schedules.get(&id).cloned();
        let task = ScheduledTask {
            id,
            name,
            project_id: project.expect("projet vérifié"),
            prompt,
            time: time.expect("heure vérifiée"),
            days: form.days,
            agent: form.agent,
            chat: form.chat,
            isolated: form.isolated,
            mode: form.mode.clone(),
            enabled: previous.as_ref().is_none_or(|p| p.enabled),
            settled_until: None,
            last_run: previous.and_then(|p| p.last_run),
        };
        self.schedules.put(task, local_now());
        self.close_form(cx);
    }

    /// Asks to confirm, in the window's own dialog.
    pub(super) fn delete_schedule(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.schedules.get(&id).is_none() {
            return;
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.schedules_page.deleting = Some((id, focus));
        cx.notify();
    }

    pub(super) fn finish_delete(&mut self, confirm: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.schedules_page.deleting.take() else { return };
        if confirm {
            self.schedules.remove(&id);
            self.schedules_page.errors.remove(&id);
            if self.schedules_page.form.as_ref().is_some_and(|f| f.id.as_deref() == Some(id.as_str())) {
                self.schedules_page.form = None;
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The dialog that confirms a task's deletion, over the window.
    pub(super) fn render_delete_schedule(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, focus) = self.schedules_page.deleting.as_ref()?;
        let task = self.schedules.get(id)?;
        let project = self.projects.get(&task.project_id).map(|p| p.name.clone());
        let danger = theme::danger();
        let confirm = div()
            .id("schedule-delete-confirm")
            .flex()
            .items_center()
            .gap_2()
            .h(px(32.))
            .px_3()
            .rounded_md()
            .cursor_pointer()
            .bg(danger)
            .text_color(theme::bg())
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .hover(|d| d.bg(danger.opacity(0.85)))
            .child(icons::icon("trash").size(px(14.)).text_color(theme::bg()))
            .child("Supprimer")
            .child(kbd("Entrée", true))
            .on_click(cx.listener(|this, _, window, cx| this.finish_delete(true, window, cx)));
        let cancel = button("schedule-delete-cancel", "Annuler", ButtonTone::Secondary)
            .h(px(32.))
            .child(kbd("Échap", false))
            .on_click(cx.listener(|this, _, window, cx| this.finish_delete(false, window, cx)));
        Some(
            div()
                .id("schedule-delete")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_center()
                .bg(theme::bg().opacity(0.72))
                .track_focus(focus)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.finish_delete(false, window, cx)),
                )
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "escape" => this.finish_delete(false, window, cx),
                        "enter" => this.finish_delete(true, window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .w(px(440.))
                        .flex()
                        .flex_col()
                        .gap_4()
                        .p_6()
                        .rounded(px(16.))
                        .bg(theme::surface())
                        .border_1()
                        .border_color(theme::line_strong())
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(icon_tile("trash", danger, 40.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_size(px(16.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("Supprimer « {} » ?", task.name)),
                                )
                                .child(
                                    div().text_size(px(13.)).text_color(theme::muted()).child(
                                        "Elle ne partira plus. Les agents qu'elle a déjà lancés restent ouverts.",
                                    ),
                                ),
                        )
                        // What goes: when it ran, and where.
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2p5()
                                .px_3()
                                .py_2p5()
                                .rounded(px(10.))
                                .bg(theme::bg())
                                .border_1()
                                .border_color(theme::line())
                                .child(icons::icon("alarm-clock").size(px(15.)).text_color(theme::muted()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(theme::fg())
                                        .child(task.schedule_label()),
                                )
                                .children(project.map(|p| badge(p, theme::muted()))),
                        )
                        .child(div().flex().justify_end().gap_2().pt_1().child(cancel).child(confirm)),
                )
                .into_any_element(),
        )
    }

    /// The line under the home screen's box: the next task to start.
    pub(super) fn render_next_schedule(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = local_now();
        let (task, at) = self.schedules.next(now)?;
        let project = self.projects.get(&task.project_id).map(|p| p.name.clone()).unwrap_or_default();
        Some(
            div()
                .id("home-next-schedule")
                .flex()
                .items_center()
                .gap_2()
                .px_1()
                .cursor_pointer()
                .text_size(px(12.5))
                .text_color(theme::muted())
                .hover(|d| d.text_color(theme::fg()))
                .on_click(cx.listener(|this, _, window, cx| this.open_schedules(window, cx)))
                .child(icons::icon("alarm-clock").size(px(14.)).text_color(theme::accent()))
                .child(div().flex_shrink_0().text_color(theme::fg()).child(task.name.clone()))
                .child(div().truncate().child(format!("{project}, {}", schedules::when_label(at, now))))
                .into_any_element(),
        )
    }

    pub(super) fn render_schedules(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = local_now();
        let tasks: Vec<ScheduledTask> = self.schedules.list().to_vec();
        let form = self.schedules_page.form.is_some().then(|| self.render_form(cx));
        let editing = self.schedules_page.form.as_ref().and_then(|f| f.id.clone());

        let body = if tasks.is_empty() && form.is_none() {
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(empty_state(
                    "alarm-clock",
                    "Aucune tâche planifiée",
                    "Choisis les jours et l'heure, à n'importe quel moment de la journée : l'agent part seul, fait \
                     ce que tu lui as demandé, et t'attend dans la barre latérale.",
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("schedule-blank", "Nouvelle tâche", ButtonTone::Primary)
                                .on_click(cx.listener(|this, _, window, cx| this.open_form(None, false, window, cx))),
                        )
                        .child(
                            button("schedule-example", "Partir d'un exemple", ButtonTone::Secondary)
                                .on_click(cx.listener(|this, _, window, cx| this.open_form(None, true, window, cx))),
                        ),
                )
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> = tasks
                .iter()
                .filter(|t| editing.as_deref() != Some(t.id.as_str()))
                .map(|t| self.render_task(t, now, cx))
                .collect();
            div()
                .flex()
                .flex_col()
                .gap_5()
                .children(form)
                .when(!rows.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(section_label("Tâches", Some(tasks.len())))
                            .children(rows),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .text_size(px(12.))
                        .text_color(theme::faint())
                        .child(icons::icon("circle-dot").size(px(12.)).mt(px(2.)).text_color(theme::faint()))
                        .child(div().flex_1().min_w_0().child(
                            "Capitaine doit être ouvert pour lancer une tâche. S'il ne l'était pas à l'heure dite, \
                             elle part à l'ouverture, le jour même. L'agent s'ouvre dans un onglet de son projet, \
                             sans quitter ce que tu fais, et une notification te prévient.",
                        )),
                )
                .into_any_element()
        };

        let new_button = (self.schedules_page.form.is_none() && !tasks.is_empty()).then(|| {
            button("schedule-new", "Nouvelle tâche", ButtonTone::Primary)
                .on_click(cx.listener(|this, _, window, cx| this.open_form(None, false, window, cx)))
        });

        div()
            .id("schedules")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .child(
                div().px_8().pt_6().pb_5().border_b_1().border_color(theme::line()).child(
                    page_column(WIDTH).child(
                        page_header(
                            "alarm-clock",
                            "Tâches planifiées",
                            "Des agents qui partent seuls, les jours et à l'heure que tu choisis.",
                        )
                        .children(new_button),
                    ),
                ),
            )
            .child(
                div()
                    .id("schedules-body")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_8()
                    .py_6()
                    .child(page_column(WIDTH).child(body)),
            )
            .into_any_element()
    }

    /// A task's card: its name and project, when it starts, what it's told, and its actions.
    fn render_task(&self, task: &ScheduledTask, now: DateTime, cx: &mut Context<Self>) -> AnyElement {
        let project = self.projects.get(&task.project_id).map(|p| p.name.clone());
        let busy = self.schedules_page.busy.contains(&task.id);
        let error = self.schedules_page.errors.get(&task.id).cloned().or_else(|| {
            project
                .is_none()
                .then(|| "Son projet n'est plus dans Capitaine : modifie-la pour en choisir un.".to_string())
        });
        let mut how = vec![task.agent.label(), if task.chat { "En chat" } else { "Dans un terminal" }];
        // The other agents' modes are their own, picked in the chat.
        if task.agent.is_claude() {
            how.push(mode_label(&task.mode));
        }
        if task.isolated {
            how.push("copie isolée");
        }
        let mut when = Vec::new();
        match task.next_run(now) {
            Some(at) if task.due(now) || at <= now => when.push("Part maintenant".to_string()),
            Some(at) => when.push(format!("Prochain départ {}", schedules::when_label(at, now))),
            None if !task.enabled => when.push("En pause".to_string()),
            None => {}
        }
        if let Some(last) = task.last_run {
            when.push(format!("dernier {}", schedules::when_label(last, now)));
        }
        let on = task.enabled;
        let id = task.id.clone();
        div()
            .id(SharedString::from(format!("schedule-{}", task.id)))
            .flex()
            .items_start()
            .gap_3()
            .p_4()
            .rounded(px(12.))
            .border_1()
            .border_color(theme::line())
            .bg(if on { theme::surface() } else { transparent_black() })
            .child(icon_tile("alarm-clock", if on { theme::accent() } else { theme::muted() }, 34.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(14.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(!on, |d| d.text_color(theme::muted()))
                                    .child(task.name.clone()),
                            )
                            .children(project.map(|p| badge(p, theme::muted()))),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(if on { theme::fg() } else { theme::muted() })
                            .child(format!("{} · {}", task.schedule_label(), how.join(" · "))),
                    )
                    .child(div().truncate().text_size(px(12.5)).text_color(theme::muted()).child(task.prompt.clone()))
                    .child(match error {
                        Some(error) => div().text_size(px(12.)).text_color(theme::danger_text()).child(error),
                        None => {
                            div().text_size(px(12.)).text_color(theme::faint()).child(capitalize(&when.join(" · ")))
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .child(
                        button(
                            SharedString::from(format!("schedule-run-{}", task.id)),
                            if busy { "Copie en cours…" } else { "Lancer maintenant" },
                            ButtonTone::Secondary,
                        )
                        .h(px(30.))
                        .when(busy, |d| d.opacity(0.6))
                        .on_click({
                            let id = id.clone();
                            cx.listener(move |this, _, window, cx| {
                                if this.schedules_page.busy.contains(&id) {
                                    return;
                                }
                                let Some(task) = this.schedules.get(&id).cloned() else { return };
                                this.schedules.mark_run(&id, local_now());
                                this.run_schedule(task, true, window, cx);
                            })
                        }),
                    )
                    .child(
                        ui::widgets::icon_button(
                            SharedString::from(format!("schedule-edit-{}", task.id)),
                            "pencil",
                            "Modifier",
                        )
                        .on_click({
                            let id = id.clone();
                            cx.listener(move |this, _, window, cx| {
                                let task = this.schedules.get(&id).cloned();
                                this.open_form(task, false, window, cx);
                            })
                        }),
                    )
                    .child(
                        ui::widgets::icon_button(
                            SharedString::from(format!("schedule-delete-{}", task.id)),
                            "trash",
                            "Supprimer",
                        )
                        .on_click({
                            let id = id.clone();
                            cx.listener(move |this, _, window, cx| this.delete_schedule(id.clone(), window, cx))
                        }),
                    )
                    .child(
                        Switch::new(SharedString::from(format!("schedule-on-{}", task.id)))
                            .checked(on)
                            .tooltip(if on { "Mettre en pause" } else { "Reprendre" })
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                this.schedules.set_enabled(&id, *on, local_now());
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    /// The form: name, instructions, days and time, then how the agent starts.
    fn render_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(form) = &self.schedules_page.form else { return div().into_any_element() };
        let entity = cx.entity();
        let projects: Vec<(String, String)> =
            self.projects.list().iter().map(|p| (p.id.clone(), p.name.clone())).collect();
        let project_name = form.project.as_ref().and_then(|id| self.projects.get(id)).map(|p| p.name.clone());
        let mode = form.mode.clone();
        let field = |label: &'static str, content: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(label))
                .child(content)
        };
        let boxed = |content: AnyElement| {
            div()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme::line_strong())
                .bg(theme::bg())
                .child(content)
        };
        let update = |f: fn(&mut Form)| {
            cx.listener(move |this: &mut Workspace, _, _, cx| {
                if let Some(form) = this.schedules_page.form.as_mut() {
                    f(form);
                }
                cx.notify();
            })
        };

        let days = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .children(DAY_LETTERS.iter().enumerate().map(|(i, letter)| {
                let on = form.days[i];
                div()
                    .id(SharedString::from(format!("schedule-day-{i}")))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(30.))
                    .rounded_full()
                    .border_1()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .when(on, |d| {
                        d.bg(theme::tint(theme::accent(), 0.16))
                            .border_color(theme::tint(theme::accent(), 0.5))
                            .text_color(theme::accent())
                    })
                    .when(!on, |d| {
                        d.border_color(theme::line()).text_color(theme::muted()).hover(|d| d.bg(theme::panel_2()))
                    })
                    .child(*letter)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(form) = this.schedules_page.form.as_mut() {
                            form.days[i] = !form.days[i];
                        }
                        cx.notify();
                    }))
            }))
            .child(div().w(px(6.)))
            .child(
                chip("schedule-weekdays", "En semaine", form.days == WEEKDAYS).on_click(update(|f| f.days = WEEKDAYS)),
            )
            .child(
                chip("schedule-everyday", "Tous les jours", form.days == EVERY_DAY)
                    .on_click(update(|f| f.days = EVERY_DAY)),
            )
            .child(div().w(px(6.)))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).child("à"))
            .child(boxed(Input::new(&form.time).appearance(false).text_size(px(13.5)).into_any_element()).w(px(92.)));

        let how = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(framed({
                let e = entity.clone();
                let current = form.project.clone();
                menu_chip(
                    "schedule-project",
                    format!("Projet : {}", project_name.unwrap_or_else(|| "à choisir".into())),
                )
                .dropdown_menu(move |mut menu, _, _| {
                    for (id, name) in &projects {
                        let (e, id) = (e.clone(), id.clone());
                        let checked = current.as_deref() == Some(id.as_str());
                        menu =
                            menu.item(PopupMenuItem::new(name.clone()).checked(checked).on_click(move |_, _, cx| {
                                e.update(cx, |this, cx| {
                                    if let Some(form) = this.schedules_page.form.as_mut() {
                                        form.project = Some(id.clone());
                                    }
                                    cx.notify();
                                })
                            }));
                    }
                    menu
                })
                .into_any_element()
            }))
            .child(framed({
                let e = entity.clone();
                let agent = form.agent;
                menu_chip("schedule-agent", format!("Agent : {}", agent.label()))
                    .dropdown_menu(move |mut menu, _, _| {
                        for kind in AgentKind::ALL {
                            let e = e.clone();
                            menu = menu.item(PopupMenuItem::new(kind.label()).checked(agent == kind).on_click(
                                move |_, _, cx| {
                                    e.update(cx, |this, cx| {
                                        if let Some(form) = this.schedules_page.form.as_mut() {
                                            form.agent = kind;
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
            .child(
                chip("schedule-view", if form.chat { "En chat" } else { "Dans un terminal" }, false)
                    .on_click(update(|f| f.chat = !f.chat)),
            )
            .when(form.agent.is_claude(), |d| {
                d.child(framed({
                    let e = entity.clone();
                    menu_chip("schedule-mode", mode_label(&mode).to_string())
                        .dropdown_menu(move |mut menu, _, _| {
                            for (value, label, _) in PERMISSION_MODES {
                                // Nobody's there to see what an agent allowed everything does.
                                if value == "bypassPermissions" {
                                    continue;
                                }
                                let e = e.clone();
                                menu = menu.item(PopupMenuItem::new(label).checked(mode == value).on_click(
                                    move |_, _, cx| {
                                        e.update(cx, |this, cx| {
                                            if let Some(form) = this.schedules_page.form.as_mut() {
                                                form.mode = value.to_string();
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
            })
            .child(
                chip("schedule-isolated", "Dans une copie isolée du dépôt", form.isolated)
                    .on_click(update(|f| f.isolated = !f.isolated)),
            );

        let mut mode_hint = PERMISSION_MODES
            .iter()
            .find(|(v, _, _)| *v == form.mode)
            .map(|(_, _, hint)| format!("{hint}."))
            .unwrap_or_default();
        // Nobody's there when it starts: an agent that asks waits until you come.
        if form.mode == "default" {
            mode_hint.push_str(" Personne n'est là pour répondre : l'agent t'attendra à chaque action.");
        }
        if !form.agent.is_claude() {
            mode_hint = format!(
                "{} part dans son mode par défaut : s'il demande une permission, il t'attendra.",
                form.agent.label()
            );
        }
        let editing = form.id.clone();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_5()
            .rounded(px(14.))
            .border_1()
            .border_color(theme::line_strong())
            .bg(theme::surface())
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(if editing.is_some() {
                "Modifier la tâche"
            } else {
                "Nouvelle tâche"
            }))
            .child(field(
                "Nom",
                boxed(Input::new(&form.name).appearance(false).text_size(px(13.5)).into_any_element())
                    .into_any_element(),
            ))
            .child(field(
                "Ce que l'agent doit faire",
                boxed(Textarea::new(&form.prompt).appearance(false).text_size(px(13.5)).into_any_element())
                    .into_any_element(),
            ))
            .child(field("Quand", days.into_any_element()))
            .child(field(
                "Comment",
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(how)
                    .child(div().text_size(px(12.)).text_color(theme::faint()).child(mode_hint))
                    .into_any_element(),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .when_some(editing, |d, id| {
                        d.child(button("schedule-form-delete", "Supprimer", ButtonTone::Danger).h(px(30.)).on_click(
                            cx.listener(move |this, _, window, cx| this.delete_schedule(id.clone(), window, cx)),
                        ))
                    })
                    .when_some(form.error.clone(), |d, error| {
                        d.child(div().text_size(px(12.5)).text_color(theme::danger_text()).child(error))
                    })
                    .child(div().flex_1())
                    .child(
                        button("schedule-cancel", "Annuler", ButtonTone::Secondary)
                            .h(px(30.))
                            .on_click(cx.listener(|this, _, _, cx| this.close_form(cx))),
                    )
                    .child(
                        button("schedule-save", "Enregistrer", ButtonTone::Primary)
                            .h(px(30.))
                            .on_click(cx.listener(|this, _, _, cx| this.save_form(cx))),
                    ),
            )
            .into_any_element()
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}
