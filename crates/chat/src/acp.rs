//! An agent driven over the Agent Client Protocol (ACP): JSON-RPC 2.0, one message per line on
//! stdin / stdout. The chat sends requests (`initialize`, `session/new`, `session/prompt`…) and
//! gets their answers; the agent sends notifications (`session/update`) and requests of its own
//! (`session/request_permission`). Nothing here knows which agent it is.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{Context as _, Result, anyhow};
use parking_lot::Mutex;
use serde_json::{Value, json};

use agents::acp::AcpCommand;

/// The protocol version Capitaine speaks.
pub const PROTOCOL_VERSION: u64 = 1;
/// JSON-RPC: the agent asked for a method the client doesn't offer.
const METHOD_NOT_FOUND: i64 = -32601;
/// ACP: the agent needs the user to sign in first.
pub const AUTH_REQUIRED: i64 = -32000;
const STDERR_KEPT_CHARS: usize = 4000;

/// What the agent sent, in order.
pub enum Incoming {
    /// `session/update` and any other notification: (method, params).
    Notification(String, Value),
    /// A request the chat must answer: (id, method, params).
    Request(Value, String, Value),
    /// The answer to one of the chat's requests. It travels in order with the updates, so whoever
    /// waits on it (`resolve`) sees the updates sent before it already folded.
    Response(u64, Answer),
}

pub enum AcpEvent {
    /// Messages read together (updates stream in many per second).
    Messages(Vec<Incoming>),
    /// The agent stopped; the reason when it wasn't asked to.
    Exit(Option<String>),
}

/// An error the agent answered a request with.
#[derive(Clone, Debug)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

pub type Answer = Result<Value, RpcError>;
type Pending = Arc<Mutex<HashMap<u64, async_channel::Sender<Answer>>>>;

pub struct AcpProcess {
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Child>,
    pending: Pending,
    next_id: AtomicU64,
    stopped: Arc<AtomicBool>,
    pub events: async_channel::Receiver<AcpEvent>,
}

impl AcpProcess {
    pub fn start(command: AcpCommand, cwd: &str, name: &'static str) -> Result<Arc<Self>> {
        let dir = if store::paths::is_dir(cwd) { PathBuf::from(cwd) } else { store::paths::home_dir() };
        let mut cmd = Command::new(&command.program);
        cmd.args(&command.args)
            .current_dir(dir)
            .env_clear()
            .envs(command.env.iter().cloned())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().with_context(|| format!("Impossible de lancer {name}"))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("pas de sortie"))?;
        let mut stderr = child.stderr.take().ok_or_else(|| anyhow!("pas de sortie d'erreur"))?;

        let (tx, rx) = async_channel::unbounded();
        let pending: Pending = Default::default();
        let stopped = Arc::new(AtomicBool::new(false));
        let process = Arc::new(Self {
            stdin: Mutex::new(stdin),
            child: Mutex::new(child),
            pending: pending.clone(),
            next_id: AtomicU64::new(1),
            stopped: stopped.clone(),
            events: rx,
        });

