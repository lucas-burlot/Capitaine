//! Finds the Claude Code sessions running in Capitaine's terminals, without hooks: every
//! interactive Claude writes `<config>/sessions/<pid>.json` (its current session id and folder,
//! kept up to date across `/clear` and `/resume`), and the process tree says which shell it runs in.

use std::collections::HashMap;
use std::path::PathBuf;

pub use store::session::{AgentKind, SavedAgent};

// Claude may sit under wrappers (npx, a script…); never walk further than this.
const MAX_DEPTH: usize = 16;
const KEPT_SWITCHES: [&str; 2] = ["--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"];
const KEPT_OPTIONS: [&str; 3] = ["--model", "--permission-mode", "--effort"];

pub fn config_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| store::paths::home_dir().join(".claude"))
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
    // The other agents (ACP) keep their own session ids and take no command-line options from here.
    if !agent.kind.is_claude() {
        let session_id = agent.session_id.clone().filter(|id| crate::acp::is_session_id(id));
        return store::paths::is_dir(&agent.cwd).then(|| SavedAgent {
            kind: agent.kind,
            session_id,
            cwd: agent.cwd.clone(),
            args: Vec::new(),
        });
    }
    if let Some(id) = &agent.session_id
        && !is_session_id(id)
    {
        return None;
    }
    if !store::paths::is_dir(&agent.cwd) {
        return None;
    }
    let mut argv = vec!["claude".to_string()];
    argv.extend(agent.args.iter().cloned());
    Some(SavedAgent {
        kind: agent.kind,
        session_id: agent.session_id.clone(),
        cwd: agent.cwd.clone(),
        args: launch_options(&argv),
    })
}

/// The saved agent as it can be relaunched now; one with no conversation on disk restarts fresh.
pub fn resumable(agent: &SavedAgent) -> Option<SavedAgent> {
    let mut agent = sanitize(agent)?;
    // Whether an ACP agent still has the conversation is only known by asking it (`session/load`).
    if agent.kind.is_claude() && agent.session_id.as_deref().is_some_and(|id| !has_transcript(id)) {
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
fn read_process(pid: u32) -> Option<ProcessInfo> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name (field 2) may hold spaces and parentheses; the fields after it are plain.
    let rest = &stat[stat.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split(' ').collect();
    let args = std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|raw| {
            raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect()
        })
        .unwrap_or_default();
    Some(ProcessInfo { ppid: fields.get(1)?.parse().ok()?, start: fields.get(19).map(|s| s.to_string()), args })
}

#[cfg(target_os = "linux")]
fn process_table() -> Option<impl Fn(u32) -> Option<ProcessInfo>> {
    Some(read_process)
}

/// Every process: pid → (parent, arguments).
#[cfg(target_os = "linux")]
fn all_processes() -> HashMap<u32, (u32, Vec<String>)> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return HashMap::new() };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| read_process(pid).map(|p| (pid, (p.ppid, p.args))))
        .collect()
}

#[cfg(target_os = "macos")]
fn all_processes() -> HashMap<u32, (u32, Vec<String>)> {
    let Ok(output) = std::process::Command::new("ps").args(["-A", "-ww", "-o", "pid=,ppid=,args="]).output() else {
        return HashMap::new();
    };
    let mut rows: HashMap<u32, (u32, Vec<String>)> = HashMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut words = line.split_whitespace();
        let (Some(pid), Some(ppid)) =
            (words.next().and_then(|p| p.parse().ok()), words.next().and_then(|p| p.parse().ok()))
        else {
            continue;
        };
        rows.insert(pid, (ppid, words.map(String::from).collect()));
    }
    rows
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn all_processes() -> HashMap<u32, (u32, Vec<String>)> {
    HashMap::new()
}

