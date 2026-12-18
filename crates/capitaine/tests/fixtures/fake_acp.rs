//! Stand-in for an agent speaking the Agent Client Protocol (`gemini --acp`, `codex-acp`), for the
//! end-to-end test: JSON-RPC 2.0, one message per line. It answers `initialize`, opens and loads a
//! session (with two modes), and plays a turn per prompt: thinking, a plan and an answer; for
//! "Lance les tests", a command that asks for permission first.
//!
//! The chat starts it through `CAPITAINE_GEMINI_BIN` or `CAPITAINE_CODEX_BIN`.
//!
//! `FAKE_ACP_SCRIPT=<file.json>` plays scripted turns first (the README's demo, see
//! `readme_shots.rs`): `{"acp": [{"match": "<part of the prompt>", "steps": [...]}]}`, each step one
//! of `{"think": text}`, `{"say": text}`, `{"tool": {ACP tool call fields}}` (completed unless it
//! says otherwise), `{"plan": [[content, status], ...]}`, `{"ask": {ACP tool call fields}}` (a
//! permission request: the turn waits on it), `{"hold": true}` (the turn keeps going) and
//! `{"wait": ms}`. Relative paths in diffs and locations are taken from the folder it runs in.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

const SESSION: &str = "fake-acp-session-1";

fn send(message: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

fn update(update: Value) {
    send(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": SESSION, "update": update}}));
}

fn say(kind: &str, text: &str) {
    update(json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}));
}

