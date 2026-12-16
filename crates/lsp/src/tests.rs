//! The client against a stand-in server, over pipes: the handshake, the document's life, the
//! server's own requests, and the columns converted both ways (the stand-in counts in UTF-16).

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};

use serde_json::{Value, json};

use super::*;

/// Runs a future to its end on this thread.
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
        std::thread::park_timeout(std::time::Duration::from_millis(50));
    }
}

fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn write_message(writer: &mut impl Write, message: Value) {
    let body = message.to_string();
    write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    writer.flush().unwrap();
}

/// A server that counts columns in UTF-16 and reports, on `seen`, every message it gets.
fn stand_in(reader: impl Read, mut writer: impl Write, seen: mpsc::Sender<Value>) {
    let mut reader = BufReader::new(reader);
    while let Some(message) = read_message(&mut reader) {
        let method = message["method"].as_str().unwrap_or_default().to_string();
        let id = message.get("id").cloned();
        let uri = message["params"]["textDocument"]["uri"].clone();
        match (method.as_str(), id) {
            ("initialize", Some(id)) => write_message(
                &mut writer,
                json!({ "jsonrpc": "2.0", "id": id, "result": { "capabilities": {
                    "positionEncoding": "utf-16", "hoverProvider": true, "definitionProvider": {}
                }}}),
            ),
            ("textDocument/didOpen", None) => {
                // Its own request first: the client must answer it.
                write_message(
                    &mut writer,
                    json!({ "jsonrpc": "2.0", "id": "cfg", "method": "workspace/configuration",
                            "params": { "items": [{}, {}] } }),
                );
                write_message(
                    &mut writer,
                    json!({ "jsonrpc": "2.0", "method": "$/progress",
                            "params": { "token": 7, "value": { "kind": "begin", "title": "Indexing" } } }),
                );
                // `bad` sits after "😀": column 7 in UTF-16, 6 in characters.
                write_message(
                    &mut writer,
                    json!({ "jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {
                        "uri": uri, "diagnostics": [
                            { "range": { "start": { "line": 1, "character": 7 }, "end": { "line": 1, "character": 10 } },
                              "severity": 1, "message": "unknown `bad`" },
                            { "range": { "start": { "line": 0, "character": 3 }, "end": { "line": 0, "character": 7 } },
                              "severity": 2, "message": "unused" }
                        ]
                    }}),
                );
            }
            ("textDocument/hover", Some(id)) => write_message(
                &mut writer,
                json!({ "jsonrpc": "2.0", "id": id, "result": {
                    "contents": { "kind": "markdown", "value": "**bad**: i32" },
                    "range": { "start": { "line": 1, "character": 7 }, "end": { "line": 1, "character": 10 } }
                }}),
            ),
            ("textDocument/definition", Some(id)) => write_message(
                &mut writer,
                json!({ "jsonrpc": "2.0", "id": id, "result": [
                    { "uri": uri, "range": { "start": { "line": 1, "character": 7 }, "end": { "line": 1, "character": 10 } } }
                ]}),
            ),
            ("textDocument/didClose", None) => {
                write_message(
                    &mut writer,
                    json!({ "jsonrpc": "2.0", "method": "$/progress",
                            "params": { "token": 7, "value": { "kind": "end" } } }),
                );
            }
            ("shutdown", Some(id)) => write_message(&mut writer, json!({ "jsonrpc": "2.0", "id": id, "result": null })),
            ("exit", None) => return,
            (_, Some(id)) if method.is_empty() => {
                let _ = seen.send(json!({ "answer": id, "result": message["result"] }));
                continue;
            }
            _ => {}
        }
        let _ = seen.send(message);
    }
}

fn next(seen: &mpsc::Receiver<Value>, what: impl Fn(&Value) -> bool) -> Value {
    loop {
        let message = seen.recv_timeout(std::time::Duration::from_secs(5)).expect("the stand-in got it");
        if what(&message) {
            return message;
        }
    }
}

#[test]
fn speaks_with_a_server_in_utf16() {
    let (client_reads, server_writes) = std::io::pipe().unwrap();
    let (server_reads, client_writes) = std::io::pipe().unwrap();
    let (seen_tx, seen) = mpsc::channel();
    std::thread::spawn(move || stand_in(server_reads, server_writes, seen_tx));

    let root = std::env::temp_dir();
    let client =
        Client::connect("stand-in", &root, json!({ "a": 1 }), Box::new(client_reads), Box::new(client_writes)).unwrap();
    assert!(client.hover && client.definition);
    assert_eq!(client.encoding, text::Encoding::Utf16);
    let client = Arc::new(client);
    let initialized = next(&seen, |m| m["method"] == "initialized" || m["method"] == "initialize");
    assert_eq!(initialized["params"]["capabilities"]["general"]["positionEncodings"][0], "utf-32");
    assert_eq!(initialized["params"]["initializationOptions"], json!({ "a": 1 }));

    let path = root.join("capitaine lsp test.rs");
    let document = Document::attach(client.clone(), path.clone(), "rust", "fn main() {}\nlet 😀 bad;\n".into());
    let opened = next(&seen, |m| m["method"] == "textDocument/didOpen");
    assert_eq!(opened["params"]["textDocument"]["uri"], path_to_uri(&path));

    // The server's request got an answer, one value per item.
    let answer = next(&seen, |m| m.get("answer").is_some());
    assert_eq!(answer, json!({ "answer": "cfg", "result": [null, null] }));

    // Diagnostics in the order of the text, columns in characters.
    let diagnostics = block_on(document.diagnostics().recv()).unwrap();
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].message, "unused");
    assert_eq!(diagnostics[1].range, Range::new(Position::new(1, 6), Position::new(1, 9)));
    assert_eq!(document.busy().as_deref(), Some("Indexing"));

    // The editor's column 7 (inside `bad`) is the server's 8.
    let hover = block_on(document.hover(Position::new(1, 7))).unwrap().unwrap();
    let asked = next(&seen, |m| m["method"] == "textDocument/hover");
    assert_eq!(asked["params"]["position"], json!({ "line": 1, "character": 8 }));
    assert_eq!(hover.range, Some(Range::new(Position::new(1, 6), Position::new(1, 9))));

    let links = block_on(document.definition(Position::new(1, 7))).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target_selection_range, Range::new(Position::new(1, 6), Position::new(1, 9)));

    // Only a real change is sent, with the next version.
    document.sync("fn main() {}\nlet 😀 bad;\n");
    document.sync("fn main() {}\n");
    let changed = next(&seen, |m| m["method"] == "textDocument/didChange");
    assert_eq!(changed["params"]["textDocument"]["version"], 1);
    assert_eq!(changed["params"]["contentChanges"][0]["text"], "fn main() {}\n");

    drop(document);
    next(&seen, |m| m["method"] == "textDocument/didClose");
    assert!(client.shared.documents.lock().unwrap().is_empty());
    drop(client);
    next(&seen, |m| m["method"] == "shutdown");
}
