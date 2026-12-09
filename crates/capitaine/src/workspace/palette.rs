//! The search over everything (Ctrl K): actions, agents, projects and the project's files.

use super::*;

impl Workspace {
    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_find_file(&FindFile, window, cx);
    }

    #[cfg(feature = "headless")]
    pub(super) fn set_palette_query(&mut self, _query: &str, _window: &mut Window, _cx: &mut Context<Self>) {}
}
