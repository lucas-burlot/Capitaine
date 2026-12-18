//! ACP's `session/update` notifications, folded into the same rows as Claude's frames. Tool calls
//! take the shapes the chat already draws: a command reads like `Bash`, a diff like `Edit` or
//! `Write`, a plan like `TodoWrite`. What a tool is comes from its ACP `kind`, never from the agent.

use super::*;
use serde_json::json;

/// What the fold keeps between ACP updates.
#[derive(Default)]
pub(super) struct AcpState {
    /// The text or thinking row the chunks go into while they stream.
    open: Option<String>,
    /// The user message being read back (`session/load`).
    user: Option<String>,
    /// Each tool call's fields so far: updates only carry what changed.
    tools: HashMap<String, Value>,
    /// The plan's row this turn (one row, updated in place).
    plan: Option<String>,
    counter: u64,
}

/// Row id of an ACP tool call (also what its permission request points to).
pub fn acp_tool_row(tool_call_id: &str) -> String {
    format!("acp-tool:{tool_call_id}")
}

impl ChatFold {
    /// One `session/update`. `replaying`: the agent reads a saved conversation back (`session/load`).
    pub fn apply_acp(&mut self, update: &Value, replaying: bool) -> Signals {
        let mut signals = Signals::default();
        let kind = s(&update["sessionUpdate"]).unwrap_or_default();
        if kind != "user_message_chunk" {
            self.acp.user = None;
        }
        match kind {
            "agent_message_chunk" => self.acp_chunk(&update["content"], false),
            "agent_thought_chunk" => self.acp_chunk(&update["content"], true),
            "user_message_chunk" if replaying => self.acp_user_chunk(&update["content"]),
            "tool_call" | "tool_call_update" => {
                self.close_acp_text();
                self.acp_tool(update, kind == "tool_call");
            }
            "plan" => {
                self.close_acp_text();
                self.acp_plan(&update["entries"]);
            }
            "plan_update" if update["plan"]["type"] == "items" => {
                self.close_acp_text();
                self.acp_plan(&update["plan"]["entries"]);
            }
            "available_commands_update" => {
                let commands = update["availableCommands"].as_array().cloned().unwrap_or_default();
                signals.commands = Some(
                    commands
                        .iter()
                        .map(|c| {
                            json!({
                                "name": c["name"],
                                "description": c["description"],
                                "argumentHint": c["input"]["hint"].as_str().unwrap_or_default(),
                            })
                        })
                        .collect(),
                );
            }
            "usage_update" => {
                signals.context_tokens = update["used"].as_u64();
                signals.context_window = update["size"].as_u64().filter(|s| *s > 0);
                if update["cost"]["currency"] == "USD" {
                    signals.cost_usd = update["cost"]["amount"].as_f64();
                }
            }
            "current_mode_update" => signals.permission_mode = s(&update["currentModeId"]).map(String::from),
            _ => {}
        }
        signals
    }

    /// The turn is over (`session/prompt` answered): what streamed settles, and a turn row closes it.
    pub fn end_acp_turn(&mut self, duration_ms: Option<u64>, outcome: Outcome, error: Option<String>) {
        self.close_acp_text();
        self.settle_streaming();
        self.acp.plan = None;
        self.acp.user = None;
        let id = format!("turn:acp-{}", self.next_local());
        self.push(id, None, ItemKind::Turn { duration_ms, cost_usd: None, outcome, error });
    }

    /// A message the agent took (ACP has no echo: it's taken when its prompt is sent).
    pub fn mark_sent(&mut self, uuid: &str) {
        if let Some(at) = self.index.get(&format!("user:{uuid}")).copied()
            && let ItemKind::User { state, .. } = &mut self.items[at].kind
            && *state == UserState::Queued
        {
            *state = UserState::Sent;
            self.touch(at);
        }
    }

