//! The project list in the sidebar: adding, removing, selecting and reordering projects.

use super::*;

impl Workspace {
    pub(super) fn active_project(&self) -> Option<&Project> {
        self.active_project.as_deref().and_then(|id| self.projects.get(id))
    }

    pub(super) fn select_project(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.active_project = Some(id.to_string());
        // Off the home screen, onto the project's tabs; the review follows the project.
        if self.page == Some(Page::Home) {
            self.page = None;
        }
        self.focus_active_pane(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    pub(super) fn add_project(&mut self, _: &AddProject, _window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Ajouter".into()),
        });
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

    pub(super) fn remove_project(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn move_project(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(index) = self.projects.list().iter().position(|p| p.id == id) else { return };
        let target = (index as isize + delta).clamp(0, self.projects.list().len() as isize - 1) as usize;
        let _ = self.projects.move_to(id, target);
        cx.notify();
    }

    /// A project dropped on another one takes its place in the list.
    pub(super) fn drop_project(&mut self, dragged: &str, onto: &str, cx: &mut Context<Self>) {
        if dragged == onto {
            return;
        }
        let Some(target) = self.projects.list().iter().position(|p| p.id == onto) else { return };
        if let Err(error) = self.projects.move_to(dragged, target) {
            log::error!("ordre des projets : {error:#}");
        }
        cx.notify();
    }
}
