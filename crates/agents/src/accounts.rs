//! Which agents are installed and signed in, for the settings' Comptes tab: read from each agent's
//! own files (and the environment), never sent anywhere. Tokens are only checked for presence; the
//! account shown is its e-mail address (and plan or organization when the agent records one).

use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::Value;
use store::session::AgentKind;

use crate::cli::{find_program, user_path};

/// How an agent is signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Login {
    /// With an account: its address, and what it is (plan, organization…) when known.
    Account {
        email: Option<String>,
        detail: Option<String>,
    },
    /// With an API key, from where it was found.
    ApiKey(String),
    SignedOut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub kind: AgentKind,
    /// The agent's command line; None when it isn't installed.
    pub program: Option<PathBuf>,
    /// What the chat needs besides it (Codex's ACP adapter): its name, and where it is.
    pub adapter: Option<(&'static str, Option<PathBuf>)>,
    pub login: Login,
    /// What to run to install it, and to sign in.
    pub install: &'static str,
    pub login_command: &'static str,
}

impl Account {
    /// Ready for a chat: installed (its adapter too) and signed in.
    pub fn ready(&self) -> bool {
        self.program.is_some()
            && self.adapter.as_ref().is_none_or(|(_, path)| path.is_some())
            && self.login != Login::SignedOut
    }
}

/// Every agent's account, in the order they're offered.
pub fn read_all() -> Vec<Account> {
    AgentKind::ALL.iter().map(|kind| read(*kind)).collect()
}

pub fn read(kind: AgentKind) -> Account {
    let path = user_path();
    let names =
        |unix: &'static [&'static str], windows: &'static [&'static str]| if cfg!(windows) { windows } else { unix };
    match kind {
        AgentKind::Claude => Account {
            kind,
            program: crate::cli::resolve_claude().map(|c| c.program.clone()),
            adapter: None,
            login: claude_login(),
            install: "npm install -g @anthropic-ai/claude-code",
            login_command: "claude",
        },
        AgentKind::Gemini => Account {
            kind,
            program: find_program(names(&["gemini"], &["gemini.cmd", "gemini.exe"]), path),
            adapter: None,
            login: gemini_login(&home_dir_of("GEMINI_CLI_HOME").join(".gemini")),
            install: "npm install -g @google/gemini-cli",
            login_command: "gemini",
        },
        AgentKind::Codex => Account {
            kind,
            program: find_program(names(&["codex"], &["codex.cmd", "codex.exe"]), path),
            adapter: Some((
                "codex-acp",
                std::env::var_os("CAPITAINE_CODEX_BIN")
                    .map(PathBuf::from)
                    .or_else(|| find_program(names(&["codex-acp"], &["codex-acp.cmd", "codex-acp.exe"]), path)),
            )),
            login: codex_login(&codex_home()),
            install: "npm install -g @openai/codex @agentclientprotocol/codex-acp",
            login_command: "codex login",
        },
    }
}

fn home_dir_of(variable: &str) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).unwrap_or_else(store::paths::home_dir)
}

fn codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| store::paths::home_dir().join(".codex"))
}

fn env_set(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| !v.trim().is_empty())
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

/// Claude Code: its OAuth login (Keychain or credentials file), the account it records in
/// `.claude.json`; else an API key in the environment.
fn claude_login() -> Login {
    if crate::usage::read_credentials().is_some() {
        let config = match std::env::var_os("CLAUDE_CONFIG_DIR") {
            Some(dir) => PathBuf::from(dir).join(".claude.json"),
            None => store::paths::home_dir().join(".claude.json"),
        };
        let account = read_json(&config).map(|c| c["oauthAccount"].clone()).unwrap_or_default();
        return Login::Account {
            email: text(&account["emailAddress"]),
            detail: text(&account["organizationName"]).or_else(|| text(&account["billingType"])),
        };
    }
    if env_set("ANTHROPIC_API_KEY") {
        return Login::ApiKey("ANTHROPIC_API_KEY".into());
    }
    Login::SignedOut
}