    /// A tool call's name and input as the chat draws them, from what the agent sent so far.
    pub fn acp_tool_shape(&self, tool_call_id: &str) -> Option<(String, Map<String, Value>)> {
        self.acp.tools.get(tool_call_id).map(tool_shape)
    }

    fn acp_chunk(&mut self, content: &Value, thinking: bool) {
        let Some(text) = s(&content["text"]).filter(|_| content["type"] == "text") else { return };
        if let Some(id) = self.acp.open.clone()
            && let Some(at) = self.index.get(&id).copied()
        {
            match &mut self.items[at].kind {
                ItemKind::Text { text: t, streaming: true } if !thinking => {
                    t.push_str(text);
                    return self.touch(at);
                }
                ItemKind::Thinking { text: t, streaming: true } if thinking => {
                    t.push_str(text);
                    return self.touch(at);
                }
                _ => self.close_acp_text(),
            }
        }
        self.acp.counter += 1;
        let id = format!("acp-text:{}", self.acp.counter);
        let kind = if thinking {
            ItemKind::Thinking { text: text.into(), streaming: true }
        } else {
            ItemKind::Text { text: text.into(), streaming: true }
        };
        self.push(id.clone(), None, kind);
        self.acp.open = Some(id);
    }

    fn close_acp_text(&mut self) {
        let Some(id) = self.acp.open.take() else { return };
        let Some(at) = self.index.get(&id).copied() else { return };
        if let ItemKind::Text { streaming, .. } | ItemKind::Thinking { streaming, .. } = &mut self.items[at].kind
            && *streaming
        {
            *streaming = false;
            self.touch(at);
        }
    }

    fn acp_user_chunk(&mut self, content: &Value) {
        self.close_acp_text();
        let (text, image) = match s(&content["type"]).unwrap_or_default() {
            "text" => (s(&content["text"]).unwrap_or_default().to_string(), None),
            "image" => (
                String::new(),
                Some(ChatImage {
                    media_type: s(&content["mimeType"]).unwrap_or("image/png").into(),
                    data: s(&content["data"]).unwrap_or_default().into(),
                }),
            ),
            _ => return,
        };
        if let Some(id) = self.acp.user.clone()
            && let Some(at) = self.index.get(&id).copied()
            && let ItemKind::User { text: t, images, .. } = &mut self.items[at].kind
        {
            t.push_str(&text);
            images.extend(image);
            return self.touch(at);
        }
        self.acp.counter += 1;
        let id = format!("user:acp-{}", self.acp.counter);
        let images = image.into_iter().collect();
        self.push(id.clone(), None, ItemKind::User { text, images, uuid: None, state: UserState::Sent });
        self.acp.user = Some(id);
    }

    fn acp_tool(&mut self, update: &Value, first: bool) {
        let Some(call_id) = s(&update["toolCallId"]).map(String::from) else { return };
        let fields = self.acp.tools.entry(call_id.clone()).or_insert_with(|| json!({}));
        if first {
            *fields = json!({});
        }
        if let (Some(fields), Some(update)) = (fields.as_object_mut(), update.as_object()) {
            for (key, value) in update {
                if key != "sessionUpdate" && !value.is_null() {
                    fields.insert(key.clone(), value.clone());
                }
            }
        }
        let fields = fields.clone();
        let (name, input) = tool_shape(&fields);
        let result = match s(&fields["status"]).unwrap_or_default() {
            "completed" => Some(ToolResult { text: tool_output(&fields), is_error: false, images: 0 }),
            "failed" => Some(ToolResult { text: tool_output(&fields), is_error: true, images: 0 }),
            _ => None,
        };
        self.upsert(acp_tool_row(&call_id), None, ItemKind::Tool { name, input, streaming: false, result });
    }

