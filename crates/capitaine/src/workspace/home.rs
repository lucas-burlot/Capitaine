//! The home screen: what each agent needs from you (waiting, to review, at work), and a box to
//! start a new one.

use super::*;

impl Workspace {
    pub(super) fn go_home(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.page = Some(Page::Home);
        cx.notify();
    }

    pub(super) fn render_home(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> AnyElement {
        div().size_full().into_any_element()
    }
}
