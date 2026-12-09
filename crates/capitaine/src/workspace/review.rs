//! The Git review, full screen: the project's Git panel on the left, the diff of the file picked on
//! the right, with comments on its lines sent to Claude.

use super::*;

impl Workspace {
    pub(super) fn open_review(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.page = Some(Page::Review);
        cx.notify();
    }

    pub(super) fn render_review(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
}
