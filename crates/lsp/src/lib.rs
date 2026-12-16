//! Language servers for the editor: its diagnostics, what the mouse rests on (hover), and where a
//! symbol is defined. One server per language and project folder, shared by the files open in it,
//! started with the first one and stopped with the last.
//!
//! Positions here are the editor's: 0-based lines, columns in characters. They are converted to
//! and from what the server counts.

mod client;
pub mod install;
pub mod servers;
pub mod text;

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use async_channel::{Receiver, Sender};
use lsp_types::{Diagnostic, GotoDefinitionResponse, Hover, LocationLink, Position, Range};
use serde_json::{Value, json};

use client::Client;
use text::{Lines, path_to_uri, uri_to_path};

pub use install::installing;
pub use servers::{ServerSpec, server_for};

/// Why a file has no language server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// None is known for its language.
    NoServer,
    /// The one for its language isn't installed.
    Missing { server: &'static str },
    /// It didn't start, or stopped.
    Failed { server: &'static str, message: String },
}

/// The text the server has, and its version.
struct DocState {
    version: i32,
    text: String,
}

pub(crate) struct DocShared {
    state: Mutex<DocState>,
    encoding: text::Encoding,
    diagnostics: Sender<Vec<Diagnostic>>,
}

impl DocShared {
    /// The server's diagnostics for the file, columns in characters, in the order of the text.
    fn publish(&self, list: Vec<Value>) {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let lines = Lines::new(&state.text);
        let mut diagnostics: Vec<Diagnostic> = list
            .into_iter()
            .filter_map(|d| serde_json::from_value::<Diagnostic>(d).ok())
            .map(|mut d| {
                d.range = lines.range_to_editor(d.range, self.encoding);
                d
            })
            .collect();
        diagnostics.sort_by_key(|d| (d.range.start.line, d.range.start.character));
        let _ = self.diagnostics.try_send(diagnostics);
    }
}

/// A file open in a language server. Closed in the server when dropped.
pub struct Document {
    client: Arc<Client>,
    shared: Arc<DocShared>,
    path: PathBuf,
    uri: String,
    diagnostics: Receiver<Vec<Diagnostic>>,
}

type ClientSlot = Arc<Mutex<Weak<Client>>>;

/// The running servers, by name and folder.
static CLIENTS: LazyLock<Mutex<HashMap<(&'static str, PathBuf), ClientSlot>>> = LazyLock::new(Default::default);

/// Files a server pointed to outside its folder (a library's sources): they open in that server
/// rather than starting another one on the library.
static ADOPTED: LazyLock<Mutex<HashMap<PathBuf, Weak<Client>>>> = LazyLock::new(Default::default);

/// Opens `path` in its language's server, starting it if needed. With `auto_install`, a server
/// the machine doesn't have is installed first ([`install`]). The work runs in a thread of its
/// own: this is safe to await anywhere.
pub fn open(
    path: PathBuf,
    language: &'static str,
    text: String,
    auto_install: bool,
) -> impl Future<Output = Result<Document, Unavailable>> {
    let (tx, rx) = async_channel::bounded(1);
    let spawned = std::thread::Builder::new()
        .name("lsp open".into())
        .spawn(move || {
            let _ = tx.send_blocking(open_blocking(path, language, text, auto_install));
        })
        .is_ok();
    async move {
        if !spawned {
            return Err(Unavailable::NoServer);
        }
        rx.recv().await.unwrap_or(Err(Unavailable::NoServer))
    }
}

fn open_blocking(
    path: PathBuf,
    language: &'static str,
    text: String,
    auto_install: bool,
) -> Result<Document, Unavailable> {
    let spec = server_for(language).ok_or(Unavailable::NoServer)?;
    let adopted = ADOPTED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&path)
        .and_then(Weak::upgrade)
        .filter(|c| c.name == spec.name && c.shared.alive());
    let client = match adopted {
        Some(client) => client,
        None => client_for(spec, servers::find_root(&path, spec), auto_install)?,
    };
    let language_id = servers::language_id(&path, language);
    Ok(Document::attach(client, path, language_id, text))
}

fn client_for(spec: &'static ServerSpec, root: PathBuf, auto_install: bool) -> Result<Arc<Client>, Unavailable> {
    let slot = CLIENTS.lock().unwrap_or_else(|e| e.into_inner()).entry((spec.name, root.clone())).or_default().clone();
    // One start at a time per server and folder; other servers don't wait on this one.
    let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(client) = slot.upgrade().filter(|c| c.shared.alive()) {
        return Ok(client);
    }
    let program = program_for(spec, auto_install)?;
    let options = spec.initialization.map(|f| f(&program.path)).unwrap_or(Value::Null);
    let client = Client::start(spec.name, &program, &root, options)
        .map_err(|message| Unavailable::Failed { server: spec.name, message })?;
    let client = Arc::new(client);
    *slot = Arc::downgrade(&client);
    Ok(client)
}

/// The machine's server first, then the one Capitaine installed, then one it installs now.
fn program_for(spec: &'static ServerSpec, auto_install: bool) -> Result<install::Program, Unavailable> {
    if let Some((path, args)) = servers::resolve_system(spec) {
        return Ok(install::Program { path, args, path_dirs: Vec::new() });
    }
    if let Some(program) = install::installed(spec) {
        return Ok(program);
    }
    if !auto_install || spec.managed.is_none() {
        return Err(Unavailable::Missing { server: spec.name });
    }
    install::install(spec).map_err(|error| Unavailable::Failed {
        server: spec.name,
        message: format!("L’installation de {} a échoué : {error}", spec.name),
    })
}

impl Document {
    fn attach(client: Arc<Client>, path: PathBuf, language_id: &str, text: String) -> Self {
        let (tx, rx) = async_channel::unbounded();
        let uri = path_to_uri(&path);
        let shared = Arc::new(DocShared {
            state: Mutex::new(DocState { version: 0, text }),
            encoding: client.encoding,
            diagnostics: tx,
        });
        client.shared.documents.lock().unwrap_or_else(|e| e.into_inner()).insert(path.clone(), Arc::downgrade(&shared));
        {
            let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            client.shared.notify(
                "textDocument/didOpen",
                json!({ "textDocument": { "uri": uri, "languageId": language_id, "version": 0, "text": state.text } }),
            );
        }
        Self { client, shared, path, uri, diagnostics: rx }
    }

    /// The server's name, as the header shows it.
    pub fn server(&self) -> &'static str {
        self.client.name
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn has_hover(&self) -> bool {
        self.client.hover
    }

    pub fn has_definition(&self) -> bool {
        self.client.definition
    }

    /// False once the server has stopped (crashed, killed): nothing more will come from it.
    pub fn alive(&self) -> bool {
        self.client.shared.alive()
    }

    /// What the server says it's busy with (indexing, a build…), if anything.
    pub fn busy(&self) -> Option<String> {
        self.client.shared.busy()
    }

    /// Each list of diagnostics the server publishes for the file replaces the one before.
    pub fn diagnostics(&self) -> Receiver<Vec<Diagnostic>> {
        self.diagnostics.clone()
    }

    /// Gives the server the editor's text, if it changed since the last time.
    pub fn sync(&self, text: &str) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.text == text {
            return;
        }
        state.version += 1;
        state.text = text.to_string();
        // The whole text: every server takes it, and files here are small enough.
        self.client.shared.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": self.uri, "version": state.version },
                "contentChanges": [{ "text": state.text }]
            }),
        );
    }

    /// The file was saved: some servers check the project then (rust-analyzer runs `cargo check`).
    pub fn saved(&self, text: &str) {
        self.sync(text);
        self.client.shared.notify("textDocument/didSave", json!({ "textDocument": { "uri": self.uri } }));
    }

    fn position_params(&self, position: Position) -> Value {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let position = Lines::new(&state.text).to_server(position, self.shared.encoding);
        json!({ "textDocument": { "uri": self.uri }, "position": position })
    }

    /// What the server says about the symbol at `position`.
    pub fn hover(&self, position: Position) -> impl Future<Output = Result<Option<Hover>, String>> + Send + 'static {
        let reply = self.client.shared.request("textDocument/hover", self.position_params(position));
        let shared = self.shared.clone();
        async move {
            let value = reply.recv().await.map_err(|_| "le serveur s’est arrêté".to_string())??;
            let Ok(Some(mut hover)) = serde_json::from_value::<Option<Hover>>(value) else { return Ok(None) };
            if let Some(range) = hover.range {
                let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                hover.range = Some(Lines::new(&state.text).range_to_editor(range, shared.encoding));
            }
            Ok(Some(hover))
        }
    }

    /// Where the symbol at `position` is defined. Blocks on reading the target files when the
    /// columns need converting: await it off the main thread.
    pub fn definition(
        &self,
        position: Position,
    ) -> impl Future<Output = Result<Vec<LocationLink>, String>> + Send + 'static {
        let reply = self.client.shared.request("textDocument/definition", self.position_params(position));
        let shared = self.shared.clone();
        let path = self.path.clone();
        let client = Arc::downgrade(&self.client);
        async move {
            let value = reply.recv().await.map_err(|_| "le serveur s’est arrêté".to_string())??;
            let links: Vec<LocationLink> = match serde_json::from_value::<Option<GotoDefinitionResponse>>(value) {
                Ok(Some(GotoDefinitionResponse::Scalar(location))) => vec![link(location)],
                Ok(Some(GotoDefinitionResponse::Array(locations))) => locations.into_iter().map(link).collect(),
                Ok(Some(GotoDefinitionResponse::Link(links))) => links,
                _ => Vec::new(),
            };
            let encoding = shared.encoding;
            let mut texts: HashMap<PathBuf, Option<String>> = HashMap::new();
            let links = links
                .into_iter()
                .map(|mut link| {
                    if let Some(range) = link.origin_selection_range {
                        let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                        link.origin_selection_range = Some(Lines::new(&state.text).range_to_editor(range, encoding));
                    }
                    let Some(target) = uri_to_path(link.target_uri.as_str()) else { return link };
                    let convert = |range: Range, text: &str| Lines::new(text).range_to_editor(range, encoding);
                    if target == path {
                        let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                        link.target_range = convert(link.target_range, &state.text);
                        link.target_selection_range = convert(link.target_selection_range, &state.text);
                    } else {
                        let text = texts
                            .entry(target.clone())
                            .or_insert_with(|| {
                                (encoding == text::Encoding::Utf16)
                                    .then(|| std::fs::read_to_string(&target).ok())
                                    .flatten()
                            })
                            .as_deref();
                        if let Some(text) = text {
                            link.target_range = convert(link.target_range, text);
                            link.target_selection_range = convert(link.target_selection_range, text);
                        }
                        ADOPTED.lock().unwrap_or_else(|e| e.into_inner()).insert(target, client.clone());
                    }
                    link
                })
                .collect();
            Ok(links)
        }
    }
}

fn link(location: lsp_types::Location) -> LocationLink {
    LocationLink {
        origin_selection_range: None,
        target_uri: location.uri,
        target_range: location.range,
        target_selection_range: location.range,
    }
}

impl Drop for Document {
    fn drop(&mut self) {
        let shared = &self.client.shared;
        let mut documents = shared.documents.lock().unwrap_or_else(|e| e.into_inner());
        // Another editor may have opened the same file since: its entry stays.
        if documents.get(&self.path).is_some_and(|d| d.as_ptr() == Arc::as_ptr(&self.shared)) {
            documents.remove(&self.path);
        }
        drop(documents);
        shared.notify("textDocument/didClose", json!({ "textDocument": { "uri": self.uri } }));
    }
}

#[cfg(test)]
mod tests;
