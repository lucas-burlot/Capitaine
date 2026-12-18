//! Stand-in for `claude -p --input-format stream-json …`, for the end-to-end test and the
//! screenshots: answers `initialize` and `set_model`, and plays back the frames Claude Code 2.1
//! sends for `/context`, `/help`, `/clear`, a plain message, a turn of tool calls, a permission
//! prompt and a long task (recorded from the real CLI, trimmed to the fields the chat reads).
//!
//! The chat starts it through `CAPITAINE_CLAUDE_BIN`. `FAKE_CLAUDE_SLOW_MS` sets how long the last
//! command of "Cherche le bug" runs (2500 ms by default).
//!
//! `FAKE_CLAUDE_SCRIPT=<file.json>` plays scripted turns first (the README's demo, see
//! `readme_shots.rs`): `{"claude": [{"match": "<part of the message>", "steps": [...]}]}`, each step
//! one of `{"think": text}`, `{"say": text}`, `{"tool": name, "input": {...}, "result": text}`,
//! `{"todos": [[content, status], ...]}`, `{"ask": name, "input": {...}, "rule": "cargo test:*"}`
//! (a permission prompt: the turn waits on it), `{"question": text, "options": [label, ...]}`,
//! `{"hold": true}` (the turn keeps working) and `{"wait": ms}`. Relative `file_path`s are
//! taken from the folder it runs in.

