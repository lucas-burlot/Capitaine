//! Capitaine: projects, terminals and Claude Code agents, drawn with GPUI.
//!
//! - `app`: the window (workspace, actions and menus, session, layout, notifications, updates)
//! - `chat`: Claude as a chat (`claude -p` in stream-json)
//! - `terminal`: shells in a pty, emulated by alacritty
//! - `agents`: agent status (OSC 7501), Claude sessions, configuration and quota
//! - `git`: the Git panel, diffs and blame
//! - `files`: the explorer, file search and the editor
//! - `pages`: the Skills et agents and Docker pages
//! - `ui`: palette and icons

pub mod agents;
pub mod app;
pub mod chat;
pub mod files;
pub mod git;
pub mod git_ui;
pub mod pages;
pub mod store;
pub mod terminal;
pub mod ui;

use gpui_kit::App;

/// Everything the app sets up before opening its window.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    app::actions::bind(cx);
    chat::init(cx);
    cx.on_action(|_: &app::actions::Quit, cx| cx.quit());
    cx.on_action(|_: &app::actions::OpenReleases, cx| cx.open_url(app::updater::RELEASES_PAGE));
    cx.set_menus(app::actions::menus());
}
