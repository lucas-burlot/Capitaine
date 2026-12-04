//! App-wide actions and their shortcuts. On Windows and Linux, Ctrl + letter stays with the shell
//! (Ctrl-C, Ctrl-R…), hence the Ctrl-Shift shortcuts there.

use gpui_kit::{App, KeyBinding};

gpui_kit::actions!(
    capitaine,
    [
        NewAgent,
        ToggleAgentView,
        NewTerminal,
        ClosePane,
        SplitRight,
        SplitDown,
        NextPane,
        PrevPane,
        NextTab,
        PrevTab,
        AddProject,
        ToggleSidebar,
        ToggleRightPanel,
        FindFile,
        FindInChat,
        TogglePreview,
        Copy,
        Paste,
        Quit
    ]
);

pub fn bind(cx: &mut App) {
    let bindings = if cfg!(target_os = "macos") {
        vec![
            KeyBinding::new("cmd-n", NewAgent, None),
            KeyBinding::new("cmd-shift-m", ToggleAgentView, None),
            KeyBinding::new("cmd-t", NewTerminal, None),
            KeyBinding::new("cmd-w", ClosePane, None),
            KeyBinding::new("cmd-d", SplitRight, None),
            KeyBinding::new("cmd-shift-d", SplitDown, None),
            KeyBinding::new("cmd-alt-right", NextPane, None),
            KeyBinding::new("cmd-alt-left", PrevPane, None),
            KeyBinding::new("cmd-shift-]", NextTab, None),
            KeyBinding::new("cmd-shift-[", PrevTab, None),
            KeyBinding::new("cmd-o", AddProject, None),
            KeyBinding::new("cmd-shift-s", ToggleSidebar, None),
            KeyBinding::new("cmd-b", ToggleRightPanel, None),
            KeyBinding::new("cmd-p", FindFile, None),
            KeyBinding::new("cmd-f", FindInChat, Some("Chat")),
            KeyBinding::new("cmd-shift-v", TogglePreview, Some("FileEditor")),
            KeyBinding::new("cmd-c", Copy, Some("Terminal")),
            KeyBinding::new("cmd-v", Paste, Some("Terminal")),
            KeyBinding::new("cmd-q", Quit, None),
        ]
    } else {
        vec![
            KeyBinding::new("ctrl-shift-n", NewAgent, None),
            KeyBinding::new("ctrl-shift-m", ToggleAgentView, None),
            KeyBinding::new("ctrl-shift-t", NewTerminal, None),
            KeyBinding::new("ctrl-shift-w", ClosePane, None),
            KeyBinding::new("ctrl-shift-d", SplitRight, None),
            KeyBinding::new("ctrl-shift-e", SplitDown, None),
            KeyBinding::new("ctrl-alt-right", NextPane, None),
            KeyBinding::new("ctrl-alt-left", PrevPane, None),
            KeyBinding::new("ctrl-tab", NextTab, None),
            KeyBinding::new("ctrl-shift-tab", PrevTab, None),
            KeyBinding::new("ctrl-shift-o", AddProject, None),
            KeyBinding::new("ctrl-shift-s", ToggleSidebar, None),
            KeyBinding::new("ctrl-shift-b", ToggleRightPanel, None),
            KeyBinding::new("ctrl-shift-p", FindFile, None),
            KeyBinding::new("ctrl-f", FindInChat, Some("Chat")),
            KeyBinding::new("ctrl-shift-v", TogglePreview, Some("FileEditor")),
            KeyBinding::new("ctrl-shift-c", Copy, Some("Terminal")),
            KeyBinding::new("ctrl-shift-v", Paste, Some("Terminal")),
            KeyBinding::new("ctrl-q", Quit, None),
        ]
    };
    cx.bind_keys(bindings);
}
