//! App-wide actions and their shortcuts. On Windows and Linux, Ctrl + letter stays with the shell
//! (Ctrl-C, Ctrl-R…), hence the Ctrl-Shift shortcuts there.

/// The editor's own action, bound here with the others.
pub use gpui_kit::component::input::GoToDefinition;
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
        TogglePreview,
        NextProblem,
        Copy,
        Paste,
        CheckForUpdates,
        OpenReleases,
        OpenSettings,
        OpenPalette,
        GoHome,
        OpenReview,
        Quit
    ]
);

/// The app's menus: in the menu bar on macOS, behind the title bar's ⋯ button elsewhere.
pub fn menus() -> Vec<gpui_kit::Menu> {
    use gpui_kit::{Menu, MenuItem};
    let mut menus = Vec::new();
    if cfg!(target_os = "macos") {
        menus.push(Menu::new("Capitaine").items([
            MenuItem::action("Paramètres…", OpenSettings),
            MenuItem::action("Rechercher les mises à jour…", CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action("Quitter Capitaine", Quit),
        ]));
    }
    menus.push(Menu::new("Fichier").items([
        MenuItem::action("Ajouter un projet…", AddProject),
        MenuItem::action("Rechercher un fichier…", FindFile),
        MenuItem::action("Rechercher partout…", OpenPalette),
        MenuItem::separator(),
        MenuItem::action("Nouvel onglet", NewTerminal),
        MenuItem::action("Nouvel agent Claude", NewAgent),
        MenuItem::action("Fermer le terminal", ClosePane),
        MenuItem::separator(),
        MenuItem::action("Diviser à droite", SplitRight),
        MenuItem::action("Diviser en bas", SplitDown),
    ]));
    menus.push(Menu::new("Terminal").items([
        MenuItem::action("Onglet suivant", NextTab),
        MenuItem::action("Onglet précédent", PrevTab),
        MenuItem::separator(),
        MenuItem::action("Panneau suivant", NextPane),
        MenuItem::action("Panneau précédent", PrevPane),
        MenuItem::separator(),
        MenuItem::action("Basculer Chat ↔ Terminal", ToggleAgentView),
    ]));
    let mut view = vec![
        MenuItem::action("Accueil", GoHome),
        MenuItem::action("Revue Git", OpenReview),
        MenuItem::separator(),
        MenuItem::action("Barre latérale", ToggleSidebar),
        MenuItem::action("Panneau de droite", ToggleRightPanel),
    ];
    // On macOS, Paramètres… is in the Capitaine menu.
    if !cfg!(target_os = "macos") {
        view.extend([MenuItem::separator(), MenuItem::action("Paramètres…", OpenSettings)]);
    }
    menus.push(Menu::new("Affichage").items(view));
    menus.push(Menu::new("Aide").items([
        MenuItem::action("Rechercher les mises à jour…", CheckForUpdates),
        MenuItem::action("Toutes les versions (GitHub)", OpenReleases),
    ]));
    menus
}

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
            KeyBinding::new("cmd-k", OpenPalette, None),
            KeyBinding::new("cmd-shift-h", GoHome, None),
            KeyBinding::new("cmd-shift-g", OpenReview, None),
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-shift-v", TogglePreview, Some("FileEditor")),
            KeyBinding::new("f12", GoToDefinition, Some("FileEditor")),
            KeyBinding::new("f8", NextProblem, Some("FileEditor")),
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
            // Ctrl+K stays the shell's in a terminal; Ctrl+Shift+K opens the search everywhere.
            KeyBinding::new("ctrl-k", OpenPalette, Some("Workspace && !Terminal")),
            KeyBinding::new("ctrl-shift-k", OpenPalette, None),
            KeyBinding::new("ctrl-shift-h", GoHome, None),
            KeyBinding::new("ctrl-shift-g", OpenReview, None),
            KeyBinding::new("ctrl-,", OpenSettings, None),
            KeyBinding::new("ctrl-shift-v", TogglePreview, Some("FileEditor")),
            KeyBinding::new("f12", GoToDefinition, Some("FileEditor")),
            KeyBinding::new("f8", NextProblem, Some("FileEditor")),
            KeyBinding::new("ctrl-shift-c", Copy, Some("Terminal")),
            KeyBinding::new("ctrl-shift-v", Paste, Some("Terminal")),
            KeyBinding::new("ctrl-q", Quit, None),
        ]
    };
    cx.bind_keys(bindings);
}
