//! What terminals and chats report: titles, output, agent status, exits, files to open.

use super::*;

impl Workspace {
    pub(super) fn on_chat_event(
        &mut self,
        pane_id: &str,
        event: &ChatViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                window.defer(cx, move |window, cx| {
                    this.update(cx, |this, cx| {
                        this.open_file_at(&project, target.path, target.line, target.column, window, cx)
                    })
                });
            }
        }
        cx.notify();
    }

    pub(super) fn on_terminal_event(
        &mut self,
        pane_id: &str,
        event: &TerminalViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
}
