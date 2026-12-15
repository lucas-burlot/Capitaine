//! Editor and diff tabs: opening files (at a line), following renames, inserting paths.

use super::*;

impl Workspace {
    /// The editor in the active tab, if it is one.
    pub fn active_editor(&self) -> Option<Entity<EditorView>> {
        self.current_tab().and_then(|t| t.editor.clone())
    }

    /// Opens a diff tab, or brings the one showing the same change forward (reloaded).
    pub(super) fn open_diff(
        &mut self,
        project_id: &str,
        request: &DiffRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self
            .tab_order
            .get(project_id)
            .into_iter()
            .flatten()
            .find(|id| self.tabs.get(*id).and_then(|t| t.diff.as_ref()).is_some_and(|d| d.read(cx).key == request.key))
            .cloned();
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
                // Comments are written in the review only.
                DiffViewEvent::CommentsChanged => return,
            }
            this.close_tab(&tab, window, cx);
        });
        self.diff_subscriptions.insert(tab_id.clone(), subscription);
        self.tabs.insert(
            tab_id.clone(),
            Tab {
                id: tab_id.clone(),
                project_id: project_id.to_string(),
                layout: layout::pane(&tab_id),
                active_pane: tab_id.clone(),
                custom_title: None,
                diff: Some(view),
                editor: None,
            },
        );
        self.tab_order.entry(project_id.to_string()).or_default().push(tab_id.clone());
        self.select_tab(&tab_id, window, cx);
    }

    /// Opens a file in an editor tab, or brings its tab forward.
    pub fn open_file(
        &mut self,
        project_id: &str,
        path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self
            .tab_order
            .get(project_id)
            .into_iter()
            .flatten()
            .find(|id| self.tabs.get(*id).and_then(|t| t.editor.as_ref()).is_some_and(|e| e.read(cx).path == path))
            .cloned();
        let tab_id = match existing {
            Some(id) => id,
            None => self.add_editor_tab(project_id, None, path, window, cx),
        };
        self.select_tab(&tab_id, window, cx);
    }

    /// Opens a file in an editor tab, the cursor on a 1-based line when given.
    pub(super) fn open_file_at(
        &mut self,
        project_id: &str,
        path: std::path::PathBuf,
        line: Option<u32>,
        column: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file(project_id, path, window, cx);
        if let Some(line) = line
            && let Some(editor) = self.active_editor()
        {
            editor.update(cx, |e, cx| e.go_to(line, column, window, cx));
        }
    }

    pub(super) fn add_editor_tab(
        &mut self,
        project_id: &str,
        tab_id: Option<String>,
        path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let tab_id = tab_id.unwrap_or_else(new_id);
        let editor = cx.new(|cx| EditorView::new(path, window, cx));
        let project = project_id.to_string();
        let subscription =
            cx.subscribe_in(&editor, window, move |this, _, event: &EditorEvent, window, cx| match event {
                EditorEvent::DirtyChanged => cx.notify(),
                EditorEvent::Focused => {}
                // A definition in another file (F12, Ctrl+click).
                EditorEvent::OpenAt { path, line, column } => {
                    this.open_file_at(&project, path.clone(), Some(*line), Some(*column), window, cx);
                }
            });
        self.editor_subscriptions.insert(tab_id.clone(), subscription);
        self.tabs.insert(
            tab_id.clone(),
            Tab {
                id: tab_id.clone(),
                project_id: project_id.to_string(),
                layout: layout::pane(&tab_id),
                active_pane: tab_id.clone(),
                custom_title: None,
                diff: None,
                editor: Some(editor),
            },
        );
        let order = self.tab_order.entry(project_id.to_string()).or_default();
        if !order.contains(&tab_id) {
            order.push(tab_id.clone());
        }
        self.schedule_save(cx);
        tab_id
    }

    /// Types a path into the active pane: quoted in a terminal, as an `@` mention in a chat.
    pub(super) fn insert_path(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self
            .current_tab()
            .filter(|t| t.editor.is_none() && t.diff.is_none())
            .and_then(|t| self.panes.get(&t.active_pane))
            .map(|p| p.view.clone());
        match pane {
            Some(PaneView::Terminal(view)) => {
                let text = terminal::shell::quote_paths(&[path.to_string_lossy().into_owned()]);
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
    pub(super) fn files_moved(
        &mut self,
        from: &std::path::Path,
        to: Option<&std::path::Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
}
