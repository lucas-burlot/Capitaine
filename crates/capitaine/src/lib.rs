//! Capitaine, the app: the window and what lives across it: the workspace (projects, tabs, splits, panels), its actions
//! and menus, the session and layout kept between launches, notifications and updates.

pub mod actions;
pub mod notifications;
pub mod updater;
pub mod workspace;
pub mod worktrees;

use gpui_kit::App;

/// Everything the app sets up before opening its window.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    ui::languages::register();
    actions::bind(cx);
    chat::init(cx);
    terminal::init(cx);
    cx.on_action(|_: &actions::Quit, cx| cx.quit());
    cx.on_action(|_: &actions::OpenReleases, cx| cx.open_url(updater::RELEASES_PAGE));
    cx.set_menus(actions::menus());
}