    fn acp_plan(&mut self, entries: &Value) {
        let todos: Vec<Value> = entries
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .map(|e| json!({"content": e["content"], "status": e["status"], "activeForm": e["content"]}))
                    .collect()
            })
            .unwrap_or_default();
        let id = match self.acp.plan.clone() {
            Some(id) => id,
            None => {
                self.acp.counter += 1;
                let id = format!("acp-plan:{}", self.acp.counter);
                self.acp.plan = Some(id.clone());
                id
            }
        };
        let mut input = Map::new();
        input.insert("todos".into(), Value::Array(todos));
        let result = Some(ToolResult { text: String::new(), is_error: false, images: 0 });
        self.upsert(id, None, ItemKind::Tool { name: "TodoWrite".into(), input, streaming: false, result });
    }
}

/// A string field of an object, or None when absent or blank.
fn field<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| value[*k].as_str().filter(|v| !v.trim().is_empty()))
}

/// The name and input an ACP tool call is drawn with.
pub(crate) fn tool_shape(fields: &Value) -> (String, Map<String, Value>) {
    let raw = &fields["rawInput"];
    let title = field(fields, &["title"]).unwrap_or_default().to_string();
    let path = fields["locations"]
        .as_array()
        .and_then(|l| l.iter().find_map(|l| l["path"].as_str()))
        .or_else(|| field(raw, &["file_path", "absolute_path", "path", "filePath"]))
        .map(String::from);
    let diffs: Vec<&Value> =
        fields["content"].as_array().map(|c| c.iter().filter(|c| c["type"] == "diff").collect()).unwrap_or_default();
    let mut input = Map::new();
    let mut put = |key: &str, value: Value| {
        input.insert(key.into(), value);
    };
    let name = match s(&fields["kind"]).unwrap_or_default() {
        "execute" => {
            let command = match &raw["command"] {
                Value::String(c) => c.clone(),
                Value::Array(words) => words.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
                _ => title.clone(),
            };
            put("command", command.into());
            "Bash"
        }
        "edit" if !diffs.is_empty() => {
            let text = |d: &Value, k: &str| d[k].as_str().unwrap_or_default().to_string();
            let first = diffs[0];
            put("file_path", text(first, "path").into());
            if diffs.len() > 1 {
                let edits: Vec<Value> = diffs
                    .iter()
                    .map(|d| json!({"old_string": text(d, "oldText"), "new_string": text(d, "newText")}))
                    .collect();
                put("edits", edits.into());
                "MultiEdit"
            } else if first["oldText"].as_str().is_none_or(str::is_empty) {
                put("content", text(first, "newText").into());
                "Write"
            } else {
                put("old_string", text(first, "oldText").into());
                put("new_string", text(first, "newText").into());
                "Edit"
            }
        }
        "edit" if path.is_some() => {
            put("file_path", path.clone().unwrap_or_default().into());
            "Edit"
        }
        "read" if path.is_some() => {
            put("file_path", path.clone().unwrap_or_default().into());
            "Read"
        }
        "search" => {
            let pattern = field(raw, &["pattern", "query", "regex"]).map(String::from).unwrap_or(title.clone());
            put("pattern", pattern.into());
            if let Some(p) = &path {
                put("path", p.clone().into());
            }
            "Grep"
        }
        "fetch" => match (field(raw, &["url"]), field(raw, &["query"])) {
            (Some(url), _) => {
                put("url", url.into());
                "WebFetch"
            }
            (None, Some(query)) => {
                put("query", query.into());
                "WebSearch"
            }
            _ => {
                put("url", title.clone().into());
                "WebFetch"
            }
        },
        _ => {
            // Any other tool: its title says what it does, its input what it acts on.
            if let Some(p) = &path {
                put("path", p.clone().into());
            }
            if let Some(raw) = raw.as_object() {
                for (k, v) in raw {
                    input.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            let name = field(fields, &["title", "name"]).unwrap_or("Outil");
            return (name.to_string(), input);
        }
    };
    (name.to_string(), input)
}

/// What a finished tool call printed.
fn tool_output(fields: &Value) -> String {
    let text: Vec<&str> = fields["content"]
        .as_array()
        .map(|c| {
            c.iter()
                .filter(|c| c["type"] == "content" && c["content"]["type"] == "text")
                .filter_map(|c| c["content"]["text"].as_str())
                .collect()
        })
        .unwrap_or_default();
    if !text.is_empty() {
        return text.join("\n");
    }
    match &fields["rawOutput"] {
        Value::String(text) => text.clone(),
        Value::Object(o) => {
            let streams: Vec<&str> = ["stdout", "stderr", "output", "formatted_output", "content"]
                .iter()
                .filter_map(|k| o.get(*k).and_then(Value::as_str))
                .filter(|t| !t.trim().is_empty())
                .collect();
            streams.join("\n")
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(fold: &mut ChatFold, updates: &[Value]) {
        for update in updates {
            fold.apply_acp(update, false);
        }
    }

    #[test]
    fn chunks_stream_into_one_row_until_a_tool_runs() {
        let mut fold = ChatFold::default();
        apply(
            &mut fold,
            &[
                json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "Je "}}),
                json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "réfléchis"}}),
                json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Bon"}}),
                json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "jour"}}),
                json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "ls", "kind": "execute", "status": "pending", "rawInput": {"command": "ls -la"}}),
                json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "a.txt"}}]}),
                json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Fini"}}),
            ],
        );
        let kinds: Vec<&ItemKind> = fold.items.iter().map(|i| &i.kind).collect();
        assert!(matches!(kinds[0], ItemKind::Thinking { text, streaming: false } if text == "Je réfléchis"));
        assert!(matches!(kinds[1], ItemKind::Text { text, streaming: false } if text == "Bonjour"));
        match kinds[2] {
            ItemKind::Tool { name, input, result: Some(result), .. } => {
                assert_eq!(name, "Bash");
                assert_eq!(input["command"], "ls -la");
                assert_eq!(result.text, "a.txt");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(kinds[3], ItemKind::Text { text, streaming: true } if text == "Fini"));
        fold.end_acp_turn(Some(10), Outcome::Success, None);
        assert!(matches!(fold.items[3].kind, ItemKind::Text { streaming: false, .. }));
        assert!(matches!(fold.items[4].kind, ItemKind::Turn { outcome: Outcome::Success, .. }));
    }

    #[test]
    fn diffs_read_as_edits_and_writes() {
        let edit = json!({"kind": "edit", "title": "Edit", "content": [{"type": "diff", "path": "/p/a.rs", "oldText": "a", "newText": "b"}]});
        let (name, input) = tool_shape(&edit);
        assert_eq!((name.as_str(), input["old_string"].as_str()), ("Edit", Some("a")));
        let write = json!({"kind": "edit", "content": [{"type": "diff", "path": "/p/new.rs", "oldText": null, "newText": "x"}]});
        assert_eq!(tool_shape(&write).0, "Write");
        let other = json!({"kind": "think", "title": "Planifie", "rawInput": {"note": "n"}});
        let (name, input) = tool_shape(&other);
        assert_eq!((name.as_str(), input["note"].as_str()), ("Planifie", Some("n")));
    }

    #[test]
    fn plan_updates_one_row_and_replayed_users_show() {
        let mut fold = ChatFold::default();
        fold.apply_acp(
            &json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "salut"}}),
            true,
        );
        fold.apply_acp(
            &json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "salut"}}),
            false,
        );
        let entries = |status: &str| json!({"sessionUpdate": "plan", "entries": [{"content": "A", "priority": "high", "status": status}]});
        apply(&mut fold, &[entries("pending"), entries("completed")]);
        assert_eq!(fold.items.len(), 2);
        assert!(matches!(&fold.items[0].kind, ItemKind::User { text, state: UserState::Sent, .. } if text == "salut"));
        match &fold.items[1].kind {
            ItemKind::Tool { name, input, .. } => {
                assert_eq!(name, "TodoWrite");
                assert_eq!(input["todos"][0]["status"], "completed");
            }
            other => panic!("{other:?}"),
        }
    }
}
