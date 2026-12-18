//! The window's actions (shortcuts and menus): new tab or agent, close, split, cycle, panels.

use super::*;

impl Workspace {
    pub(super) fn on_new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.active_project.clone() {
            self.new_tab(&project, PaneStart::Shell(None), window, cx);
        }
    }

    pub(super) fn on_new_agent(&mut self, _: &NewAgent, window: &mut Window, cx: &mut Context<Self>) {
        let chat = AgentSettings::load().chat;
        self.new_agent(chat, window, cx);
    }

    pub(super) fn on_toggle_agent_view(&mut self, _: &ToggleAgentView, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.current_tab().map(|t| t.active_pane.clone()) {
            self.toggle_view(&pane, window, cx);
        }
    }

    pub(super) fn toast(&mut self, message: &str, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::WindowExt as _;
        window.push_notification(SharedString::from(message.to_string()), cx);
    }

    pub(super) fn on_close(&mut self, _: &ClosePane, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.current_tab().filter(|t| t.editor.is_some() || t.diff.is_some()).map(|t| t.id.clone()) {
            return self.request_close_tab(&tab, window, cx);
        }
        if let Some(pane) = self.current_tab().map(|t| t.active_pane.clone()) {
            self.close_pane(&pane, window, cx);
        }
    }

    pub(super) fn on_split_right(&mut self, _: &SplitRight, window: &mut Window, cx: &mut Context<Self>) {
        self.split(SplitDirection::Row, window, cx);
    }

    pub(super) fn on_split_down(&mut self, _: &SplitDown, window: &mut Window, cx: &mut Context<Self>) {
        self.split(SplitDirection::Column, window, cx);
    }

    pub(super) fn on_next_pane(&mut self, _: &NextPane, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_pane(1, window, cx);
    }

    pub(super) fn on_prev_pane(&mut self, _: &PrevPane, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_pane(-1, window, cx);
    }

    pub(super) fn on_next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(1, window, cx);
    }

    pub(super) fn on_prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(-1, window, cx);
    }

    pub(super) fn on_toggle_right_panel(&mut self, _: &ToggleRightPanel, _: &mut Window, cx: &mut Context<Self>) {
        self.right_open = !self.right_open;
        self.schedule_save(cx);
        cx.notify();
    }

    pub(super) fn on_find_file(&mut self, _: &FindFile, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn on_toggle_preview(&mut self, _: &TogglePreview, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.current_tab().and_then(|t| t.editor.clone()) {
            editor.update(cx, |e, cx| e.toggle_preview(cx));
        }
    }

    pub(super) fn on_next_problem(&mut self, _: &NextProblem, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.current_tab().and_then(|t| t.editor.clone()) {
            editor.update(cx, |e, cx| e.next_problem(window, cx));
        }
    }

    pub(super) fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        self.schedule_save(cx);
        cx.notify();
    }

    pub(super) fn on_copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(PaneView::Terminal(view)) =
            self.current_tab().and_then(|t| self.panes.get(&t.active_pane)).map(|p| p.view.clone())
        {
            view.update(cx, |view, cx| view.copy(cx));
        }
    }

    pub(super) fn on_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        match self.current_tab().and_then(|t| self.panes.get(&t.active_pane)).map(|p| p.view.clone()) {
            Some(PaneView::Terminal(view)) => view.update(cx, |view, _| view.paste(&text)),
            Some(PaneView::Chat(view)) => view.update(cx, |view, cx| view.insert(&text, window, cx)),
            None => {}
        }
    }
}
