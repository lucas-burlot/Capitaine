//! Tabs and panes: creating, splitting, focusing and closing them, and switching an agent
//! between chat and terminal.

use super::*;

/// The terminals a chat's `@terminal` reads: its project's, the ones beside it first.
struct ProjectTerminals {
    workspace: WeakEntity<Workspace>,
    pane_id: String,
}

impl ProjectTerminals {
    fn terminals<'a>(&self, workspace: &'a Workspace) -> Vec<&'a Pane> {
        let Some(chat) = workspace.panes.get(&self.pane_id) else { return Vec::new() };
        let order = workspace.pane_order.get(&chat.project_id).cloned().unwrap_or_default();
        let mut terminals: Vec<&Pane> = order
            .iter()
            .filter_map(|id| workspace.panes.get(id))
            .filter(|p| matches!(p.view, PaneView::Terminal(_)))
            .collect();
        // Same tab first, then the most recent.
        terminals.reverse();
        terminals.sort_by_key(|p| p.tab_id != chat.tab_id);
        terminals
    }
}

impl chat::Terminals for ProjectTerminals {
    fn list(&self, cx: &App) -> Vec<(u32, String)> {
        let Some(workspace) = self.workspace.upgrade() else { return Vec::new() };
        self.terminals(workspace.read(cx)).iter().map(|p| (p.number, p.label())).collect()
    }

    fn read(&self, number: u32, cx: &App) -> Option<String> {
        let workspace = self.workspace.upgrade()?;
        let workspace = workspace.read(cx);
        let pane = self.terminals(workspace).into_iter().find(|p| p.number == number)?;
        let PaneView::Terminal(view) = &pane.view else { return None };
        view.read(cx).text(chat::mentions::TERMINAL_LINES)
    }
}

