//! What the end-to-end test (tests/e2e.rs) and the screenshots tool (src/bin/screenshots.rs) drive
//! the window with and read from it. Built with the `headless` feature only.

use super::*;

impl Workspace {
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

    /// Selects the project named `name` (the README's demo).
    pub fn select_project_named(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.projects.list().iter().find(|p| p.name == name).map(|p| p.id.clone()) {
            self.page = None;
            self.select_project(&id, window, cx);
        }
    }

    /// Shows the Skills et agents page (`true`) or the Docker page (the screenshot tool).
    pub fn show_page(&mut self, claude: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_page(if claude { Page::ClaudeConfig } else { Page::Docker }, window, cx);
    }

    /// Shows the home screen (the screenshot tool).
    pub fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_home(window, cx);
    }

    /// Shows the full-screen Git review of the active project (the screenshot tool).
    pub fn show_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_review(window, cx);
    }

    /// Agents the home screen lists as waiting, to review and at work.
    pub fn home_agent_counts(&mut self, cx: &mut Context<Self>) -> (usize, usize, usize) {
        self.home_counts(cx)
    }

    /// Answers the first waiting chat from the home screen.
    pub fn answer_waiting_from_home(&mut self, allow: bool, cx: &mut Context<Self>) -> bool {
        self.answer_from_home(allow, cx)
    }

    /// Starts a chat from the home screen's box.
    pub fn start_from_home(&mut self, text: &str, isolated: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.launch_from_home(text, isolated, window, cx);
    }

    /// Closes the pane in front, as Ctrl+Shift+W.
    pub fn close_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_close(&ClosePane, window, cx);
    }

    /// The folder the chat in front works in.
    pub fn active_chat_cwd(&self, cx: &App) -> Option<String> {
        self.active_chat().map(|c| c.read(cx).cwd.clone())
    }

    /// What the search over everything lists for its query, by label.
    pub fn palette_labels(&self, cx: &App) -> Vec<String> {
        self.palette_item_labels(cx)
    }

    /// The diff the review shows (the screenshot tool).
    pub fn review_diff(&self) -> Option<Entity<DiffView>> {
        let key = self.review.panel_key.clone()?;
        self.review.current_view(&key)
    }

    /// The review's "Envoyer les commentaires à Claude".
    pub fn send_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.review.panel_key.clone() else { return };
        let Some(project) = self.active_project.clone() else { return };
        self.send_review_comments(&key, &project, window, cx);
    }

    /// Opens the search over everything, with `query` typed (the screenshot tool).
    /// An empty query closes it when it's open, as Ctrl K pressed again.
    pub fn show_palette(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.palette_open || query.is_empty() {
            self.open_palette(window, cx);
        }
        self.set_palette_query(query, window, cx);
    }

    /// Shows or hides the Paramètres page (the screenshot tool).
    pub fn show_settings(&mut self, open: bool, cx: &mut Context<Self>) {
        self.page = open.then_some(Page::Settings);
        self.settings_tab = settings::SettingsTab::General;
        cx.notify();
    }

    /// Paramètres, on its Comptes tab.
    pub fn show_accounts(&mut self, cx: &mut Context<Self>) {
        self.page = Some(Page::Settings);
        self.show_settings_tab(settings::SettingsTab::Accounts, cx);
    }

    /// The accounts the Comptes tab lists: (agent, installed), once read.
    pub fn account_rows(&self) -> Option<Vec<(String, bool)>> {
        Some(self.accounts.as_ref()?.iter().map(|a| (a.kind.label().to_string(), a.program.is_some())).collect())
    }

    /// The active project's agents as the sidebar lists them: (pane id, app, reports its state).
    pub fn agent_apps(&self) -> Vec<(String, String, bool)> {
        let Some(project) = &self.active_project else { return Vec::new() };
        self.pane_order
            .get(project)
            .into_iter()
            .flatten()
            .filter_map(|id| self.panes.get(id)?.agent.as_ref().map(|a| (id.clone(), a.app.clone(), a.tracked)))
            .collect()
    }

    /// Closes a pane, as its close button does.
    pub fn close_pane_for_test(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_pane(pane_id, window, cx);
    }

    /// Opens the quota's detail at the bottom of the sidebar (the screenshot tool).
    pub fn show_usage(&mut self, cx: &mut Context<Self>) {
        self.usage.update(cx, |usage, cx| usage.open_detail(cx));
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

    /// Shows or hides the right panel, on its Git view.
    pub fn set_right_panel(&mut self, open: bool, cx: &mut Context<Self>) {
        self.right_open = open;
        self.right_view = RightView::Git;
        self.schedule_save(cx);
        cx.notify();
    }

    /// The active project's file explorer, if it was shown.
    pub fn active_explorer(&self) -> Option<Entity<FileExplorer>> {
        self.explorers.get(self.active_project.as_ref()?).map(|(e, _)| e.clone())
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
    pub fn split_active(
        &mut self,
        direction: SplitDirection,
        startup: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.split_with(direction, startup, window, cx);
    }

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
        self.pane_order
            .get(project)
            .into_iter()
            .flatten()
            .filter_map(|id| self.panes.get(id)?.agent.as_ref().map(|a| a.state))
            .collect()
    }

    /// Renames as the field does once Enter is pressed: the agent of `pane_id` in the sidebar, or
    /// (`tab`) the tab holding it.
    pub fn rename_for_test(
        &mut self,
        pane_id: &str,
        tab: bool,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    /// The number on the Git tab: files changed in the active project.
    pub fn git_change_count(&self) -> u32 {
        self.active_project.as_ref().and_then(|p| self.branches.get(p)).map(|b| b.changes).unwrap_or(0)
    }

    /// As if the agent of `pane_id` had been clicked in the sidebar.
    pub fn click_agent(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_pane(pane_id, window, cx);
    }

    /// A page (Paramètres, Skills et agents, Docker) covers the tabs.
    pub fn page_open(&self) -> bool {
        self.page.is_some()
    }

    /// As if the notification about `pane_id` had been clicked.
    pub fn notification_clicked(&self, pane_id: &str) {
        let _ = self.notification_clicks.try_send(pane_id.to_string());
    }

    pub fn right_panel(&self) -> (bool, bool) {
        (self.right_open, self.right_view == RightView::Git)
    }

    /// Opens a file at a 1-based line, as a file link of the chat does.
    pub fn open_file_at_line(
        &mut self,
        project_id: &str,
        path: std::path::PathBuf,
        line: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file_at(project_id, path, Some(line), None, window, cx);
    }

    /// Opens a file of a project in an editor tab, as the explorer does.
    pub fn open_path(
        &mut self,
        project_id: &str,
        path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file(project_id, path, window, cx);
    }

    /// Saves the session and the layout now, as quitting does.
    pub fn save_session(&mut self, cx: &mut Context<Self>) {
        self.save_sync(cx);
    }

    /// Adds a scheduled task in the active project, in a chat, every day at `time` (`08:30`), as
    /// if saved at `saved_at`.
    pub fn add_schedule(&mut self, name: &str, prompt: &str, time: &str, saved_at: jiff::civil::DateTime) {
        let task = store::schedules::ScheduledTask {
            agent: Default::default(),
            id: new_id(),
            name: name.into(),
            project_id: self.active_project.clone().unwrap_or_default(),
            prompt: prompt.into(),
            time: store::schedules::parse_time(time).expect("heure"),
            days: store::schedules::EVERY_DAY,
            chat: true,
            isolated: false,
            mode: "default".into(),
            enabled: true,
            settled_until: None,
            last_run: None,
        };
        self.schedules.put(task, saved_at);
    }

    /// What the timer does at `now`: starts the scheduled tasks that are due.
    pub fn run_schedules_at(&mut self, now: jiff::civil::DateTime, window: &mut Window, cx: &mut Context<Self>) {
        self.run_due_schedules(now, window, cx);
    }

    /// The chats whose pane is named `name`.
    pub fn chats_named(&self, name: &str) -> Vec<Entity<ChatView>> {
        self.panes
            .values()
            .filter(|p| p.label() == name)
            .filter_map(|p| match &p.view {
                PaneView::Chat(chat) => Some(chat.clone()),
                PaneView::Terminal(_) => None,
            })
            .collect()
    }

    /// Asks to delete the first scheduled task, as its trash button does (the screenshot tool).
    pub fn ask_delete_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.schedules.list().first().map(|t| t.id.clone()) {
            self.delete_schedule(id, window, cx);
        }
    }

    /// The deletion dialog's Annuler.
    pub fn cancel_delete_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_delete(false, window, cx);
    }

    /// Closes the panes named `name`.
    pub fn close_panes_named(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.panes.values().filter(|p| p.label() == name).map(|p| p.id.clone()).collect();
        for id in ids {
            self.close_pane(&id, window, cx);
        }
    }

    /// Shows the Tâches planifiées page (the screenshot tool), with the form of the example
    /// open when asked.
    pub fn show_schedules(&mut self, form: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Some(Page::Schedules);
        if form {
            self.schedules_page_form_example(window, cx);
        } else {
            self.close_form(cx);
        }
        cx.notify();
    }
}
