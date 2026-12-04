//! Finds the Claude Code sessions running in Capitaine's terminals, without hooks: every
//! interactive Claude writes `<config>/sessions/<pid>.json` (its current session id and folder,
//! kept up to date across `/clear` and `/resume`), and the process tree says which shell it runs in.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// A Claude Code session that was open in a terminal (same shape as the Electron app's).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAgent {
    /// None when Claude was open but the conversation had no message yet: it reopens fresh.
    pub session_id: Option<String>,
    /// Where Claude ran; its conversations are stored per folder.
    pub cwd: String,
    /// Launch options carried over (permission mode, model, effort).
    #[serde(default)]
    pub args: Vec<String>,
}

// Claude may sit under wrappers (npx, a script…); never walk further than this.
const MAX_DEPTH: usize = 16;
const KEPT_SWITCHES: [&str; 2] = ["--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"];
const KEPT_OPTIONS: [&str; 3] = ["--model", "--permission-mode", "--effort"];

pub fn config_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| crate::paths::home_dir().join(".claude"))
}

pub fn is_session_id(value: &str) -> bool {
    let parts: Vec<&str> = value.split('-').collect();
    let lens = [8, 4, 4, 4, 12];
    parts.len() == 5 && parts.iter().zip(lens).all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn valid_option_value(value: &str) -> bool {
    (1..=64).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:[]-".contains(&b))
}

/// Claude can only resume a conversation it wrote down, i.e. one with at least one message.
pub fn has_transcript(session_id: &str) -> bool {
    if !is_session_id(session_id) {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(config_dir().join("projects")) else { return false };
    entries.flatten().any(|entry| entry.path().join(format!("{session_id}.jsonl")).exists())
}

/// Checks a saved agent; None when it can't be relaunched.
pub fn sanitize(agent: &SavedAgent) -> Option<SavedAgent> {
    if let Some(id) = &agent.session_id
        && !is_session_id(id)
    {
        return None;
    }
    if !crate::paths::is_dir(&agent.cwd) {
        return None;
    }
    let mut argv = vec!["claude".to_string()];
    argv.extend(agent.args.iter().cloned());
    Some(SavedAgent { session_id: agent.session_id.clone(), cwd: agent.cwd.clone(), args: launch_options(&argv) })
}

/// The saved agent as it can be relaunched now; one with no conversation on disk restarts fresh.
pub fn resumable(agent: &SavedAgent) -> Option<SavedAgent> {
    let mut agent = sanitize(agent)?;
    if agent.session_id.as_deref().is_some_and(|id| !has_transcript(id)) {
        agent.session_id = None;
    }
    Some(agent)
}

/// What to type in the restored shell. Typed rather than spawned so the user's aliases apply.
pub fn resume_command(agent: &SavedAgent) -> String {
    let mut words = vec!["claude".to_string()];
    if let Some(id) = &agent.session_id {
        words.push("--resume".into());
        words.push(id.clone());
    }
    let mut argv = vec!["claude".to_string()];
    argv.extend(agent.args.iter().cloned());
    words.extend(launch_options(&argv));
    words.iter().map(|w| quote_word(w)).collect::<Vec<_>>().join(" ")
}

fn quote_word(word: &str) -> String {
    if !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:=-".contains(&b)) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// The options among `argv` (program first) that a resumed session should keep.
fn launch_options(argv: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut i = 1;
    while i < argv.len() {
        let arg = &argv[i];
        i += 1;
        if KEPT_SWITCHES.contains(&arg.as_str()) {
            if !kept.contains(arg) {
                kept.push(arg.clone());
            }
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        if !KEPT_OPTIONS.contains(&name) {
            continue;
        }
        let value = match inline {
            Some(v) => v,
            None => match argv.get(i) {
                Some(v) => {
                    i += 1;
                    v.clone()
                }
                None => continue,
            },
        };
        if !valid_option_value(&value) {
            continue;
        }
        // Given twice, the last one wins (as Claude reads it).
        if let Some(at) = kept.iter().position(|k| k == name) {
            kept.drain(at..at + 2);
        }
        kept.push(name.to_string());
        kept.push(value);
    }
    kept
}

struct ClaudeProcess {
    pid: u32,
    session_id: String,
    cwd: String,
    /// Process start time as Claude recorded it, to rule out a reused pid.
    proc_start: Option<String>,
}

struct ProcessInfo {
    ppid: u32,
    start: Option<String>,
    args: Vec<String>,
}

fn claude_processes() -> Vec<ClaudeProcess> {
    let Ok(entries) = std::fs::read_dir(config_dir().join("sessions")) else { return Vec::new() };
    let mut result = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(pid) = name.strip_suffix(".json").and_then(|p| p.parse::<u32>().ok()) else { continue };
        let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
        let Ok(data) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        // `claude -p` and SDK processes aren't sessions the user had open.
        if data.get("kind").is_some_and(|k| k != "interactive") {
            continue;
        }
        let (Some(session_id), Some(cwd)) = (data["sessionId"].as_str(), data["cwd"].as_str()) else { continue };
        if !is_session_id(session_id) {
            continue;
        }
        result.push(ClaudeProcess {
            pid,
            session_id: session_id.into(),
            cwd: cwd.into(),
            proc_start: data["procStart"].as_str().map(Into::into),
        });
    }
    result
}

#[cfg(target_os = "linux")]
fn process_table() -> Option<impl Fn(u32) -> Option<ProcessInfo>> {
    Some(|pid: u32| {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name (field 2) may hold spaces and parentheses; the fields after it are plain.
        let rest = &stat[stat.rfind(')')? + 2..];
        let fields: Vec<&str> = rest.split(' ').collect();
        let args = std::fs::read(format!("/proc/{pid}/cmdline"))
            .map(|raw| raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
            .unwrap_or_default();
        Some(ProcessInfo { ppid: fields.get(1)?.parse().ok()?, start: fields.get(19).map(|s| s.to_string()), args })
    })
}

#[cfg(target_os = "macos")]
fn process_table() -> Option<impl Fn(u32) -> Option<ProcessInfo>> {
    let output = std::process::Command::new("ps").args(["-A", "-ww", "-o", "pid=,ppid=,args="]).output().ok()?;
    let mut rows: HashMap<u32, (u32, Vec<String>)> = HashMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut words = line.split_whitespace();
        let (Some(pid), Some(ppid)) = (words.next().and_then(|p| p.parse().ok()), words.next().and_then(|p| p.parse().ok())) else {
            continue;
        };
        rows.insert(pid, (ppid, words.map(String::from).collect()));
    }
    Some(move |pid: u32| rows.get(&pid).map(|(ppid, args)| ProcessInfo { ppid: *ppid, start: None, args: args.clone() }))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn process_table() -> Option<fn(u32) -> Option<ProcessInfo>> {
    None
}

/// Claude sessions, keyed by terminal id, for the shells given as terminal id → shell pid.
pub fn find_agents(shells: &HashMap<String, u32>) -> HashMap<String, SavedAgent> {
    let mut found: HashMap<String, (SavedAgent, usize)> = HashMap::new();
    if shells.is_empty() {
        return HashMap::new();
    }
    let claudes = claude_processes();
    if claudes.is_empty() {
        return HashMap::new();
    }
    let Some(table) = process_table() else { return HashMap::new() };
    let terminal_of: HashMap<u32, &String> = shells.iter().map(|(t, pid)| (*pid, t)).collect();
    for claude in claudes {
        let Some(me) = table(claude.pid) else { continue };
        if let (Some(a), Some(b)) = (&claude.proc_start, &me.start)
            && a != b
        {
            continue;
        }
        let mut pid = me.ppid;
        for depth in 0..MAX_DEPTH {
            if pid <= 1 {
                break;
            }
            if let Some(terminal) = terminal_of.get(&pid) {
                // A Claude started from inside another one: the outer one is what the terminal shows.
                let closer = found.get(*terminal).is_none_or(|(_, d)| depth < *d);
                if closer {
                    let agent = SavedAgent { session_id: Some(claude.session_id.clone()), cwd: claude.cwd.clone(), args: launch_options(&me.args) };
                    found.insert((*terminal).clone(), (agent, depth));
                }
                break;
            }
            pid = table(pid).map(|p| p.ppid).unwrap_or(0);
        }
    }
    found.into_iter().map(|(k, (agent, _))| (k, agent)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn keeps_launch_options() {
        let argv = strings(&["claude", "--model", "opus", "-p", "hi", "--effort=high", "--model", "sonnet", "--dangerously-skip-permissions"]);
        assert_eq!(launch_options(&argv), strings(&["--effort", "high", "--model", "sonnet", "--dangerously-skip-permissions"]));
    }

    #[test]
    fn builds_resume_command() {
        let agent = SavedAgent {
            session_id: Some("9827e671-b9e1-4534-a1a9-3dca86c348d9".into()),
            cwd: "/".into(),
            args: strings(&["--model", "opus[1m]"]),
        };
        assert_eq!(resume_command(&agent), "claude --resume 9827e671-b9e1-4534-a1a9-3dca86c348d9 --model 'opus[1m]'");
        assert!(!is_session_id("not-a-session"));
    }
}
