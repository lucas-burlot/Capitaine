//! One language server process, spoken to in JSON-RPC over its stdin and stdout. A thread reads
//! what it sends: answers to our requests, its diagnostics and progress, and its own requests,
//! which get a polite empty answer so that it never waits on us.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use serde_json::{Value, json};

use crate::DocShared;
use crate::text::{Encoding, path_to_uri, uri_to_path};

/// How long a server gets to answer the handshake (some load a whole project first).
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) type Reply = Result<Value, String>;

pub(crate) struct Shared {
    writer: Mutex<Box<dyn Write + Send>>,
    next_id: AtomicI64,
    pending: Mutex<HashMap<i64, Sender<Reply>>>,
    /// The open documents, by path, for the diagnostics the server publishes.
    pub(crate) documents: Mutex<HashMap<PathBuf, Weak<DocShared>>>,
    /// Work the server reports as under way (`$/progress`): token → title.
    progress: Mutex<HashMap<String, String>>,
    alive: AtomicBool,
    root: PathBuf,
}

pub(crate) struct Client {
    pub name: &'static str,
    pub(crate) shared: Arc<Shared>,
    pub(crate) encoding: Encoding,
    pub hover: bool,
    pub definition: bool,
    child: Option<Child>,
}

impl Shared {
    fn send(&self, message: &Value) -> std::io::Result<()> {
        let body = serde_json::to_string(message)?;
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len())?;
        writer.flush()
    }

    pub(crate) fn notify(&self, method: &str, params: Value) {
        if let Err(error) = self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params })) {
            log::debug!("lsp: {method} not sent: {error}");
        }
    }

    /// Sends a request; the answer arrives on the receiver (closed if the server stops first).
    pub(crate) fn request(&self, method: &str, params: Value) -> Receiver<Reply> {
        let (tx, rx) = async_channel::bounded(1);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if self.send(&message).is_err() {
            self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        }
        rx
    }

    fn respond(&self, id: Value, result: Result<Value, (i64, &str)>) {
        let message = match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
            }
        };
        let _ = self.send(&message);
    }

    pub(crate) fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// What the server says it's doing, if anything (indexing, a build…).
    pub(crate) fn busy(&self) -> Option<String> {
        let progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        progress.values().next().cloned()
    }

    fn dispatch(&self, message: Value) {
        let method = message.get("method").and_then(Value::as_str);
        let id = message.get("id").cloned();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        match (method, id) {
            (Some(method), Some(id)) => self.answer(method, id, &params),
            (Some(method), None) => self.on_notification(method, params),
            (None, Some(id)) => {
                let Some(id) = id.as_i64() else { return };
                let Some(tx) = self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id) else { return };
                let reply = match message.get("error") {
                    Some(error) => Err(error.get("message").and_then(Value::as_str).unwrap_or("erreur").to_string()),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = tx.try_send(reply);
            }
            (None, None) => {}
        }
    }

    /// The server's own requests: nothing to configure, nothing to show, no edit applied.
    fn answer(&self, method: &str, id: Value, params: &Value) {
        let result = match method {
            "workspace/configuration" => {
                let items = params.get("items").and_then(Value::as_array).map_or(0, Vec::len);
                Ok(Value::Array(vec![Value::Null; items]))
            }
            "workspace/workspaceFolders" => Ok(json!([folder(&self.root)])),
            "window/workDoneProgress/create"
            | "client/registerCapability"
            | "client/unregisterCapability"
            | "window/showMessageRequest"
            | "workspace/diagnostic/refresh"
            | "workspace/semanticTokens/refresh"
            | "workspace/inlayHint/refresh"
            | "workspace/codeLens/refresh" => Ok(Value::Null),
            "workspace/applyEdit" => Ok(json!({ "applied": false })),
            _ => Err((-32601, "méthode non prise en charge")),
        };
        self.respond(id, result);
    }

    fn on_notification(&self, method: &str, params: Value) {
        match method {
            "textDocument/publishDiagnostics" => {
                let Some(path) = params.get("uri").and_then(Value::as_str).and_then(uri_to_path) else { return };
                let document =
                    self.documents.lock().unwrap_or_else(|e| e.into_inner()).get(&path).and_then(Weak::upgrade);
                if let Some(document) = document {
                    let list = params.get("diagnostics").and_then(Value::as_array).cloned().unwrap_or_default();
                    document.publish(list);
                }
            }
            "$/progress" => {
                let token = match params.get("token") {
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                    None => return,
                };
                let value = params.get("value").cloned().unwrap_or(Value::Null);
                let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
                match value.get("kind").and_then(Value::as_str) {
                    Some("begin") => {
                        let title = value.get("title").and_then(Value::as_str).unwrap_or_default().to_string();
                        progress.insert(token, title);
                    }
                    Some("end") => {
                        progress.remove(&token);
                    }
                    _ => {}
                }
            }
            "window/logMessage" | "window/showMessage" => {
                let text = params.get("message").and_then(Value::as_str).unwrap_or_default();
                log::debug!("lsp: {text}");
            }
            _ => {}
        }
    }
}

fn folder(root: &Path) -> Value {
    let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    json!({ "uri": path_to_uri(root), "name": name })
}

