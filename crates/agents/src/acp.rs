//! The agents a chat drives over the Agent Client Protocol (ACP): how each one is launched, and
//! what to tell the user when it isn't installed or signed in. Claude isn't one of them: it speaks
//! its own stream-json (see `cli.rs`). Everything else about them is the protocol's, the same for all.

use std::path::PathBuf;

use store::session::AgentKind;

use crate::cli::{find_program, user_path};

/// How an ACP agent starts, and what it needs from the user.
pub struct AcpProfile {
    pub kind: AgentKind,
    /// The program speaking ACP on stdin / stdout, by the names it's installed under.
    names: &'static [&'static str],
    args: &'static [&'static str],
    env: &'static [(&'static str, &'static str)],
    /// Overrides the program (tests, or an install the PATH doesn't reach).
    bin_variable: &'static str,
    /// What to run when it's missing.
    pub install: &'static str,
    /// What to run when it isn't signed in.
    pub login: &'static str,
    /// The interactive command line, for "Dans un terminal": the program, and the option that
    /// gives it a first prompt (None: the prompt is its first argument).
    pub terminal: &'static str,
    pub terminal_prompt: Option<&'static str>,
}

const GEMINI: AcpProfile = AcpProfile {
    kind: AgentKind::Gemini,
    names: if cfg!(windows) { &["gemini.cmd", "gemini.exe"] } else { &["gemini"] },
    args: &["--acp"],
    // Signing in prints its link instead of opening a browser behind the app's back.
    env: &[("NO_BROWSER", "true")],
    bin_variable: "CAPITAINE_GEMINI_BIN",
    install: "npm install -g @google/gemini-cli",
    login: "gemini",
    terminal: "gemini",
    terminal_prompt: Some("-i"),
};

// Codex speaks ACP through the ACP project's adapter (agentclientprotocol/codex-acp), which drives
// Codex's own app server, with Codex's login; its npm package brings a matching Codex along.
const CODEX: AcpProfile = AcpProfile {
    kind: AgentKind::Codex,
    names: if cfg!(windows) { &["codex-acp.cmd", "codex-acp.exe"] } else { &["codex-acp"] },
    args: &[],
    env: &[],
    bin_variable: "CAPITAINE_CODEX_BIN",
    install: "npm install -g @agentclientprotocol/codex-acp",
    login: "codex login",
    terminal: "codex",
    terminal_prompt: None,
};

/// The ACP profile of `kind`; None for Claude.
pub fn profile(kind: AgentKind) -> Option<&'static AcpProfile> {
    match kind {
        AgentKind::Claude => None,
        AgentKind::Gemini => Some(&GEMINI),
        AgentKind::Codex => Some(&CODEX),
    }
}

/// A resolved launch: the program, its arguments and environment.
pub struct AcpCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl AcpProfile {
    /// Where the program is, and how to run it; the message to show when it isn't installed.
    pub fn resolve(&self) -> Result<AcpCommand, String> {
        let path_value = user_path();
        let program = std::env::var_os(self.bin_variable)
            .map(PathBuf::from)
            .or_else(|| find_program(self.names, path_value))
            .ok_or_else(|| {
                format!(
                    "{} est introuvable. Installe-le dans un terminal ({}) puis relance ce chat.",
                    self.kind.label(),
                    self.install
                )
            })?;
        let sep = if cfg!(windows) { ";" } else { ":" };
        let mut env: Vec<(String, String)> = std::env::vars().filter(|(k, _)| k != "PATH").collect();
        let dir = program.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        // npm installs are node scripts: their interpreter must be on PATH too.
        env.push(("PATH".into(), format!("{dir}{sep}{path_value}")));
        env.extend(self.env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        Ok(AcpCommand { program, args: self.args.iter().map(|a| a.to_string()).collect(), env })
    }
}

/// An ACP session id worth keeping: the protocol leaves its form to the agent, so only its size and
/// characters are checked (it never reaches a shell, but it is written to disk).
pub fn is_session_id(value: &str) -> bool {
    (1..=128).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}
