//! Claude Code driven as a structured chat: one long-lived `claude -p` per chat, speaking
//! stream-json both ways. Messages and control requests go in on stdin; the conversation, live
//! deltas and permission prompts (`--permission-prompt-tool stdio`) come out on stdout. The
//! conversation is the same one an interactive `claude` writes, so it can be resumed in a terminal.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result, anyhow};
use parking_lot::Mutex;
use serde_json::{Value, json};

pub struct StartOptions {
    pub cwd: String,
    /// Conversation to continue (`--resume`); None starts a new one.
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    pub effort: Option<String>,
}

pub enum ChatEvent {
    /// Frames Claude wrote on stdout, batched.
    Messages(Vec<Value>),
    /// Claude stopped; the reason when it wasn't asked to.
    Exit(Option<String>),
}

type Pending = Arc<Mutex<HashMap<String, async_channel::Sender<Result<Value, String>>>>>;

pub struct ChatProcess {
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Child>,
    pending: Pending,
    stopped: Arc<std::sync::atomic::AtomicBool>,
    pub events: async_channel::Receiver<ChatEvent>,
}

pub const PERMISSION_MODES: [&str; 6] = ["default", "acceptEdits", "auto", "plan", "bypassPermissions", "dontAsk"];
const STDERR_KEPT_CHARS: usize = 4000;
// Noise for a chat: hook bookkeeping, plugin UI logs.
const DROPPED_SYSTEM: [&str; 4] = ["hook_started", "hook_response", "hook_progress", "ui_log"];

fn valid_option(value: &str) -> bool {
    (1..=64).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:[]-".contains(&b))
}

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