use std::io::{BufRead, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const MODELS: [(&str, &str, &str); 4] = [
    ("default", "claude-opus-5-5", "Default (recommended)"),
    ("opus", "claude-opus-5-5", "Opus 5.5"),
    ("sonnet", "claude-sonnet-5-5", "Sonnet 5.5"),
    ("haiku", "claude-haiku-5-5", "Haiku 5.5"),
];

fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// What a turn waits on before it can end.
enum Waiting {
    /// "Lance les tests": the answer to its permission prompt.
    Permission { request_id: String, tool_id: String },
    /// "Tâche longue": an interrupt, or 30 s.
    Interrupt { until: Instant },
    /// A scripted turn that keeps working, or asks: nothing more comes until it's stopped.
    Held,
}

struct Claude {
    model: &'static str,
    session_id: String,
    waiting: Option<Waiting>,
}

impl Claude {
    fn send(&self, mut frame: Value) {
        frame["session_id"] = json!(self.session_id);
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{frame}");
        let _ = out.flush();
    }

    fn state(&self, value: &str) {
        self.send(json!({"type": "system", "subtype": "session_state_changed", "state": value}));
    }

    fn init(&self) {
        self.send(json!({"type": "system", "subtype": "init", "model": self.model, "permissionMode": "default"}));
    }

    fn say(&self, text: &str) {
        self.send(json!({"type": "assistant", "parent_tool_use_id": null, "message": {"id": format!("msg_{}", id()), "model": self.model, "role": "assistant", "content": [{"type": "text", "text": text}]}}));
    }

    fn synthetic(&self, text: &str) {
        self.send(json!({"type": "assistant", "message": {"id": id(), "model": "<synthetic>", "role": "assistant", "content": [{"type": "text", "text": text}]}}));
    }

    fn result(&self, turns: u32, duration_ms: u64) {
        self.send(json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": turns, "duration_ms": duration_ms, "total_cost_usd": 0}));
    }

    /// The user's message, as Claude echoes it back.
    fn replay(&self, message: &Value) {
        self.send(json!({"type": "user", "uuid": message["uuid"], "isReplay": true, "parent_tool_use_id": null, "message": message["message"]}));
    }

    fn command_echo(&self, uuid: &Value, name: &str) {
        let content = format!(
            "<command-name>/{name}</command-name>\n            <command-message>{name}</command-message>\n            <command-args></command-args>"
        );
        self.send(json!({"type": "user", "uuid": uuid, "isReplay": true, "parent_tool_use_id": null, "message": {"role": "user", "content": content}}));
    }

    fn call(&self, name: &str, input: Value) -> String {
        let tool_id = format!("toolu_{}", id());
        self.send(json!({"type": "assistant", "parent_tool_use_id": null, "message": {"id": format!("msg_{}", id()), "model": self.model, "role": "assistant", "content": [{"type": "tool_use", "id": tool_id, "name": name, "input": input}]}}));
        tool_id
    }

    fn tool_result(&self, tool_id: &str, content: &str, is_error: bool) {
        self.send(json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": tool_id, "content": content, "is_error": is_error}]}}));
    }

    fn control(&mut self, message: &Value) {
        let request_id = message["request_id"].clone();
        let request = &message["request"];
        let reply = |this: &Self, response: Value| {
            this.send(json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": response}}))
        };
        match request["subtype"].as_str().unwrap_or_default() {
            "interrupt" => {
                if matches!(self.waiting, Some(Waiting::Interrupt { .. })) {
                    self.end_long_turn(true);
                }
                reply(self, json!({}));
            }
            "initialize" => {
                let models: Vec<Value> = MODELS.iter().map(|(value, _, name)| json!({"value": value, "displayName": name, "description": "", "supportedEffortLevels": ["low", "high"]})).collect();
                reply(
                    self,
                    json!({
                        "commands": [
                            {"name": "clear", "description": "Start a new conversation", "argumentHint": ""},
                            {"name": "context", "description": "Show context usage", "argumentHint": ""},
                            {"name": "model", "description": "Set the AI model", "argumentHint": "[model]"}
                        ],
                        "models": models,
                        "account": {"tokenSource": "claude.ai"},
                        "capabilities": []
                    }),
                );
            }
            "set_model" => {
                let wanted = request["model"].as_str().unwrap_or_default();
                match MODELS.iter().find(|(value, _, _)| *value == wanted) {
                    Some((_, model, _)) => {
                        self.model = model;
                        reply(self, json!({"model": model}));
                    }
                    None => self.send(json!({"type": "control_response", "response": {"subtype": "error", "request_id": request_id, "error": format!("Model '{wanted}' not found")}})),
                }
            }
            _ => reply(self, json!({})),
        }
    }

    fn user(&mut self, message: &Value) {
        let text: String = message["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "text")
            .map(|b| b["text"].as_str().unwrap_or_default())
            .collect::<String>()
            .trim()
            .to_string();
        self.state("running");
        self.init();
        match text.as_str() {
            "/context" => {
                self.synthetic("## Context Usage\n\n**Tokens:** 14.9k / 1m (1%)\n\n| Category | Tokens |\n|----------|--------|\n| System prompt | 2.7k |\n| Messages | 8 |");
                self.command_echo(&message["uuid"], "context");
                self.result(0, 557);
            }
            "/help" => {
                self.synthetic("/help isn't available in this environment.");
                self.result(0, 14);
            }
            "/clear" => {
                self.send(
                    json!({"type": "conversation_reset", "trigger": "clear", "user_message_uuid": message["uuid"]}),
                );
                self.session_id = id();
                self.init();
                self.command_echo(&message["uuid"], "clear");
                self.result(0, 20);
            }
            _ if self.scripted(message, &text) => return,
            "Cherche le bug" => return self.tool_turn(message),
            "Lance les tests" => return self.permission_turn(message),
            "Tâche longue" => {
                self.replay(message);
                self.say("Je commence une longue tâche.");
                self.waiting = Some(Waiting::Interrupt { until: Instant::now() + Duration::from_secs(30) });
                return;
            }
            _ => {
                self.replay(message);
                let message_id = format!("msg_{}", id());
                let answer = format!("Réponse à : {text}");
                let event = |this: &Self, event: Value| {
                    this.send(json!({"type": "stream_event", "parent_tool_use_id": null, "event": event}))
                };
                event(self, json!({"type": "message_start", "message": {"id": message_id}}));
                event(
                    self,
                    json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                );
                for (i, word) in answer.split(' ').enumerate() {
                    let word = if i == 0 { word.to_string() } else { format!(" {word}") };
                    event(
                        self,
                        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": word}}),
                    );
                }
                self.send(json!({"type": "assistant", "parent_tool_use_id": null, "message": {"id": message_id, "model": self.model, "role": "assistant", "content": [{"type": "text", "text": answer}], "usage": {"input_tokens": 9000, "output_tokens": 20}}}));
                event(self, json!({"type": "content_block_stop", "index": 0}));
                event(self, json!({"type": "message_stop"}));
                self.result(1, 2300);
            }
        }
        self.state("idle");
    }

    /// Plays the script's turn for `text`, if it has one.
    fn scripted(&mut self, message: &Value, text: &str) -> bool {
        let Some(path) = std::env::var_os("FAKE_CLAUDE_SCRIPT") else { return false };
        let Some(script) = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return false;
        };
        let Some(turn) = script["claude"]
            .as_array()
            .and_then(|turns| turns.iter().find(|t| t["match"].as_str().is_some_and(|m| text.contains(m))).cloned())
        else {
            return false;
        };
        let cwd = std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned();
        let absolute = |mut input: Value| {
            if let Some(path) = input["file_path"].as_str().filter(|p| !p.starts_with('/')) {
                input["file_path"] = json!(format!("{cwd}/{path}"));
            }
            input
        };
        self.replay(message);
        for step in turn["steps"].as_array().cloned().unwrap_or_default() {
            if let Some(text) = step["think"].as_str() {
                self.send(json!({"type": "assistant", "parent_tool_use_id": null, "message": {"id": format!("msg_{}", id()), "model": self.model, "role": "assistant", "content": [{"type": "thinking", "thinking": text}]}}));
            } else if let Some(text) = step["say"].as_str() {
                self.say(text);
            } else if let Some(name) = step["tool"].as_str() {
                let tool = self.call(name, absolute(step["input"].clone()));
                self.tool_result(&tool, step["result"].as_str().unwrap_or("ok"), false);
            } else if let Some(todos) = step["todos"].as_array() {
                let todos: Vec<Value> =
                    todos.iter().map(|t| json!({"content": t[0], "status": t[1], "activeForm": t[0]})).collect();
                let tool = self.call("TodoWrite", json!({"todos": todos}));
                self.tool_result(&tool, "Todos have been modified successfully.", false);
            } else if let Some(name) = step["ask"].as_str() {
                let input = absolute(step["input"].clone());
                let tool_id = self.call(name, input.clone());
                let rule = step["rule"].as_str().unwrap_or_default();
                self.state("requires_action");
                self.send(json!({"type": "control_request", "request_id": id(), "request": {
                    "subtype": "can_use_tool", "tool_name": name, "input": input, "tool_use_id": tool_id,
                    "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": name, "ruleContent": rule}], "behavior": "allow", "destination": "localSettings"}]
                }}));
                self.waiting = Some(Waiting::Held);
                return true;
            } else if let Some(question) = step["question"].as_str() {
                let options: Vec<Value> = step["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|o| json!({"label": o, "description": ""}))
                    .collect();
                let input = json!({"questions": [{"question": question, "header": "Question", "options": options, "multiSelect": false}]});
                let tool_id = self.call("AskUserQuestion", input.clone());
                self.state("requires_action");
                self.send(json!({"type": "control_request", "request_id": id(), "request": {
                    "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": input, "tool_use_id": tool_id
                }}));
                self.waiting = Some(Waiting::Held);
                return true;
            } else if step["hold"] == true {
                self.waiting = Some(Waiting::Held);
                return true;
            } else if let Some(wait) = step["wait"].as_u64() {
                std::thread::sleep(Duration::from_millis(wait));
            }
        }
        self.result(1, turn["duration_ms"].as_u64().unwrap_or(31_000));
        self.state("idle");
        true
    }

    /// A turn that asks before running a command; it goes on once answered.
    fn permission_turn(&mut self, message: &Value) {
        self.replay(message);
        self.say("Je lance la suite de tests.");
        let input = json!({"command": "npm test -- --coverage", "description": "Lance les tests"});
        let tool_id = self.call("Bash", input.clone());
        let request_id = id();
        self.state("requires_action");
        self.send(json!({
            "type": "control_request",
            "request_id": request_id,
            "request": {
                "subtype": "can_use_tool",
                "tool_name": "Bash",
                "input": input,
                "tool_use_id": tool_id,
                "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "npm test:*"}], "behavior": "allow", "destination": "localSettings"}]
            }
        }));
        self.waiting = Some(Waiting::Permission { request_id, tool_id });
    }

    fn permission_answered(&mut self, tool_id: &str, answer: &Value) {
        self.state("running");
        let allowed = answer["behavior"] == "allow";
        let refusal = answer["message"].as_str().unwrap_or("refusé");
        self.tool_result(tool_id, if allowed { "42 tests, 0 échec" } else { refusal }, !allowed);
        self.say(if allowed { "Les **42 tests** passent." } else { "D’accord, je ne lance pas les tests." });
        self.result(1, 3100);
        self.state("idle");
    }

    fn end_long_turn(&mut self, interrupted: bool) {
        self.waiting = None;
        if interrupted {
            self.send(json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user", "content": [{"type": "text", "text": "[Request interrupted by user]"}]}}));
        }
        self.result(1, 4200);
        self.state("idle");
    }

    /// A turn that reads, searches, runs and edits between two answers; its last command takes a while.
    fn tool_turn(&mut self, message: &Value) {
        let cwd = std::env::current_dir().unwrap_or_default();
        let cwd = cwd.to_string_lossy();
        self.replay(message);
        self.say("Je regarde comment le chat gère les messages de Claude.");
        let steps = [
            ("Read", json!({"file_path": format!("{cwd}/src/chat/fold.rs")}), "1\tpub struct ChatFold {}"),
            ("Read", json!({"file_path": format!("{cwd}/src/chat/mod.rs")}), "1\tpub struct ChatView {}"),
            ("Grep", json!({"pattern": "conversation_reset", "path": format!("{cwd}/src")}), "src/chat/fold.rs"),
            ("Bash", json!({"command": "cargo check", "description": "Vérifie que ça compile"}), "ok"),
            ("Read", json!({"file_path": format!("{cwd}/src/chat/view.rs")}), "1\timpl ChatView {}"),
            (
                "Edit",
                json!({"file_path": format!("{cwd}/src/chat/fold.rs"), "old_string": "\"system\" =>", "new_string": "\"system\" | \"conversation_reset\" =>"}),
                "The file has been updated.",
            ),
        ];
        for (name, input, output) in steps {
            let tool = self.call(name, input);
            self.tool_result(&tool, output, false);
        }
        self.say("Le bug vient du message `conversation_reset`, que le chat ignorait : il vidait la conversation côté Claude mais pas à l’écran.");
        let build = self.call("Bash", json!({"command": "cargo build", "description": "Compile l’application"}));
        self.tool_result(&build, "Finished in 4.2s", false);
        let slow =
            self.call("Bash", json!({"command": "cargo test --features headless", "description": "Lance les tests"}));
        let wait = std::env::var("FAKE_CLAUDE_SLOW_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(2500);
        std::thread::sleep(Duration::from_millis(wait));
        self.tool_result(&slow, "test result: ok", false);
        // A real file of the folder, at its second line, so the chat can make its path a link to that place.
        let mut names: Vec<String> = std::fs::read_dir(&*cwd)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.') && !n.contains(' '))
            .collect();
        names.sort();
        let file = names
            .into_iter()
            .find(|n| std::fs::read_to_string(format!("{cwd}/{n}")).is_ok_and(|t| t.lines().count() > 2))
            .unwrap_or_else(|| "Cargo.toml".into());
        self.say(&format!("Corrigé : `/clear` vide maintenant le chat, et les tests passent. Voir `{file}:2`.\n\n```rust\nlet fixed: bool = true;\n```"));
        self.result(1, 48_000);
        self.state("idle");
    }
}

fn lines() -> Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

fn main() {
    let mut claude = Claude { model: MODELS[0].1, session_id: id(), waiting: None };
    let input = lines();
    loop {
        let line = match &claude.waiting {
            Some(Waiting::Interrupt { until }) => {
                match input.recv_timeout(until.saturating_duration_since(Instant::now())) {
                    Ok(line) => line,
                    Err(RecvTimeoutError::Timeout) => {
                        claude.end_long_turn(false);
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            _ => match input.recv() {
                Ok(line) => line,
                Err(_) => break,
            },
        };
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else { continue };
        match message["type"].as_str().unwrap_or_default() {
            "control_request" => claude.control(&message),
            "control_response" => {
                if let Some(Waiting::Permission { request_id, tool_id }) = &claude.waiting
                    && message["response"]["request_id"] == request_id.as_str()
                {
                    let tool_id = tool_id.clone();
                    claude.waiting = None;
                    claude.permission_answered(&tool_id, &message["response"]["response"]);
                }
            }
            "user" => claude.user(&message),
            _ => {}
        }
    }
}