impl Workspace {
    pub(super) fn create_pane(
        &mut self,
        project_id: &str,
        tab_id: &str,
        pane_id: Option<String>,
        start: PaneStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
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
            (Some(meta), _) if meta.view.as_deref() == Some("chat") => {
                PaneStart::Chat { agent: restored.as_ref().and_then(|r| r.agent.clone()), not_before: None }
            }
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
                quiet_until: saved_restored.then(|| Instant::now() + RESTORED_QUIET),
                _subscription: subscription,
            },
        );
        let order = self.pane_order.entry(project_id.to_string()).or_default();
        if !order.contains(&id) {
            order.push(id.clone());
        }
        id
    }

    pub(super) fn make_view(
        &mut self,
        id: &str,
        project_path: &str,
        restored: Option<SavedTerminal>,
        start: PaneStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (PaneView, Subscription) {
        let pane_id = id.to_string();
        match start {
            PaneStart::Shell(startup) => {
                let options = StartOptions {
                    cwd: restored
                        .as_ref()
                        .and_then(|r| r.cwd.clone())
                        .filter(|d| store::paths::is_dir(d))
                        .unwrap_or(project_path.to_string()),
                    size: GridSize { cols: 100, rows: 30 },
                    restored_screen: restored.as_ref().map(|r| r.scrollback.clone()),
                    resume_agent: restored.as_ref().and_then(|r| r.agent.clone()),
                    startup_command: startup,
                };
                let view = cx.new(|cx| TerminalView::new(options, window, cx));
                let subscription = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
                    this.on_terminal_event(&pane_id, event, window, cx)
                });
                (PaneView::Terminal(view), subscription)
            }
            PaneStart::Chat { agent, not_before } => {
                let options = ChatOptions { cwd: project_path.to_string(), agent, not_before };
                let view = cx.new(|cx| ChatView::new(options, window, cx));
                let terminals = ProjectTerminals { workspace: cx.entity().downgrade(), pane_id: pane_id.clone() };
                view.update(cx, |view, _| view.set_terminals(std::rc::Rc::new(terminals)));
                let subscription = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
                    this.on_chat_event(&pane_id, event, window, cx)
                });
                (PaneView::Chat(view), subscription)
            }
        }
    }

    pub(super) fn restored_number(&self, id: &str) -> Option<u32> {
        self.restored_meta.get(id).map(|p| p.number)
    }

    /// New tab with one terminal; `startup` is typed into its shell once ready.
    pub(super) fn new_tab(&mut self, project_id: &str, start: PaneStart, window: &mut Window, cx: &mut Context<Self>) {
        self.page = None;
        let tab_id = new_id();
        let pane_id = self.create_pane(project_id, &tab_id, None, start, window, cx);
        self.tabs.insert(
            tab_id.clone(),
            Tab {
                id: tab_id.clone(),
                project_id: project_id.to_string(),
                layout: layout::pane(&pane_id),
                active_pane: pane_id,
                custom_title: None,
                diff: None,
                editor: None,
            },
        );
        self.tab_order.entry(project_id.to_string()).or_default().push(tab_id.clone());
        self.active_tab.insert(project_id.to_string(), Some(tab_id));
        self.focus_active_pane(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    pub(super) fn select_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(tab_id) else { return };
        self.page = None;
        self.active_project = Some(tab.project_id.clone());
        self.active_tab.insert(tab.project_id.clone(), Some(tab_id.to_string()));
        self.focus_active_pane(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// Closes a tab; an editor with unsaved changes asks first.
    pub(super) fn request_close_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.tabs.get(tab_id).and_then(|t| t.editor.clone());
        let Some(editor) = editor.filter(|e| e.read(cx).dirty) else { return self.close_tab(tab_id, window, cx) };
        let name = editor.read(cx).name();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Enregistrer les modifications de « {name} » ?"),
            Some("Sinon, elles seront perdues."),
            &["Enregistrer", "Ne pas enregistrer", "Annuler"],
            cx,
        );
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
    pub(super) fn tab_busy(&self, tab_id: &str) -> bool {
        self.tabs.get(tab_id).is_some_and(|t| {
            t.layout.pane_ids().iter().any(|id| {
                self.panes
                    .get(id)
                    .and_then(|p| p.agent.as_ref())
                    .is_some_and(|a| matches!(a.state, AgentState::Working | AgentState::Blocked))
            })
        })
    }

    /// The tabs a bulk close from `tab_id`'s menu would close (busy agents left out), and how many stay.
    pub(super) fn close_group(&self, tab_id: &str, group: CloseGroup) -> (Vec<String>, usize) {
        let Some(project) = self.tabs.get(tab_id).map(|t| t.project_id.clone()) else { return (Vec::new(), 0) };
        let order = self.tab_order.get(&project).cloned().unwrap_or_default();
        let index = order.iter().position(|t| t == tab_id);
        let ids: Vec<String> = match group {
            CloseGroup::Others => order.iter().filter(|t| *t != tab_id).cloned().collect(),
            CloseGroup::Right => index.map(|i| order[i + 1..].to_vec()).unwrap_or_default(),
            CloseGroup::Files => order
                .iter()
                .filter(|t| self.tabs.get(*t).is_some_and(|t| t.editor.is_some() || t.diff.is_some()))
                .cloned()
                .collect(),
            CloseGroup::All => order,
        };
        let closing: Vec<String> = ids.iter().filter(|t| !self.tab_busy(t)).cloned().collect();
        let kept = ids.len() - closing.len();
        (closing, kept)
    }

    /// Closes several tabs; files with unsaved changes are asked about together.
    pub(super) fn close_tabs(&mut self, ids: Vec<String>, keep: &str, window: &mut Window, cx: &mut Context<Self>) {
        // The tab that was right-clicked comes forward when it stays, as in a browser.
        if !ids.iter().any(|t| t == keep) {
            self.select_tab(keep, window, cx);
        }
        let dirty: Vec<Entity<EditorView>> = ids
            .iter()
            .filter_map(|t| self.tabs.get(t).and_then(|t| t.editor.clone()))
            .filter(|e| e.read(cx).dirty)
            .collect();
        if dirty.is_empty() {
            for id in ids {
                self.close_tab(&id, window, cx);
            }
            return;
        }
        let names: Vec<String> = dirty.iter().map(|e| format!("« {} »", e.read(cx).name())).collect();
        let question = if names.len() == 1 {
            format!("Enregistrer les modifications de {} ?", names[0])
        } else {
            format!("Enregistrer les modifications de {} fichiers ?", names.len())
        };
        let detail = if names.len() > 1 { names.join(", ") } else { "Sinon, elles seront perdues.".into() };
        let answer = window.prompt(
            PromptLevel::Warning,
            &question,
            Some(&detail),
            &["Tout enregistrer", "Ne pas enregistrer", "Annuler"],
            cx,
        );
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

    pub(super) fn close_tab(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn drop_pane(&mut self, pane_id: &str) {
        if let Some(pane) = self.panes.remove(pane_id)
            && let Some(order) = self.pane_order.get_mut(&pane.project_id)
        {
            order.retain(|id| id != pane_id);
        }
    }

    /// Closes one pane; the tab goes with its last pane.
    pub(super) fn close_pane(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn current_tab(&self) -> Option<&Tab> {
        let project = self.active_project.as_ref()?;
        self.tabs.get(self.active_tab.get(project)?.as_ref()?)
    }

    pub(super) fn focus_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Shows a pane and gives it the keyboard: its tab comes forward, over any page (Paramètres,
    /// Skills et agents, Docker).
    pub(super) fn focus_pane(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get(pane_id) else { return };
        self.page = None;
        let (project_id, tab_id) = (pane.project_id.clone(), pane.tab_id.clone());
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            tab.active_pane = pane_id.to_string();
        }
        self.active_project = Some(project_id.clone());
        self.active_tab.insert(project_id, Some(tab_id));
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub(super) fn is_visible(&self, pane_id: &str, window: &Window) -> bool {
        window.is_window_active() && self.current_tab().is_some_and(|t| t.layout.contains(pane_id))
    }

    pub(super) fn split(&mut self, direction: SplitDirection, window: &mut Window, cx: &mut Context<Self>) {
        self.split_with(direction, None, window, cx);
    }

    pub(super) fn split_with(
        &mut self,
        direction: SplitDirection,
        startup: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn cycle_pane(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.current_tab() else { return };
        let ids = tab.layout.pane_ids();
        let index = ids.iter().position(|id| *id == tab.active_pane).unwrap_or(0) as isize;
        let next = ids[(index + delta).rem_euclid(ids.len() as isize) as usize].clone();
        self.focus_pane(&next, window, cx);
    }

    pub(super) fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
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

    /// New tab running the agent last picked, as a chat or in a terminal.
    pub fn new_agent(&mut self, chat: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.new_agent_of(AgentSettings::load().agent, chat, window, cx);
    }

    /// New tab running `kind`, as a chat or in a terminal.
    pub fn new_agent_of(&mut self, kind: AgentKind, chat: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.active_project.clone() else { return };
        let start = match (chat, agents::acp::profile(kind)) {
            (true, _) => self.chat_start(&project, kind),
            (false, None) => PaneStart::Shell(Some("claude".into())),
            (false, Some(profile)) => PaneStart::Shell(Some(profile.terminal.into())),
        };
        self.new_tab(&project, start, window, cx);
    }

    /// Shows the pane the other way (chat ↔ terminal), carrying the Claude conversation over: one
    /// side stops, the other resumes the same session with `--resume <id>`.
    pub fn toggle_view(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get(pane_id) else { return };
        let project_path = self.projects.get(&pane.project_id).map(|p| p.path.clone()).unwrap_or_default();
        let start = match &pane.view {
            PaneView::Chat(chat) => {
                if let Some(blocker) = chat.read(cx).switch_blocker() {
                    return self.toast(&blocker, window, cx);
                }
                let agent = chat.update(cx, |chat, _| {
                    chat.stop();
                    chat.agent()
                });
                let restored =
                    SavedTerminal { cwd: Some(agent.cwd.clone()), scrollback: String::new(), agent: Some(agent) };
                self.restored.insert(pane_id.to_string(), restored);
                PaneStart::Shell(None)
            }
            PaneView::Terminal(terminal) => {
                if pane.agent.as_ref().is_some_and(|a| a.state == AgentState::Working) {
                    return self.toast(
                        "Claude travaille dans ce terminal : attends la fin de son tour avant de basculer.",
                        window,
                        cx,
                    );
                }
                let session = terminal.read(cx).session().cloned();
                let found = session.as_ref().and_then(|s| s.shell_pid).and_then(|pid| {
                    let shells = HashMap::from([(pane_id.to_string(), pid)]);
                    claude_sessions::find_agents(&shells).remove(pane_id)
                });
                let cwd = session.as_ref().and_then(|s| s.cwd()).unwrap_or(project_path.clone());
                let agent =
                    found.unwrap_or(SavedAgent { kind: Default::default(), session_id: None, cwd, args: Vec::new() });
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

    /// A new chat of `kind` in the project.
    pub(super) fn chat_start(&self, project_id: &str, kind: AgentKind) -> PaneStart {
        if kind.is_claude() {
            return PaneStart::Chat { agent: None, not_before: None };
        }
        let cwd = self.projects.get(project_id).map(|p| p.path.clone()).unwrap_or_default();
        PaneStart::Chat { agent: Some(SavedAgent { kind, session_id: None, cwd, args: Vec::new() }), not_before: None }
    }

    /// Each terminal's shell pid, for the terminals whose agent doesn't report its state.
    pub(super) fn terminal_shells(&self, cx: &App) -> HashMap<String, u32> {
        self.panes
            .values()
            .filter(|p| p.agent.as_ref().is_none_or(|a| !a.tracked))
            .filter_map(|p| match &p.view {
                PaneView::Terminal(t) => Some((p.id.clone(), t.read(cx).session()?.shell_pid?)),
                PaneView::Chat(_) => None,
            })
            .collect()
    }

    /// The agents found running in terminals (`find_programs`): listed in the sidebar with their
    /// mark, their state unknown; gone from it when they exit.
    pub(super) fn apply_programs(&mut self, found: HashMap<String, AgentKind>, cx: &mut Context<Self>) {
        let mut changed = false;
        for pane in self.panes.values_mut() {
            if !matches!(pane.view, PaneView::Terminal(_)) || pane.agent.as_ref().is_some_and(|a| a.tracked) {
                continue;
            }
            let app = found.get(&pane.id).map(|k| k.label().to_lowercase());
            let current = pane.agent.as_ref().map(|a| a.app.clone());
            if app == current {
                continue;
            }
            pane.agent = app.map(|app| AgentSession {
                app,
                state: AgentState::Idle,
                kind: None,
                msg: None,
                progress: None,
                since: Instant::now(),
                children: Vec::new(),
                tracked: false,
            });
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }
}