/// Reads the server's messages until its output closes.
fn read_loop(reader: impl Read, shared: Arc<Shared>) {
    let mut reader = BufReader::new(reader);
    'messages: loop {
        let mut length = None;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break 'messages,
                Ok(_) => {}
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse::<usize>().ok();
            }
        }
        let Some(length) = length else { continue };
        let mut body = vec![0; length];
        if reader.read_exact(&mut body).is_err() {
            break;
        }
        match serde_json::from_slice::<Value>(&body) {
            Ok(message) => shared.dispatch(message),
            Err(error) => log::debug!("lsp: unreadable message: {error}"),
        }
    }
    shared.alive.store(false, Ordering::Relaxed);
    // Whoever still waits on an answer learns that none will come.
    shared.pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Truthy capability: `true` or an options object.
fn supports(capabilities: &Value, name: &str) -> bool {
    match capabilities.get(name) {
        Some(Value::Bool(on)) => *on,
        Some(Value::Object(_)) => true,
        _ => false,
    }
}

impl Client {
    /// Starts the server in `root` and shakes hands with it. Blocks.
    pub(crate) fn start(
        name: &'static str,
        program: &crate::install::Program,
        root: &Path,
        options: Value,
    ) -> Result<Client, String> {
        let mut command = Command::new(&program.path);
        let sep = if cfg!(windows) { ";" } else { ":" };
        // Node servers need `node` on the PATH, which a dock-launched app doesn't have.
        let mut path: Vec<String> = program
            .path
            .parent()
            .into_iter()
            .chain(program.path_dirs.iter().map(PathBuf::as_path))
            .map(|d| d.to_string_lossy().into_owned())
            .collect();
        path.push(agents::cli::user_path().to_string());
        command
            .args(program.args)
            .current_dir(root)
            .env("PATH", path.join(sep))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn().map_err(|e| format!("{name} ne démarre pas : {e}"))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(format!("{name} ne démarre pas"));
        };
        match Self::connect(name, root, options, Box::new(stdout), Box::new(stdin)) {
            Ok(mut client) => {
                client.child = Some(child);
                Ok(client)
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(error)
            }
        }
    }

    /// The handshake, over any pipe: `initialize`, then `initialized`.
    pub(crate) fn connect(
        name: &'static str,
        root: &Path,
        options: Value,
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
    ) -> Result<Client, String> {
        let shared = Arc::new(Shared {
            writer: Mutex::new(writer),
            next_id: AtomicI64::new(1),
            pending: Mutex::new(HashMap::new()),
            documents: Mutex::new(HashMap::new()),
            progress: Mutex::new(HashMap::new()),
            alive: AtomicBool::new(true),
            root: root.to_path_buf(),
        });
        let reading = shared.clone();
        std::thread::Builder::new()
            .name(format!("lsp {name}"))
            .spawn(move || read_loop(reader, reading))
            .map_err(|e| e.to_string())?;
        let params = json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "Capitaine", "version": env!("CARGO_PKG_VERSION") },
            "rootUri": path_to_uri(root),
            "initializationOptions": options,
            "rootPath": root.to_string_lossy(),
            "workspaceFolders": [folder(root)],
            "capabilities": {
                "general": { "positionEncodings": ["utf-32", "utf-16"] },
                "window": { "workDoneProgress": true },
                "workspace": { "configuration": true, "workspaceFolders": true },
                "textDocument": {
                    "synchronization": { "didSave": true, "dynamicRegistration": false },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "definition": { "linkSupport": true },
                    "publishDiagnostics": { "relatedInformation": false }
                }
            }
        });
        let reply = shared.request("initialize", params);
        let started = Instant::now();
        let result = loop {
            match reply.try_recv() {
                Ok(result) => break result,
                Err(async_channel::TryRecvError::Closed) => break Err(format!("{name} s’est arrêté au démarrage")),
                Err(async_channel::TryRecvError::Empty) if started.elapsed() > INITIALIZE_TIMEOUT => {
                    break Err(format!("{name} ne répond pas"));
                }
                Err(async_channel::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(20)),
            }
        }?;
        let capabilities = result.get("capabilities").cloned().unwrap_or(Value::Null);
        let encoding = match capabilities.get("positionEncoding").and_then(Value::as_str) {
            Some("utf-32") => Encoding::Utf32,
            _ => Encoding::Utf16,
        };
        shared.notify("initialized", json!({}));
        Ok(Client {
            name,
            encoding,
            hover: supports(&capabilities, "hoverProvider"),
            definition: supports(&capabilities, "definitionProvider"),
            shared,
            child: None,
        })
    }
}

impl Drop for Client {
    /// Asks the server to stop, and stops it if it doesn't within a few seconds.
    fn drop(&mut self) {
        let shared = self.shared.clone();
        let child = self.child.take();
        let _ = std::thread::Builder::new().name("lsp shutdown".into()).spawn(move || {
            if shared.alive() {
                let reply = shared.request("shutdown", Value::Null);
                let started = Instant::now();
                while reply.is_empty() && !reply.is_closed() && started.elapsed() < Duration::from_secs(3) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                shared.notify("exit", Value::Null);
            }
            if let Some(mut child) = child {
                let started = Instant::now();
                while matches!(child.try_wait(), Ok(None)) && started.elapsed() < Duration::from_secs(2) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = child.kill();
                let _ = child.wait();
            }
        });
    }
}