/// The `claude` executable and the environment to run it with; None when it isn't installed.
pub fn resolve_claude() -> Option<&'static ClaudeCli> {
    static RESOLVED: OnceLock<Option<ClaudeCli>> = OnceLock::new();
    RESOLVED
        .get_or_init(|| {
            let login = login_shell_path();
            let own = std::env::var("PATH").unwrap_or_default();
            let sep = if cfg!(windows) { ";" } else { ":" };
            let path_value = [login.as_str(), own.as_str()].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(sep);
            // Test hook: a stand-in for Claude Code.
            let program = std::env::var_os("CAPITAINE_CLAUDE_BIN").map(PathBuf::from).or_else(|| find_claude(&path_value))?;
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
    let home = crate::paths::home_dir();
    let sep = if cfg!(windows) { ';' } else { ':' };
    let mut dirs: Vec<PathBuf> = path_value.split(sep).filter(|d| !d.is_empty()).map(PathBuf::from).collect();
    dirs.extend([home.join(".local/bin"), home.join(".claude/local"), home.join(".npm-global/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()]);
    if let Ok(appdata) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("npm"));
    }
    dirs.into_iter().flat_map(|dir| names.iter().map(move |n| dir.join(n))).find(|c| c.is_file())
}

impl ChatProcess {
    pub fn start(options: StartOptions) -> Result<Arc<Self>> {
        let claude = resolve_claude().ok_or_else(|| anyhow!("Claude Code est introuvable. Installe-le (https://claude.com/claude-code) puis réessaie."))?;
        // `--replay-user-messages` echoes each message once Claude takes it, which tells queued from started.
        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
            "--permission-prompt-tool",
            "stdio",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        if let Some(id) = options.session_id.as_deref().filter(|id| crate::agents::sessions::is_session_id(id)) {
            args.extend(["--resume".into(), id.into()]);
        }
        if let Some(model) = options.model.as_deref().filter(|m| valid_option(m)) {
            args.extend(["--model".into(), model.into()]);
        }
        if let Some(mode) = options.permission_mode.as_deref().filter(|m| PERMISSION_MODES.contains(m)) {
            args.extend(["--permission-mode".into(), mode.into()]);
        }
        if let Some(effort) = options.effort.as_deref().filter(|e| valid_option(e)) {
            args.extend(["--effort".into(), effort.into()]);
        }

        let cwd = if crate::paths::is_dir(&options.cwd) { PathBuf::from(&options.cwd) } else { crate::paths::home_dir() };
        let mut command = Command::new(&claude.program);
        command
            .args(&args)
            .current_dir(cwd)
            .env_clear()
            .envs(claude.env.iter().cloned())
            // Session state frames (running / requires_action / idle) end turns that never get a result.
            .env("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn().context("Impossible de lancer Claude Code")?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("pas de sortie"))?;
        let mut stderr = child.stderr.take().ok_or_else(|| anyhow!("pas de sortie d'erreur"))?;

        let (tx, rx) = async_channel::unbounded();
        let pending: Pending = Default::default();
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let process = Arc::new(Self { stdin: Mutex::new(stdin), child: Mutex::new(child), pending: pending.clone(), stopped: stopped.clone(), events: rx });

        let stderr_text = Arc::new(Mutex::new(String::new()));
        {
            let stderr_text = stderr_text.clone();
            std::thread::Builder::new().name("claude-stderr".into()).spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = stderr.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut text = stderr_text.lock();
                    text.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if text.len() > STDERR_KEPT_CHARS {
                        let mut cut = text.len() - STDERR_KEPT_CHARS;
                        while !text.is_char_boundary(cut) {
                            cut += 1;
                        }
                        text.drain(..cut);
                    }
                }
            })?;
        }

        let weak = Arc::downgrade(&process);
        std::thread::Builder::new().name("claude-stdout".into()).spawn(move || {
            let mut reader = BufReader::with_capacity(256 * 1024, stdout);
            // Deltas arrive many per second: frames already read travel together.
            let mut batch: Vec<Value> = Vec::new();
            let flush = |batch: &mut Vec<Value>| {
                if !batch.is_empty() {
                    let _ = tx.try_send(ChatEvent::Messages(std::mem::take(batch)));
                }
            };
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let text = line.trim();
                if !text.is_empty()
                    && let Ok(message) = serde_json::from_str::<Value>(text)
                    && let Some(process) = weak.upgrade()
                    && let Some(kept) = process.route(message)
                {
                    batch.push(kept);
                }
                // Nothing more buffered: the next read would wait on Claude, so hand over what we have.
                if reader.buffer().is_empty() {
                    flush(&mut batch);
                }
            }
            flush(&mut batch);
            let status = weak.upgrade().and_then(|p| p.child.lock().wait().ok());
            for (_, sender) in pending.lock().drain() {
                let _ = sender.try_send(Err("Claude s’est arrêté.".into()));
            }
            if stopped.load(std::sync::atomic::Ordering::Acquire) {
                let _ = tx.try_send(ChatEvent::Exit(None));
                return;
            }
            let code = status.and_then(|s| s.code());
            let reason = if code == Some(0) { None } else { Some(friendly_exit(&stderr_text.lock(), code)) };
            let _ = tx.try_send(ChatEvent::Exit(reason));
        })?;
        Ok(process)
    }

    /// Answers what Claude asks that the chat doesn't handle; returns the frames the chat folds.
    fn route(&self, message: Value) -> Option<Value> {
        let kind = message["type"].as_str().unwrap_or_default();
        match kind {
            "control_response" => {
                let response = &message["response"];
                let id = response["request_id"].as_str()?;
                let sender = self.pending.lock().remove(id)?;
                let result = if response["subtype"] == "error" {
                    Err(response["error"].as_str().unwrap_or("Claude a refusé la requête.").to_string())
                } else {
                    Ok(response.get("response").cloned().unwrap_or(Value::Null))
                };
                let _ = sender.try_send(result);
                return None;
            }
            "control_request" => {
                let subtype = message["request"]["subtype"].as_str().unwrap_or_default();
                let id = message["request_id"].clone();
                // Only permission prompts are ours to answer; anything else (hooks, MCP, dialogs…) wasn't registered.
                if subtype == "request_user_dialog" {
                    self.write(&json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": {"behavior": "cancelled"}}}));
                    return None;
                }
                if subtype != "can_use_tool" {
                    self.write(&json!({"type": "control_response", "response": {"subtype": "error", "request_id": id, "error": "Non pris en charge par Capitaine"}}));
                    return None;
                }
            }
            "system" if DROPPED_SYSTEM.contains(&message["subtype"].as_str().unwrap_or_default()) => return None,
            "stream_event" if message["event"]["type"] == "content_block_delta" && message["event"]["delta"]["type"] == "signature_delta" => return None,
            _ => {}
        }
        Some(message)
    }

    fn write(&self, message: &Value) {
        let mut stdin = self.stdin.lock();
        if let Some(pipe) = stdin.as_mut() {
            let mut line = message.to_string();
            line.push('\n');
            if pipe.write_all(line.as_bytes()).and_then(|_| pipe.flush()).is_err() {
                *stdin = None;
            }
        }
    }

    /// `uuid` comes back on the replayed message, matching it to this send.
    pub fn send_user(&self, uuid: &str, content: Value) {
        self.write(&json!({"type": "user", "uuid": uuid, "message": {"role": "user", "content": content}, "parent_tool_use_id": null, "session_id": ""}));
    }

    /// Answers a `can_use_tool` request.
    pub fn respond(&self, request_id: &str, response: Value) {
        self.write(&json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": response}}));
    }

    /// Sends a control request; the receiver gets Claude's answer.
    pub fn control(&self, request: Value) -> async_channel::Receiver<Result<Value, String>> {
        let (tx, rx) = async_channel::bounded(1);
        let id = uuid::Uuid::new_v4().to_string();
        self.pending.lock().insert(id.clone(), tx);
        self.write(&json!({"type": "control_request", "request_id": id, "request": request}));
        rx
    }

    pub fn stop(&self) {
        self.stopped.store(true, std::sync::atomic::Ordering::Release);
        self.stdin.lock().take();
        let _ = self.child.lock().kill();
    }
}

impl Drop for ChatProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn friendly_exit(stderr: &str, code: Option<i32>) -> String {
    let text = stderr.trim();
    let lower = text.to_lowercase();
    if ["not logged in", "please run /login", "invalid api key", "authentication", "oauth token"].iter().any(|p| lower.contains(p)) {
        return "Claude Code n’est pas connecté : ouvre ce chat en terminal et lance /login.".into();
    }
    if lower.contains("no conversation found") || (lower.contains("session") && lower.contains("not found")) {
        return "Conversation introuvable : elle a peut-être été supprimée.".into();
    }
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(4)..].join("\n");
    if tail.is_empty() { format!("Claude Code s’est arrêté (code {}).", code.map(|c| c.to_string()).unwrap_or("?".into())) } else { tail }
}
