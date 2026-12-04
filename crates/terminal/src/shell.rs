use std::path::Path;

pub struct ShellSpec {
    pub program: String,
    pub args: Vec<String>,
}

fn find_on_path(executable: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(executable))
        .find(|c| c.exists())
        .map(|c| c.to_string_lossy().into_owned())
}

/// The user's default interactive shell for the current OS.
pub fn default_shell() -> ShellSpec {
    if cfg!(windows) {
        if let Some(program) = find_on_path("pwsh.exe").or_else(|| find_on_path("powershell.exe")) {
            return ShellSpec { program, args: vec!["-NoLogo".into()] };
        }
        return ShellSpec { program: std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()), args: vec![] };
    }
    let fallback = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" };
    let program = std::env::var("SHELL").ok().filter(|s| Path::new(s).exists()).unwrap_or_else(|| fallback.into());
    // Login shell: GUI-launched apps (Finder, Dock, .desktop) don't inherit the user's PATH otherwise.
    ShellSpec { program, args: vec!["-l".into()] }
}

/// Environment for spawned shells: the app's own, plus terminal hints.
pub fn shell_env() -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = std::env::vars().filter(|(key, _)| key != "CAPITAINE_DATA_DIR").collect();
    let mut set = |key: &str, value: &str| {
        env.retain(|(k, _)| k != key);
        env.push((key.into(), value.into()));
    };
    set("TERM", "xterm-256color");
    set("COLORTERM", "truecolor");
    set("TERM_PROGRAM", "Capitaine");
    if !cfg!(windows) && std::env::var_os("LANG").is_none() {
        set("LANG", "en_US.UTF-8");
    }
    env
}

/// Quotes paths dropped into a terminal so the shell reads each as one word.
pub fn quote_paths(paths: &[String]) -> String {
    let quoted: Vec<String> = paths
        .iter()
        .map(|p| {
            if p.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+,:@%".contains(c)) {
                p.clone()
            } else if cfg!(windows) {
                format!("\"{p}\"")
            } else {
                format!("'{}'", p.replace('\'', r"'\''"))
            }
        })
        .collect();
    format!("{} ", quoted.join(" "))
}