#[cfg(target_os = "macos")]
fn process_table() -> Option<impl Fn(u32) -> Option<ProcessInfo>> {
    let rows = all_processes();
    Some(move |pid: u32| {
        rows.get(&pid).map(|(ppid, args)| ProcessInfo { ppid: *ppid, start: None, args: args.clone() })
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn process_table() -> Option<fn(u32) -> Option<ProcessInfo>> {
    None
}

/// The agent a command line runs, for the agents that don't report their state in the terminal
/// (Claude does, by OSC 7501): `gemini`, `codex`, or their npm scripts run by node.
fn program_agent(args: &[String]) -> Option<AgentKind> {
    let base = |arg: &String| {
        let name = arg.rsplit(['/', '\\']).next().unwrap_or(arg).to_lowercase();
        name.trim_end_matches(".exe").trim_end_matches(".cmd").trim_end_matches(".js").to_string()
    };
    let first = base(args.first()?);
    let named = |name: &str| match name {
        "gemini" => Some(AgentKind::Gemini),
        "codex" => Some(AgentKind::Codex),
        _ => None,
    };
    if let Some(kind) = named(&first) {
        return Some(kind);
    }
    if first == "node" || first == "bun" {
        let script = args.iter().skip(1).find(|a| !a.starts_with('-'))?;
        let lower = script.to_lowercase();
        return named(&base(script))
            .or_else(|| lower.contains("gemini-cli").then_some(AgentKind::Gemini))
            .or_else(|| lower.contains("@openai/codex").then_some(AgentKind::Codex));
    }
    None
}

/// The agents (other than Claude) running in terminals, keyed by terminal id, for the shells given
/// as terminal id → shell pid. The one closest to the shell wins.
pub fn find_programs(shells: &HashMap<String, u32>) -> HashMap<String, AgentKind> {
    if shells.is_empty() {
        return HashMap::new();
    }
    let table = all_processes();
    let terminal_of: HashMap<u32, &String> = shells.iter().map(|(t, pid)| (*pid, t)).collect();
    let mut found: HashMap<String, (AgentKind, usize)> = HashMap::new();
    for (pid, (ppid, args)) in &table {
        if terminal_of.contains_key(pid) {
            continue;
        }
        let Some(kind) = program_agent(args) else { continue };
        let mut parent = *ppid;
        for depth in 0..MAX_DEPTH {
            if parent <= 1 {
                break;
            }
            if let Some(terminal) = terminal_of.get(&parent) {
                if found.get(*terminal).is_none_or(|(_, d)| depth < *d) {
                    found.insert((*terminal).clone(), (kind, depth));
                }
                break;
            }
            parent = table.get(&parent).map(|(p, _)| *p).unwrap_or(0);
        }
    }
    found.into_iter().map(|(k, (kind, _))| (k, kind)).collect()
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
                    let agent = SavedAgent {
                        kind: Default::default(),
                        session_id: Some(claude.session_id.clone()),
                        cwd: claude.cwd.clone(),
                        args: launch_options(&me.args),
                    };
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
        let argv = strings(&[
            "claude",
            "--model",
            "opus",
            "-p",
            "hi",
            "--effort=high",
            "--model",
            "sonnet",
            "--dangerously-skip-permissions",
        ]);
        assert_eq!(
            launch_options(&argv),
            strings(&["--effort", "high", "--model", "sonnet", "--dangerously-skip-permissions"])
        );
    }

    #[test]
    fn recognizes_agent_programs() {
        assert_eq!(program_agent(&strings(&["/usr/local/bin/gemini", "-i", "x"])), Some(AgentKind::Gemini));
        assert_eq!(
            program_agent(&strings(&["node", "/home/u/.npm/lib/node_modules/@openai/codex/bin/codex.js"])),
            Some(AgentKind::Codex)
        );
        assert_eq!(program_agent(&strings(&["node", "--no-warnings", "/x/bin/gemini"])), Some(AgentKind::Gemini));
        assert_eq!(program_agent(&strings(&["/bin/zsh"])), None);
        assert_eq!(program_agent(&strings(&["claude"])), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn finds_an_agent_under_a_shell() {
        let dir = std::env::temp_dir().join(format!("capitaine-programs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("gemini");
        let _ = std::fs::remove_file(&link);
        // A shell under another name stands in for the agent (some `sleep`s refuse to).
        std::os::unix::fs::symlink("/bin/sh", &link).unwrap();
        // `; true`: the shell stays, its child is the agent.
        let mut shell = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("'{}' -c 'sleep 5'; true", link.display())])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let found = find_programs(&HashMap::from([("t".to_string(), shell.id())]));
        let _ = shell.kill();
        let _ = shell.wait();
        assert_eq!(found.get("t"), Some(&AgentKind::Gemini));
    }

    #[test]
    fn builds_resume_command() {
        let agent = SavedAgent {
            kind: Default::default(),
            session_id: Some("9827e671-b9e1-4534-a1a9-3dca86c348d9".into()),
            cwd: "/".into(),
            args: strings(&["--model", "opus[1m]"]),
        };
        assert_eq!(resume_command(&agent), "claude --resume 9827e671-b9e1-4534-a1a9-3dca86c348d9 --model 'opus[1m]'");
        assert!(!is_session_id("not-a-session"));
    }
}
