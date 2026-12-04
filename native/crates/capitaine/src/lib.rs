//! Capitaine, native: projects, terminals and Claude Code agents, drawn with GPUI.

pub mod actions;
pub mod agent_status;
pub mod chat;
pub mod files;
pub mod claude_config;
pub mod claude_sessions;
pub mod docker;
pub mod editor;
pub mod git;
pub mod icons;
pub mod layout;
pub mod notifications;
pub mod osc;
pub mod pages;
pub mod paths;
pub mod projects;
pub mod session;
pub mod shell;
pub mod terminal;
pub mod theme;
pub mod ui_state;
pub mod updater;
pub mod usage;
pub mod workspace;

use gpui_kit::App;

/// Everything the app sets up before opening its window.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    actions::bind(cx);
    cx.on_action(|_: &actions::Quit, cx| cx.quit());
    cx.on_action(|_: &actions::OpenReleases, cx| cx.open_url(updater::RELEASES_PAGE));
    cx.set_menus(actions::menus());
}