/// Gemini CLI, in `dir` (`~/.gemini`): its Google login (`oauth_creds.json`, the active account in
/// `google_accounts.json`), the auth it was set to, or a key in the environment.
fn gemini_login(dir: &Path) -> Login {
    let selected = read_json(&dir.join("settings.json"))
        .and_then(|s| text(&s["security"]["auth"]["selectedType"]).or_else(|| text(&s["selectedAuthType"])));
    if dir.join("oauth_creds.json").is_file() {
        let email = read_json(&dir.join("google_accounts.json")).and_then(|a| text(&a["active"]));
        return Login::Account { email, detail: Some("Compte Google".into()) };
    }
    for name in ["GEMINI_API_KEY", "GOOGLE_API_KEY"] {
        if env_set(name) {
            return Login::ApiKey(name.into());
        }
    }
    match selected.as_deref() {
        Some("vertex-ai") => Login::ApiKey("Vertex AI".into()),
        Some("gemini-api-key") => Login::ApiKey("clé dans la configuration de Gemini".into()),
        Some("cloud-shell") => Login::ApiKey("Cloud Shell".into()),
        _ => Login::SignedOut,
    }
}

/// Codex, in `home` (`~/.codex`): `auth.json`, a ChatGPT login (its e-mail and plan read from the
/// identity token) or an API key; else a key in the environment.
fn codex_login(home: &Path) -> Login {
    if let Some(auth) = read_json(&home.join("auth.json")) {
        let mode = text(&auth["auth_mode"]);
        let has_key = text(&auth["OPENAI_API_KEY"]).is_some();
        if mode.as_deref() == Some("apikey") || (mode.is_none() && has_key && auth["tokens"].is_null()) {
            return Login::ApiKey("clé dans la configuration de Codex".into());
        }
        let tokens = &auth["tokens"];
        if tokens.is_object() {
            let claims = text(&tokens["id_token"]).and_then(|t| jwt_claims(&t)).unwrap_or_default();
            let plan = text(&claims["https://api.openai.com/auth"]["chatgpt_plan_type"]);
            let email = text(&claims["email"]).or_else(|| text(&claims["https://api.openai.com/profile"]["email"]));
            return Login::Account {
                email,
                detail: Some(plan.map(|p| format!("ChatGPT {p}")).unwrap_or("ChatGPT".into())),
            };
        }
    }
    if env_set("OPENAI_API_KEY") {
        return Login::ApiKey("OPENAI_API_KEY".into());
    }
    Login::SignedOut
}

/// A JWT's claims (its middle part), without checking it: only read to show who is signed in.
fn jwt_claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("capitaine-accounts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_a_chatgpt_login() {
        let dir = scratch("codex");
        let claims =
            serde_json::json!({"email": "a@b.fr", "https://api.openai.com/auth": {"chatgpt_plan_type": "plus"}});
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string());
        let auth = serde_json::json!({"auth_mode": "chatgpt", "tokens": {"id_token": format!("x.{payload}.y")}});
        std::fs::write(dir.join("auth.json"), auth.to_string()).unwrap();
        assert_eq!(
            codex_login(&dir),
            Login::Account { email: Some("a@b.fr".into()), detail: Some("ChatGPT plus".into()) }
        );
        std::fs::write(dir.join("auth.json"), r#"{"auth_mode": "apikey", "OPENAI_API_KEY": "sk"}"#).unwrap();
        assert!(matches!(codex_login(&dir), Login::ApiKey(_)));
    }

    #[test]
    fn reads_a_google_login() {
        let dir = scratch("gemini");
        assert!(matches!(gemini_login(&dir), Login::SignedOut | Login::ApiKey(_)));
        std::fs::write(dir.join("oauth_creds.json"), "{}").unwrap();
        std::fs::write(dir.join("google_accounts.json"), r#"{"active": "moi@gmail.com", "old": []}"#).unwrap();
        assert_eq!(
            gemini_login(&dir),
            Login::Account { email: Some("moi@gmail.com".into()), detail: Some("Compte Google".into()) }
        );
    }
}
