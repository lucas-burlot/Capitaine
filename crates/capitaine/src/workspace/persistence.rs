//! The session kept across launches: restoring it, and saving it (debounced, periodic, on quit).

use super::*;

/// Each pane's screen (scrollback), shell pid and the Claude it relaunched, by pane id: what a
/// save reads from the panes before the slow part (folders, agents) runs in the background.
pub(super) type Screens = HashMap<String, (String, Option<u32>, Option<SavedAgent>)>;

impl Workspace {
    pub(super) fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut saved) = session::load() else { return };
        // Only the Claude sessions that can still be resumed come back.
        for terminal in saved.terminals.values_mut() {
            terminal.agent = terminal.agent.as_ref().and_then(claude_sessions::resumable);
        }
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
                        self.add_editor_tab(
                            &tab.project_id,
                            Some(tab_id.clone()),
                            std::path::PathBuf::from(path),
                            window,
                            cx,
                        );
                    }
                    continue;
                }
                if tab.kind != "terminal" {
                    continue;
                }
                let mut layout = tab.layout.clone();
                // Only panes that belong to this tab.
                for id in tab.layout.pane_ids() {
                    let ok =
                        ws.terminals.get(&id).is_some_and(|t| t.tab_id == tab_id && t.project_id == tab.project_id);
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
                let active_pane =
                    if ids.contains(&tab.active_pane_id) { tab.active_pane_id.clone() } else { ids[0].clone() };
                self.tabs.insert(
                    tab_id.clone(),
                    Tab {
                        id: tab_id.clone(),
                        project_id: tab.project_id.clone(),
                        layout,
                        active_pane,
                        custom_title: tab.custom_title.clone(),
                        diff: None,
                        editor: None,
                    },
                );
                self.tab_order.entry(tab.project_id.clone()).or_default().push(tab_id.clone());
            }
            let active =
                ws.active_tab_by_project.get(&project_id).cloned().flatten().filter(|t| self.tabs.contains_key(t));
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

    pub(super) fn schedule_save(&mut self, cx: &mut Context<Self>) {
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
    pub(super) fn capture(&mut self, cx: &mut Context<Self>) -> (SavedWorkspace, Screens) {
        let mut ws = SavedWorkspace {
            terminal_order: self.pane_order.clone(),
            // Diff tabs point at changes that may be gone next time; they aren't kept.
            tab_order: self
                .tab_order
                .iter()
                .map(|(p, ids)| {
                    (
                        p.clone(),
                        ids.iter().filter(|id| self.tabs.get(*id).is_some_and(|t| t.diff.is_none())).cloned().collect(),
                    )
                })
                .collect(),
            active_tab_by_project: self
                .active_tab
                .iter()
                .map(|(p, t)| (p.clone(), t.clone().filter(|id| self.tabs.get(id).is_some_and(|t| t.diff.is_none()))))
                .collect(),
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

    pub(super) fn cwds(&self, cx: &App) -> HashMap<String, Option<String>> {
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

    pub(super) fn finish_session(
        ws: SavedWorkspace,
        screens: Screens,
        cwds: HashMap<String, Option<String>>,
    ) -> SavedSession {
        let shells: HashMap<String, u32> =
            screens.iter().filter_map(|(id, (_, pid, _))| pid.map(|p| (id.clone(), p))).collect();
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
    pub(super) fn save_ui(&self) {
        let (sidebar_open, sidebar_width, right_open, right_width) =
            (self.sidebar_open, f32::from(self.sidebar_width), self.right_open, f32::from(self.right_width));
        let right_view = match self.right_view {
            RightView::Git => "git",
            RightView::Plan => "plan",
            RightView::Files => "files",
        };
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

    pub(super) fn save_now(&mut self, cx: &mut Context<Self>) {
        self.save_ui();
        let (ws, screens) = self.capture(cx);
        let cwds = self.cwds(cx);
        cx.background_executor()
            .spawn(async move {
                session::save(&Self::finish_session(ws, screens, cwds));
            })
            .detach();
    }

    pub(super) fn save_sync(&mut self, cx: &mut Context<Self>) {
        self.save_ui();
        let (ws, screens) = self.capture(cx);
        let cwds = self.cwds(cx);
        session::save(&Self::finish_session(ws, screens, cwds));
    }
}
