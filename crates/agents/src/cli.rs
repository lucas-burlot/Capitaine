//! The `claude` command line: where it is installed, and the environment to run it with. Shared by
//! the chat (`claude -p` in stream-json) and Git's AI functions (`claude -p` without tools).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// PATH as the user's login shell sets it: apps launched from a dock or menu don't inherit it.
fn login_shell_path() -> String {
    if cfg!(windows) {
        return String::new();
    }
    let shell = std::env::var("SHELL").ok().filter(|s| Path::new(s).exists()).unwrap_or_else(|| "/bin/sh".into());
    Command::new(shell)
        .args(["-lc", "printf \"%s\" \"$PATH\""])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

pub struct ClaudeCli {
    pub program: PathBuf,
    pub env: Vec<(String, String)>,
}

/// The login shell's PATH, then the app's own: where the user's command-line tools are.
pub fn user_path() -> &'static str {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let login = login_shell_path();
        let own = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ";" } else { ":" };
        [login.as_str(), own.as_str()].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(sep)
    })
}

/// The GitHub CLI (`gh`), for pull requests; None when it isn't installed.
pub fn resolve_gh() -> Option<&'static Path> {
    static RESOLVED: OnceLock<Option<PathBuf>> = OnceLock::new();
    RESOLVED
        .get_or_init(|| {
            // Test hook: a stand-in for gh.
            if let Some(bin) = std::env::var_os("CAPITAINE_GH_BIN") {
                return Some(PathBuf::from(bin));
            }
            let names: &[&str] = if cfg!(windows) { &["gh.exe"] } else { &["gh"] };
            find_program(names, user_path())
        })
        .as_deref()
}

/// The `claude` executable and the environment to run it with; None when it isn't installed.
pub fn resolve_claude() -> Option<&'static ClaudeCli> {
    static RESOLVED: OnceLock<Option<ClaudeCli>> = OnceLock::new();
    RESOLVED
        .get_or_init(|| {
            let sep = if cfg!(windows) { ";" } else { ":" };
            let path_value = user_path();
            // Test hook: a stand-in for Claude Code.
            let program =
                std::env::var_os("CAPITAINE_CLAUDE_BIN").map(PathBuf::from).or_else(|| find_claude(path_value))?;
            let mut env: Vec<(String, String)> = std::env::vars()
                // The markers that make Claude think it runs inside another Claude.
                .filter(|(k, _)| k != "CLAUDECODE" && k != "CLAUDE_CODE_ENTRYPOINT" && k != "PATH")
                .collect();
            let dir = program.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            // npm installs are node scripts: their interpreter must be on PATH too.
            env.push(("PATH".into(), format!("{dir}{sep}{path_value}")));
            Some(ClaudeCli { program, env })
        })
        .as_ref()
}

fn find_claude(path_value: &str) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    find_program(names, path_value)
}

/// The first of `names` in the PATH, or where installers usually put them.
pub fn find_program(names: &[&str], path_value: &str) -> Option<PathBuf> {
    let home = store::paths::home_dir();
    let sep = if cfg!(windows) { ';' } else { ':' };
    let mut dirs: Vec<PathBuf> = path_value.split(sep).filter(|d| !d.is_empty()).map(PathBuf::from).collect();
    dirs.extend([
        home.join(".local/bin"),
        home.join(".claude/local"),
        home.join(".npm-global/bin"),
        home.join(".cargo/bin"),
        home.join("go/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
    ]);
    if let Ok(appdata) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("npm"));
    }
    dirs.into_iter().flat_map(|dir| names.iter().map(move |n| dir.join(n))).find(|c| c.is_file())
}
