//! Keeps the open tabs and terminals across restarts, in the same shape as the Electron app's
//! `session.json` but in its own file (`session-native.json`): both versions can run side by side
//! without reopening each other's Claude sessions.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

use crate::claude_sessions::SavedAgent;
use crate::layout::LayoutNode;
use crate::paths;

// A runaway scrollback (e.g. a huge `cat`) must not bloat the file read at every launch.
const MAX_SCROLLBACK_CHARS: usize = 1_000_000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedPane {
    pub id: String,
    pub project_id: String,
    pub tab_id: String,
    #[serde(default = "one")]
    pub number: u32,
    /// `shell` or `chat` (chats come with the chat stage; until then they reopen as terminals).
    #[serde(default)]
    pub view: Option<String>,
    #[serde(default)]
    pub shell_title: Option<String>,
    #[serde(default)]
    pub custom_title: Option<String>,
}

fn one() -> u32 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTab {
    pub id: String,
    pub project_id: String,
    pub kind: String,
    #[serde(default)]
    pub file_path: Option<String>,
    pub layout: LayoutNode,
    pub active_pane_id: String,
    #[serde(default)]
    pub custom_title: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWorkspace {
    #[serde(default)]
    pub terminals: HashMap<String, SavedPane>,
    #[serde(default)]
    pub terminal_order: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub tabs: HashMap<String, SavedTab>,
    #[serde(default)]
    pub tab_order: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub active_tab_by_project: HashMap<String, Option<String>>,
    #[serde(default)]
    pub next_terminal_number: HashMap<String, u32>,
    /// Native only: the project that was selected.
    #[serde(default)]
    pub active_project_id: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTerminal {
    pub cwd: Option<String>,
    #[serde(default)]
    pub scrollback: String,
    #[serde(default)]
    pub agent: Option<SavedAgent>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSession {
    pub version: u32,
    pub saved_at: u64,
    pub workspace: SavedWorkspace,
    pub terminals: HashMap<String, SavedTerminal>,
}

pub fn file() -> PathBuf {
    paths::data_dir().join("session-native.json")
}

pub fn load() -> Option<SavedSession> {
    let text = std::fs::read_to_string(file()).ok()?;
    let mut session: SavedSession = serde_json::from_str(&text).ok()?;
    if session.version != 1 {
        return None;
    }
    for terminal in session.terminals.values_mut() {
        terminal.agent = terminal.agent.as_ref().and_then(crate::claude_sessions::resumable);
    }
    for tab in session.workspace.tabs.values_mut() {
        if let Some(layout) = tab.layout.clone().sanitized() {
            tab.layout = layout;
        }
    }
    Some(session)
}

pub fn save(session: &SavedSession) {
    let result = serde_json::to_vec(session).map_err(anyhow::Error::from).and_then(|bytes| paths::write_atomic(&file(), &bytes));
    if let Err(error) = result {
        log::error!("échec de l'enregistrement de la session : {error:#}");
    }
}

/// Keeps the end of the scrollback, cut at a line start so no escape sequence is split.
pub fn trim_scrollback(scrollback: String) -> String {
    if scrollback.len() <= MAX_SCROLLBACK_CHARS {
        return scrollback;
    }
    let mut cut = scrollback.len() - MAX_SCROLLBACK_CHARS;
    while !scrollback.is_char_boundary(cut) {
        cut += 1;
    }
    let tail = &scrollback[cut..];
    match tail.find('\n') {
        Some(at) => format!("\x1b[0m{}", &tail[at + 1..]),
        None => String::new(),
    }
}