        let stderr_text = Arc::new(Mutex::new(String::new()));
        {
            let stderr_text = stderr_text.clone();
            std::thread::Builder::new().name("acp-stderr".into()).spawn(move || {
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
        std::thread::Builder::new().name("acp-stdout".into()).spawn(move || {
            let mut reader = BufReader::with_capacity(256 * 1024, stdout);
            let mut batch: Vec<Incoming> = Vec::new();
            let flush = |batch: &mut Vec<Incoming>| {
                if !batch.is_empty() {
                    let _ = tx.try_send(AcpEvent::Messages(std::mem::take(batch)));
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
                // Agents may log on stdout before speaking: only JSON objects are messages.
                if text.starts_with('{')
                    && let Ok(message) = serde_json::from_str::<Value>(text)
                    && let Some(process) = weak.upgrade()
                    && let Some(kept) = process.route(message)
                {
                    batch.push(kept);
                }
                if reader.buffer().is_empty() {
                    flush(&mut batch);
                }
            }
            flush(&mut batch);
            let status = weak.upgrade().and_then(|p| p.child.lock().wait().ok());
            for (_, sender) in pending.lock().drain() {
                let _ = sender.try_send(Err(RpcError { code: 0, message: format!("{name} s’est arrêté.") }));
            }
            if stopped.load(Ordering::Acquire) {
                let _ = tx.try_send(AcpEvent::Exit(None));
                return;
            }
            let code = status.and_then(|s| s.code());
            let reason = friendly_exit(&stderr_text.lock(), code, name);
            let _ = tx.try_send(AcpEvent::Exit(Some(reason)));
        })?;
        Ok(process)
    }

    /// Answers go to whoever asked; the rest goes to the chat.
    fn route(&self, message: Value) -> Option<Incoming> {
        let method = message["method"].as_str().map(String::from);
        let id = message.get("id").cloned().filter(|id| !id.is_null());
        match (method, id) {
            (Some(method), Some(id)) => {
                if method == "session/request_permission" {
                    return Some(Incoming::Request(id, method, message["params"].clone()));
                }
                // Files and terminals stay the agent's own: Capitaine announced neither.
                self.write(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": METHOD_NOT_FOUND, "message": format!("{method} : non pris en charge par Capitaine")}}));
                None
            }
            (Some(method), None) => Some(Incoming::Notification(method, message["params"].clone())),
            (None, Some(id)) => {
                let answer = match message.get("error") {
                    Some(error) => {
                        Err(RpcError { code: error["code"].as_i64().unwrap_or_default(), message: error_text(error) })
                    }
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                Some(Incoming::Response(id.as_u64()?, answer))
            }
            (None, None) => None,
        }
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

    /// Hands an answer (`Incoming::Response`) to the request waiting on it.
    pub fn resolve(&self, id: u64, answer: Answer) {
        if let Some(sender) = self.pending.lock().remove(&id) {
            let _ = sender.try_send(answer);
        }
    }

    /// Sends a request; the receiver gets the agent's answer.
    pub fn request(&self, method: &str, params: Value) -> async_channel::Receiver<Answer> {
        let (tx, rx) = async_channel::bounded(1);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.pending.lock().insert(id, tx);
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        rx
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Answers one of the agent's requests.
    pub fn respond(&self, id: &Value, result: Value) {
        self.write(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.stdin.lock().take();
        let _ = self.child.lock().kill();
    }
}

impl Drop for AcpProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

/// An error object's message, with its details when they say more.
fn error_text(error: &Value) -> String {
    let message = error["message"].as_str().unwrap_or("Erreur").trim().to_string();
    let details = match &error["data"] {
        Value::String(s) => s.trim().to_string(),
        Value::Object(o) => {
            o.get("details").or_else(|| o.get("message")).and_then(Value::as_str).unwrap_or_default().trim().to_string()
        }
        _ => String::new(),
    };
    if details.is_empty() || message.contains(&details) { message } else { format!("{message} : {details}") }
}

fn friendly_exit(stderr: &str, code: Option<i32>, name: &str) -> String {
    let text = stderr.trim();
    let lower = text.to_lowercase();
    if lower.contains("unknown argument") || lower.contains("unknown option") || lower.contains("unexpected argument") {
        return format!("{name} ne connaît pas le mode ACP : mets-le à jour puis relance ce chat.");
    }
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(4)..].join("\n");
    if tail.is_empty() {
        format!("{name} s’est arrêté (code {}).", code.map(|c| c.to_string()).unwrap_or("?".into()))
    } else {
        tail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_text_adds_details() {
        assert_eq!(
            error_text(&json!({"message": "Internal error", "data": {"details": "quota"}})),
            "Internal error : quota"
        );
        assert_eq!(error_text(&json!({"message": "Authentication required"})), "Authentication required");
    }
}
