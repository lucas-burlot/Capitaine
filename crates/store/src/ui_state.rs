//! The window's layout and the view toggles, remembered across launches (`ui.json`): the
//! sidebar and right panel (open, width, Fichiers or Git), the window's size, the editor's blame,
//! how the Git panel lists changes, the theme, and whether the editor installs language servers.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiState {
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub right_open: bool,
    pub right_width: f32,
    /// `files` or `git`.
    pub right_view: String,
    /// Window size and position, in logical pixels; None: centered at the default size.
    pub window: Option<WindowPlace>,
    /// Who last changed the cursor's line, in the editor's header.
    pub blame: bool,
    /// The Git panel lists changes as a tree of folders rather than a flat list.
    pub git_tree: bool,
    /// Merges move the target forward when they can, without a merge commit.
    pub merge_fast_forward: bool,
    /// The interface's theme, by id (`ui::theme::THEMES`).
    pub theme: String,
    /// The editor installs the language server a file needs when the machine has none.
    pub lsp_auto_install: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            sidebar_width: 240.,
            right_open: true,
            right_width: 320.,
            right_view: "files".into(),
            window: None,
            blame: true,
            git_tree: true,
            merge_fast_forward: false,
            theme: "capitaine".into(),
            lsp_auto_install: true,
        }
    }
}

fn file() -> std::path::PathBuf {
    crate::paths::data_file("ui.json", "ui-native.json")
}

impl UiState {
    pub fn load() -> Self {
        std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let _ = crate::paths::write_atomic(&file(), &bytes);
        }
    }

    pub fn update(f: impl FnOnce(&mut Self)) {
        let mut state = Self::load();
        let before = state.clone();
        f(&mut state);
        if state != before {
            state.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::UiState;

    #[test]
    fn missing_fields_take_defaults() {
        let state: UiState = serde_json::from_str(r#"{"rightOpen": true}"#).unwrap();
        assert!(state.right_open);
        assert!(state.sidebar_open);
        assert_eq!(state.right_view, "files");
        assert!(state.blame);
        assert_eq!(state.theme, "capitaine");
    }
}
