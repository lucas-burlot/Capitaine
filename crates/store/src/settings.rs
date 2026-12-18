//! How new agents open, and the chat's starting options. Remembered across launches
//! (`settings.json`).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSettings {
    /// Where `Nouvel agent` opens Claude: false for a terminal (the default), true for a chat.
    #[serde(default)]
    pub chat: bool,
    /// The agent new agents start with: the last one picked.
    #[serde(default)]
    pub agent: crate::session::AgentKind,
    /// Model for new chats; None: Claude's own default.
    #[serde(default)]
    pub model: Option<String>,
    /// Mode for new chats: the last one picked, except "Tout autoriser", which is never carried over.
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
}

pub const PERMISSION_MODES: [(&str, &str, &str); 5] = [
    ("default", "Demander", "Claude demande avant de modifier un fichier ou de lancer une commande"),
    (
        "acceptEdits",
        "Accepter les modifs",
        "Les modifications de fichiers passent sans demander ; les commandes demandent encore",
    ),
    ("auto", "Auto", "Claude approuve lui-même les actions courantes et ne demande que pour le reste"),
    ("plan", "Plan", "Claude explore et propose un plan, sans rien modifier"),
    ("bypassPermissions", "Tout autoriser", "Aucune confirmation : à réserver aux environnements jetables"),
];

pub fn mode_label(mode: &str) -> &'static str {
    PERMISSION_MODES.iter().find(|(v, _, _)| *v == mode).map(|(_, l, _)| *l).unwrap_or("Demander")
}

fn file() -> std::path::PathBuf {
    crate::paths::data_file("settings.json", "settings-native.json")
}

impl AgentSettings {
    pub fn load() -> Self {
        let mut settings: Self =
            std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if settings.permission_mode.as_deref() == Some("bypassPermissions") {
            settings.permission_mode = None;
        }
        settings
    }

    pub fn save(&self) {
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let _ = crate::paths::write_atomic(&file(), &bytes);
        }
    }

    pub fn update(f: impl FnOnce(&mut Self)) {
        let mut settings = Self::load();
        f(&mut settings);
        // "Tout autoriser" applies to the chat it was confirmed in, never to the agents that come next.
        if settings.permission_mode.as_deref() == Some("bypassPermissions") {
            settings.permission_mode = Self::load().permission_mode;
        }
        settings.save();
    }
}
