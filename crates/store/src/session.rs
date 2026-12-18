//! Keeps the open tabs and terminals across restarts (`session.json`): each terminal's folder and
//! screen, each chat's conversation, and the Claude sessions to resume.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

use crate::layout::LayoutNode;
use crate::paths;

/// Which coding agent a chat runs. Claude speaks its own stream-json; the others speak the Agent
/// Client Protocol (ACP). Saved with each chat; an unknown name reads as Claude.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    #[default]
    Claude,
    Gemini,
    Codex,
}

impl AgentKind {
    pub const ALL: [AgentKind; 3] = [Self::Claude, Self::Gemini, Self::Codex];

    /// Its name in the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Gemini => "Gemini",
            Self::Codex => "Codex",
        }
    }

    pub fn is_claude(&self) -> bool {
        *self == Self::Claude
    }
}

impl<'de> Deserialize<'de> for AgentKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Ok(match name.as_str() {
            "gemini" => Self::Gemini,
            "codex" => Self::Codex,
            _ => Self::Claude,
        })
    }
}

/// A coding agent's session that was open in a terminal or a chat, to resume it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAgent {
    /// Claude when absent (files written before the other agents).
    #[serde(default, skip_serializing_if = "AgentKind::is_claude")]
    pub kind: AgentKind,
    /// None when Claude was open but the conversation had no message yet: it reopens fresh.
    pub session_id: Option<String>,
    /// Where Claude ran; its conversations are stored per folder.
    pub cwd: String,
    /// Launch options carried over (permission mode, model, effort).
    #[serde(default)]
    pub args: Vec<String>,
}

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
    paths::data_file("session.json", "session-native.json")
}

pub fn load() -> Option<SavedSession> {
    let text = std::fs::read_to_string(file()).ok()?;
    let mut session: SavedSession = serde_json::from_str(&text).ok()?;
    if session.version != 1 {
        return None;
    }
    for tab in session.workspace.tabs.values_mut() {
        if let Some(layout) = tab.layout.clone().sanitized() {
            tab.layout = layout;
        }
    }
    Some(session)
}

pub fn save(session: &SavedSession) {
    let result =
        serde_json::to_vec(session).map_err(anyhow::Error::from).and_then(|bytes| paths::write_atomic(&file(), &bytes));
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