fn reply(id: &Value, result: Value) {
    send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

fn modes() -> Value {
    json!({"currentModeId": "default", "availableModes": [
        {"id": "default", "name": "Demander"},
        {"id": "yolo", "name": "Tout accepter"},
    ]})
}

/// The script's turn for `text`, if there's one.
fn scripted(text: &str) -> Option<Vec<Value>> {
    let script: Value =
        serde_json::from_str(&std::fs::read_to_string(std::env::var_os("FAKE_ACP_SCRIPT")?).ok()?).ok()?;
    let turn = script["acp"].as_array()?.iter().find(|t| t["match"].as_str().is_some_and(|m| text.contains(m)))?;
    turn["steps"].as_array().cloned()
}

/// A tool call's paths made absolute, from the folder the agent runs in.
fn with_paths(mut call: Value) -> Value {
    let cwd = std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned();
    let absolute = |v: &mut Value| {
        if let Some(path) = v["path"].as_str().filter(|p| !p.starts_with('/')) {
            v["path"] = json!(format!("{cwd}/{path}"));
        }
    };
    for list in ["content", "locations"] {
        if let Some(items) = call[list].as_array_mut() {
            items.iter_mut().for_each(absolute);
        }
    }
    call
}

/// Plays a scripted turn; false when it holds the turn open (no answer to the prompt yet).
fn play(steps: &[Value], lines: &mut impl Iterator<Item = std::io::Result<String>>, next_id: &mut u64) -> bool {
    for (i, step) in steps.iter().enumerate() {
        if let Some(text) = step["think"].as_str() {
            say("agent_thought_chunk", text);
        } else if let Some(text) = step["say"].as_str() {
            say("agent_message_chunk", text);
        } else if step["tool"].is_object() {
            let mut call = with_paths(step["tool"].clone());
            call["sessionUpdate"] = json!("tool_call");
            if call["toolCallId"].is_null() {
                call["toolCallId"] = json!(format!("s{i}"));
            }
            if call["status"].is_null() {
                call["status"] = json!("completed");
            }
            update(call);
        } else if let Some(entries) = step["plan"].as_array() {
            let entries: Vec<Value> =
                entries.iter().map(|e| json!({"content": e[0], "priority": "medium", "status": e[1]})).collect();
            update(json!({"sessionUpdate": "plan", "entries": entries}));
        } else if step["ask"].is_object() {
            let mut call = with_paths(step["ask"].clone());
            if call["toolCallId"].is_null() {
                call["toolCallId"] = json!(format!("s{i}"));
            }
            let mut shown = call.clone();
            shown["sessionUpdate"] = json!("tool_call");
            shown["status"] = json!("pending");
            update(shown);
            *next_id += 1;
            let options = json!([
                {"optionId": "once", "name": "Autoriser", "kind": "allow_once"},
                {"optionId": "always", "name": "Toujours", "kind": "allow_always"},
                {"optionId": "no", "name": "Refuser", "kind": "reject_once"},
            ]);
            send(
                json!({"jsonrpc": "2.0", "id": *next_id, "method": "session/request_permission", "params": {"sessionId": SESSION, "toolCall": call, "options": options}}),
            );
            for line in lines.by_ref() {
                let Ok(answer) = serde_json::from_str::<Value>(&line.unwrap_or_default()) else { continue };
                if answer["id"] == *next_id {
                    break;
                }
            }
        } else if step["hold"] == true {
            return false;
        } else if let Some(wait) = step["wait"].as_u64() {
            std::thread::sleep(std::time::Duration::from_millis(wait));
        }
    }
    true
}

fn main() {
    // A line of noise before speaking, as some agents log on stdout: the chat must skip it.
    // `FAKE_ACP_SCREEN=<file>`: what it shows when run by hand in a terminal (the README's demo).
    match std::env::var_os("FAKE_ACP_SCREEN").and_then(|p| std::fs::read_to_string(p).ok()) {
        Some(screen) => print!("{}", screen.replace('\n', "\r\n")),
        None => println!("fake-acp prêt"),
    }
    let mut lines = std::io::stdin().lock().lines();
    let mut next_id = 1000u64;
    while let Some(Ok(line)) = lines.next() {
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let id = message["id"].clone();
        match message["method"].as_str().unwrap_or_default() {
            "initialize" => reply(
                &id,
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": {"loadSession": true, "promptCapabilities": {"image": false}},
                    "authMethods": [],
                }),
            ),
            "session/new" => reply(&id, json!({"sessionId": SESSION, "modes": modes()})),
            "session/load" => {
                update(
                    json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "Question d’hier"}}),
                );
                say("agent_message_chunk", "Réponse d’hier");
                reply(&id, json!({"modes": modes()}));
            }
            "session/set_mode" => {
                update(json!({"sessionUpdate": "current_mode_update", "currentModeId": message["params"]["modeId"]}));
                reply(&id, json!({}));
            }
            "session/prompt" => {
                let text: String = message["params"]["prompt"]
                    .as_array()
                    .map(|blocks| blocks.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"))
                    .unwrap_or_default();
                if let Some(steps) = scripted(&text) {
                    if play(&steps, &mut lines, &mut next_id) {
                        reply(&id, json!({"stopReason": "end_turn"}));
                    }
                    continue;
                }
                say("agent_thought_chunk", "Je regarde la demande.");
                if text.contains("Lance les tests") {
                    update(
                        json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "cargo test", "kind": "execute", "status": "pending", "rawInput": {"command": "cargo test"}}),
                    );
                    next_id += 1;
                    let ask = next_id;
                    let call = json!({"toolCallId": "t1", "title": "cargo test", "kind": "execute"});
                    let options = json!([
                        {"optionId": "once", "name": "Autoriser", "kind": "allow_once"},
                        {"optionId": "always", "name": "Toujours", "kind": "allow_always"},
                        {"optionId": "no", "name": "Refuser", "kind": "reject_once"},
                    ]);
                    send(
                        json!({"jsonrpc": "2.0", "id": ask, "method": "session/request_permission", "params": {"sessionId": SESSION, "toolCall": call, "options": options}}),
                    );
                    // Waits for the answer; a cancel ends the turn.
                    let mut allowed = None;
                    let mut cancelled = false;
                    while let Some(Ok(line)) = lines.next() {
                        let Ok(answer) = serde_json::from_str::<Value>(&line) else { continue };
                        if answer["method"] == "session/cancel" {
                            cancelled = true;
                            continue;
                        }
                        if answer["id"] == ask {
                            let outcome = &answer["result"]["outcome"];
                            allowed = Some(outcome["outcome"] == "selected" && outcome["optionId"] != "no");
                            break;
                        }
                    }
                    if cancelled || allowed.is_none() {
                        update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed"}));
                        reply(&id, json!({"stopReason": "cancelled"}));
                        continue;
                    }
                    if allowed == Some(true) {
                        update(
                            json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "test result: ok. 42 passed"}}]}),
                        );
                        say("agent_message_chunk", "Les 42 tests passent.");
                    } else {
                        update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed"}));
                        say("agent_message_chunk", "D’accord, je ne lance rien.");
                    }
                } else {
                    let entries = json!([{"content": "Lire la demande", "priority": "high", "status": "completed"}]);
                    update(json!({"sessionUpdate": "plan", "entries": entries}));
                    say("agent_message_chunk", "Réponse à : ");
                    say("agent_message_chunk", &text);
                }
                update(json!({"sessionUpdate": "usage_update", "used": 1200, "size": 100000}));
                reply(&id, json!({"stopReason": "end_turn"}));
            }
            "session/cancel" => {}
            _ if !id.is_null() => {
                send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}}))
            }
            _ => {}
        }
    }
}
