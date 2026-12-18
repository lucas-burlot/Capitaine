//! Folds Claude Code's stream-json output (live, or transcript records read back) into the rows
//! the chat shows.
//!
//! Streaming: text and thinking arrive as deltas under `block:<message id>:<index>`; the matching
//! `assistant` frame (one per content block) then overwrites that row with the final content, so
//! nothing is drawn twice. Tool calls are keyed by their `tool_use` id and completed by the
//! `tool_result` in a later `user` frame. Rows from a subagent carry the id of the Task call that
//! started it (`parent_id`).

use std::collections::HashMap;

use serde_json::{Map, Value};

use ui::text::strip_ansi;

mod acp;
pub use acp::acp_tool_row;
pub(crate) use acp::tool_shape as acp_tool_shape_of;

#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub text: String,
    pub is_error: bool,
    pub images: usize,
}

/// An image a message carries, as Claude receives it (base64).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatImage {
    pub media_type: String,
    pub data: std::sync::Arc<str>,
}

impl ChatImage {
    /// The content block Claude reads.
    pub fn block(&self) -> Value {
        serde_json::json!({"type": "image", "source": {"type": "base64", "media_type": self.media_type, "data": &*self.data}})
    }

    fn from_block(block: &Value) -> Option<Self> {
        let source = &block["source"];
        if source["type"] != "base64" {
            return None;
        }
        Some(Self { media_type: s(&source["media_type"])?.to_string(), data: s(&source["data"])?.into() })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserState {
    Queued,
    Sent,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Error,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ItemKind {
    User { text: String, images: Vec<ChatImage>, uuid: Option<String>, state: UserState },
    Command { name: String, args: String, output: Option<String> },
    Text { text: String, streaming: bool },
    Thinking { text: String, streaming: bool },
    Tool { name: String, input: Map<String, Value>, streaming: bool, result: Option<ToolResult> },
    Notice { tone: Tone, text: String, markdown: bool, terminal_action: bool },
    Turn { duration_ms: Option<u64>, cost_usd: Option<f64>, outcome: Outcome, error: Option<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatItem {
    pub id: String,
    /// Task / Agent call this row belongs to (subagent), or None for the main conversation.
    pub parent_id: Option<String>,
    pub kind: ItemKind,
    /// Bumped on every change, so views can tell what to redraw.
    pub rev: u64,
}

/// Side effects of a batch the chat cares about (status, session id…).
#[derive(Default, Debug)]
pub struct Signals {
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    /// `running` / `requires_action` / `idle` (session state frames), or a turn's end.
    pub state: Option<String>,
    pub turn_ended: bool,
    /// The latest root assistant message's usage: what the context holds now.
    pub context_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub cost_usd: Option<f64>,
    /// Some(None): clears the activity line.
    pub activity: Option<Option<String>>,
    pub commands: Option<Vec<Value>>,
    pub auth_failed: bool,
    /// `/clear`: the conversation started over.
    pub reset: bool,
    pub cancelled_requests: Vec<String>,
    pub permission_requests: Vec<Value>,
}

#[derive(Default)]
pub struct ChatFold {
    pub items: Vec<ChatItem>,
    index: HashMap<String, usize>,
    /// Per scope and message: streamed rows waiting for their `assistant` frame.
    pending_blocks: HashMap<String, Vec<String>>,
    /// Message id currently streaming, per scope.
    streaming_message: HashMap<String, String>,
    /// `<scope>:<block index>` → row id, while a block streams.
    block_ids: HashMap<String, String>,
    /// Tool input JSON received so far, per tool call.
    partial_json: HashMap<String, String>,
    local_counter: u64,
    replay_seen: bool,
    /// What ACP updates carry over from one to the next.
    acp: acp::AcpState,
    rev: u64,
    /// Rows changed since the last `take_changed`.
    changed: bool,
}

fn s(value: &Value) -> Option<&str> {
    value.as_str()
}

impl ChatFold {
    pub fn apply(&mut self, messages: &[Value]) -> Signals {
        let mut signals = Signals::default();
        for message in messages {
            self.one(message, &mut signals);
        }
        signals
    }

    /// Bumped on every change to a row.
    pub fn revision(&self) -> u64 {
        self.rev
    }

    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Drops the row `id` and everything after it (the conversation went back to before it).
    pub fn truncate_from(&mut self, id: &str) -> bool {
        let Some(at) = self.index.get(id).copied() else { return false };
        self.items.truncate(at);
        self.pending_blocks.clear();
        self.streaming_message.clear();
        self.block_ids.clear();
        self.partial_json.clear();
        self.rev += 1;
        self.reindex();
        true
    }

    /// History read back goes before what streamed live.
    pub fn prepend(&mut self, mut earlier: Vec<ChatItem>) {
        let ids: std::collections::HashSet<String> = self.items.iter().map(|i| i.id.clone()).collect();
        earlier.retain(|item| !ids.contains(&item.id));
        earlier.append(&mut self.items);
        self.items = earlier;
        self.reindex();
    }

    fn reindex(&mut self) {
        self.index = self.items.iter().enumerate().map(|(i, item)| (item.id.clone(), i)).collect();
        self.changed = true;
    }

    fn next_local(&mut self) -> u64 {
        self.local_counter += 1;
        self.local_counter
    }

    /// A message the user just sent, shown before Claude takes it.
    pub fn add_user(&mut self, text: &str, images: Vec<ChatImage>, uuid: &str) {
        self.push(
            format!("user:{uuid}"),
            None,
            ItemKind::User { text: text.into(), images, uuid: Some(uuid.into()), state: UserState::Queued },
        );
    }

    pub fn add_notice(&mut self, tone: Tone, text: &str, markdown: bool) {
        let id = format!("notice:{}", self.next_local());
        self.push(id, None, ItemKind::Notice { tone, text: text.into(), markdown, terminal_action: false });
    }

    /// A command run from here rather than by Claude; returns its row id for the output.
    pub fn add_command(&mut self, name: &str, args: &str) -> String {
        let id = format!("command:local:{}", self.next_local());
        self.push(id.clone(), None, ItemKind::Command { name: name.into(), args: args.into(), output: None });
        id
    }

    pub fn set_command_output(&mut self, id: &str, text: &str) {
        if let Some(at) = self.index.get(id).copied()
            && let ItemKind::Command { output, .. } = &mut self.items[at].kind
        {
            *output = Some(text.into());
            self.touch(at);
        }
    }

    /// Queued messages Claude dropped (interrupt).
    pub fn cancel_queued(&mut self, uuids: &[String]) {
        for uuid in uuids {
            if let Some(at) = self.index.get(&format!("user:{uuid}")).copied()
                && let ItemKind::User { state, .. } = &mut self.items[at].kind
                && *state == UserState::Queued
            {
                *state = UserState::Cancelled;
                self.touch(at);
            }
        }
    }

    pub fn has_queued(&self) -> bool {
        self.items.iter().any(|i| matches!(i.kind, ItemKind::User { state: UserState::Queued, .. }))
    }

    /// Rows still streaming are settled (Claude stopped mid-turn).
    pub fn settle_streaming(&mut self) {
        for at in 0..self.items.len() {
            let streaming = match &mut self.items[at].kind {
                ItemKind::Text { streaming, .. }
                | ItemKind::Thinking { streaming, .. }
                | ItemKind::Tool { streaming, .. } => streaming,
                _ => continue,
            };
            if *streaming {
                *streaming = false;
                self.touch(at);
            }
        }
        self.pending_blocks.clear();
        self.streaming_message.clear();
    }

    fn one(&mut self, message: &Value, signals: &mut Signals) {
        let parent_id = s(&message["parent_tool_use_id"]).map(String::from);
        match s(&message["type"]).unwrap_or_default() {
            "stream_event" => self.stream_event(&message["event"], parent_id),
            "assistant" => self.assistant(message, parent_id, signals),
            "user" => self.user(message, parent_id),
            "attachment" => self.queued_prompt(message),
            "result" => self.result(message, parent_id.as_deref(), signals),
            "system" => self.system(message, signals),
            "conversation_reset" => self.reset(message, signals),
            "control_request" => {
                if message["request"]["subtype"] == "can_use_tool" {
                    signals.permission_requests.push(message.clone());
                }
            }
            "control_cancel_request" => {
                if let Some(id) = s(&message["request_id"]) {
                    signals.cancelled_requests.push(id.into());
                }
            }
            _ => {}
        }
    }

    fn stream_event(&mut self, event: &Value, parent_id: Option<String>) {
        let scope = parent_id.clone().unwrap_or_default();
        match s(&event["type"]).unwrap_or_default() {
            "message_start" => {
                if let Some(id) = s(&event["message"]["id"]) {
                    self.streaming_message.insert(scope, id.into());
                }
            }
            "content_block_start" => {
                let (Some(message_id), Some(index)) =
                    (self.streaming_message.get(&scope).cloned(), event["index"].as_u64())
                else {
                    return;
                };
                let block = &event["content_block"];
                let id = match s(&block["type"]).unwrap_or_default() {
                    "text" => {
                        let id = format!("block:{message_id}:{index}");
                        self.upsert(
                            id.clone(),
                            parent_id,
                            ItemKind::Text { text: s(&block["text"]).unwrap_or_default().into(), streaming: true },
                        );
                        id
                    }
                    "thinking" => {
                        let id = format!("block:{message_id}:{index}");
                        self.upsert(
                            id.clone(),
                            parent_id,
                            ItemKind::Thinking {
                                text: s(&block["thinking"]).unwrap_or_default().into(),
                                streaming: true,
                            },
                        );
                        id
                    }
                    "tool_use" => {
                        let Some(id) = s(&block["id"]).map(String::from) else { return };
                        let name = s(&block["name"]).unwrap_or("outil").to_string();
                        self.upsert(
                            id.clone(),
                            parent_id,
                            ItemKind::Tool { name, input: Map::new(), streaming: true, result: None },
                        );
                        self.partial_json.insert(id.clone(), String::new());
                        id
                    }
                    _ => return,
                };
                self.block_ids.insert(format!("{scope}:{index}"), id.clone());
                self.pending_blocks.entry(format!("{scope}|{message_id}")).or_default().push(id);
            }
            "content_block_delta" => {
                let Some(index) = event["index"].as_u64() else { return };
                let Some(id) = self.block_ids.get(&format!("{scope}:{index}")).cloned() else { return };
                let Some(at) = self.index.get(&id).copied() else { return };
                let delta = &event["delta"];
                let changed = match (s(&delta["type"]).unwrap_or_default(), &mut self.items[at].kind) {
                    ("text_delta", ItemKind::Text { text, streaming: true }) => {
                        text.push_str(s(&delta["text"]).unwrap_or_default());
                        true
                    }
                    ("thinking_delta", ItemKind::Thinking { text, streaming: true }) => {
                        text.push_str(s(&delta["thinking"]).unwrap_or_default());
                        true
                    }
                    ("input_json_delta", ItemKind::Tool { input, streaming: true, .. }) => {
                        let json = self.partial_json.entry(id.clone()).or_default();
                        json.push_str(s(&delta["partial_json"]).unwrap_or_default());
                        // Shows the command or path as it's being written, when the JSON so far parses.
                        match parse_partial_json(json) {
                            Some(parsed) => {
                                *input = parsed;
                                true
                            }
                            None => false,
                        }
                    }
                    _ => false,
                };
                if changed {
                    self.touch(at);
                }
            }
            "content_block_stop" => {
                let Some(index) = event["index"].as_u64() else { return };
                let Some(id) = self.block_ids.remove(&format!("{scope}:{index}")) else { return };
                let Some(at) = self.index.get(&id).copied() else { return };
                if let ItemKind::Text { streaming, .. } | ItemKind::Thinking { streaming, .. } =
                    &mut self.items[at].kind
                    && *streaming
                {
                    *streaming = false;
                    self.touch(at);
                }
            }
            "message_stop" => {
                self.streaming_message.remove(&scope);
            }
            _ => {}
        }
    }

    fn assistant(&mut self, message: &Value, parent_id: Option<String>, signals: &mut Signals) {
        let body = &message["message"];
        let Some(content) = body["content"].as_array() else { return };
        if message["error"] == "authentication_failed" {
            signals.auth_failed = true;
        }
        if body["model"] == "<synthetic>" {
            let text = content
                .iter()
                .filter(|b| b["type"] == "text")
                .map(|b| s(&b["text"]).unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n");
            let text = text.trim();
            if text.is_empty() || text == "No response requested." {
                return;
            }
            if let Some(name) = text
                .strip_prefix('/')
                .and_then(|t| t.split_once(" isn't available in this environment"))
                .map(|(n, _)| n.to_string())
            {
                // Claude never echoes these back: the typed message would wait forever.
                let typed = self.items.iter().rposition(|i| matches!(&i.kind, ItemKind::User { state: UserState::Queued, text, .. } if text.split_whitespace().next() == Some(&format!("/{name}"))));
                if let Some(at) = typed
                    && let ItemKind::User { text, .. } = &self.items[at].kind
                {
                    let args = text.get(name.len() + 1..).unwrap_or_default().trim().to_string();
                    self.items[at].kind = ItemKind::Command { name: name.clone(), args, output: None };
                    self.touch(at);
                }
                let id = format!("notice:{}", self.next_local());
                self.push(
                    id,
                    None,
                    ItemKind::Notice {
                        tone: Tone::Info,
                        text: format!("/{name} ne fonctionne que dans le terminal."),
                        markdown: false,
                        terminal_action: true,
                    },
                );
                return;
            }
            // A command's answer (/context, /usage…) goes under it.
            if message["error"].is_null() && self.attach_command_output(text) {
                return;
            }
            let tone = if message["error"].is_null() { Tone::Info } else { Tone::Error };
            self.add_notice(tone, text, looks_like_markdown(text));
            return;
        }
        if parent_id.is_none()
            && let Some(usage) = body["usage"].as_object()
        {
            let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
            let tokens = n("input_tokens")
                + n("cache_read_input_tokens")
                + n("cache_creation_input_tokens")
                + n("output_tokens");
            if tokens > 0 {
                signals.context_tokens = Some(tokens);
            }
        }
        let scope = parent_id.clone().unwrap_or_default();
        let pending_key = s(&body["id"]).map(|id| format!("{scope}|{id}"));
        for (i, block) in content.iter().enumerate() {
            // The frame's block replaces the oldest row streamed for this message.
            let streamed = pending_key.as_ref().and_then(|key| {
                let list = self.pending_blocks.get_mut(key)?;
                let first = (!list.is_empty()).then(|| list.remove(0));
                if list.is_empty() {
                    self.pending_blocks.remove(key);
                }
                first
            });
            let fallback = match (s(&block["type"]), s(&block["id"])) {
                (Some("tool_use"), Some(id)) => id.to_string(),
                _ => {
                    let n = self.next_local();
                    let base = s(&body["id"]).or(s(&message["uuid"])).unwrap_or("local").to_string();
                    format!("block:{base}:h{i}:{n}")
                }
            };
            let id = streamed.clone().unwrap_or(fallback);
            match s(&block["type"]).unwrap_or_default() {
                "text" => {
                    let text = s(&block["text"]).unwrap_or_default();
                    if text.trim().is_empty() && streamed.is_none() {
                        continue;
                    }
                    self.upsert(id, parent_id.clone(), ItemKind::Text { text: text.into(), streaming: false });
                }
                "thinking" => {
                    let text = s(&block["thinking"]).unwrap_or_default().to_string();
                    let previous = self.index.get(&id).and_then(|at| match &self.items[*at].kind {
                        ItemKind::Thinking { text, .. } => Some(text.clone()),
                        _ => None,
                    });
                    // Thinking may be withheld (empty): keep whatever streamed, or show nothing.
                    let final_text = if text.is_empty() { previous.clone().unwrap_or_default() } else { text };
                    if final_text.is_empty() && !self.index.contains_key(&id) {
                        continue;
                    }
                    self.upsert(id, parent_id.clone(), ItemKind::Thinking { text: final_text, streaming: false });
                }
                "tool_use" => {
                    let Some(tool_id) = s(&block["id"]).map(String::from) else { continue };
                    let previous = self.index.get(&tool_id).and_then(|at| match &self.items[*at].kind {
                        ItemKind::Tool { result, .. } => result.clone(),
                        _ => None,
                    });
                    self.partial_json.remove(&tool_id);
                    let input = block["input"].as_object().cloned().unwrap_or_default();
                    let name = s(&block["name"]).unwrap_or("outil").to_string();
                    self.upsert(
                        tool_id,
                        parent_id.clone(),
                        ItemKind::Tool { name, input, streaming: false, result: previous },
                    );
                }
                _ => {}
            }
        }
    }

    fn user(&mut self, message: &Value, parent_id: Option<String>) {
        let content = &message["message"]["content"];
        let uuid = s(&message["uuid"]).map(String::from);
        let is_replay = message["isReplay"] == true;
        if is_replay {
            self.replay_seen = true;
        }
        // Replay of a message sent from here: it's now with Claude.
        if let (Some(uuid), true) = (&uuid, is_replay) {
            let id = format!("user:{uuid}");
            if let Some(at) = self.index.get(&id).copied() {
                if let ItemKind::User { state, .. } = &mut self.items[at].kind {
                    // A slash command Claude ran: the row becomes the command.
                    if let Some((name, args)) = parse_command(&text_of(content)) {
                        self.items[at].kind = ItemKind::Command { name, args, output: None };
                        self.touch(at);
                    } else if *state != UserState::Sent {
                        *state = UserState::Sent;
                        self.touch(at);
                    }
                }
                return;
            }
        }
        if let Some(text) = content.as_str() {
            return self.user_text(text, uuid, parent_id.as_deref(), Vec::new());
        }
        let Some(blocks) = content.as_array() else { return };
        let mut texts = Vec::new();
        let mut images = Vec::new();
        for block in blocks {
            match s(&block["type"]).unwrap_or_default() {
                "tool_result" => {
                    let Some(tool_id) = s(&block["tool_use_id"]) else { continue };
                    if let Some(at) = self.index.get(tool_id).copied()
                        && let ItemKind::Tool { streaming, result, .. } = &mut self.items[at].kind
                    {
                        *streaming = false;
                        *result = Some(tool_result(block));
                        self.touch(at);
                    }
                }
                "text" => texts.push(s(&block["text"]).unwrap_or_default().to_string()),
                "image" => images.extend(ChatImage::from_block(block)),
                _ => {}
            }
        }
        if !texts.is_empty() || !images.is_empty() {
            self.user_text(&texts.join("\n"), uuid, parent_id.as_deref(), images);
        }
    }

    fn user_text(&mut self, text: &str, uuid: Option<String>, parent_id: Option<&str>, images: Vec<ChatImage>) {
        // Subagent prompts are the Task call's input, already shown on its card.
        if parent_id.is_some() {
            return;
        }
        // What `@diff`, `@issue:42`… named went along with the message; the message is what's shown.
        let text = crate::mentions::strip_context(text);
        let trimmed = text.trim();
        if trimmed.is_empty() && images.is_empty() {
            return;
        }
        if trimmed.starts_with("[Request interrupted by user") && trimmed.ends_with(']') {
            self.add_notice(Tone::Warning, "Interrompu", false);
            return;
        }
        if let Some((name, args)) = parse_command(trimmed) {
            let id = match &uuid {
                Some(u) => format!("command:{u}"),
                None => format!("command:{}", self.next_local()),
            };
            if !self.index.contains_key(&id) {
                self.push(id, None, ItemKind::Command { name, args, output: None });
            }
            return;
        }
        if self.local_output(trimmed) {
            return;
        }
        // Notes Claude Code injects as user turns (task notifications, reminders): not the user's words.
        if is_injected(trimmed) {
            return;
        }
        let id = match &uuid {
            Some(u) => format!("user:{u}"),
            None => format!("user:h{}", self.next_local()),
        };
        if self.index.contains_key(&id) {
            return;
        }
        self.push(id, None, ItemKind::User { text: trimmed.into(), images, uuid, state: UserState::Sent });
    }

    /// Transcript: a prompt typed while Claude was busy.
    fn queued_prompt(&mut self, message: &Value) {
        let attachment = &message["attachment"];
        if let Some(prompt) = s(&attachment["prompt"]).or(s(&attachment["content"])) {
            self.user_text(prompt, s(&message["uuid"]).map(String::from), None, Vec::new());
        }
    }

    fn result(&mut self, message: &Value, parent_id: Option<&str>, signals: &mut Signals) {
        if parent_id.is_some() {
            return;
        }
        self.settle_streaming();
        // A Claude that doesn't echo messages never confirms them: a finished turn took them all.
        if !self.replay_seen {
            for at in 0..self.items.len() {
                if let ItemKind::User { state, .. } = &mut self.items[at].kind
                    && *state == UserState::Queued
                {
                    *state = UserState::Sent;
                    self.touch(at);
                }
            }
        }
        let reason = s(&message["terminal_reason"]).unwrap_or_default();
        let cancelled = reason == "aborted_streaming" || reason == "aborted_tools";
        let is_error = !cancelled && message["is_error"] == true;
        let error = is_error.then(|| {
            let errors: Vec<&str> =
                message["errors"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            if !errors.is_empty() {
                errors.join("\n")
            } else {
                s(&message["result"]).unwrap_or("Claude a rencontré une erreur.").to_string()
            }
        });
        // A local command (/context, /model…) isn't a turn of Claude's: no duration line under it.
        let local = message["num_turns"] == 0 && !is_error && !cancelled;
        if !local {
            let id = match s(&message["uuid"]) {
                Some(u) => format!("turn:{u}"),
                None => format!("turn:{}", self.next_local()),
            };
            let outcome = if cancelled {
                Outcome::Cancelled
            } else if is_error {
                Outcome::Error
            } else {
                Outcome::Success
            };
            self.push(
                id,
                None,
                ItemKind::Turn {
                    duration_ms: message["duration_ms"].as_u64(),
                    cost_usd: message["total_cost_usd"].as_f64(),
                    outcome,
                    error,
                },
            );
        }
        if let Some(cost) = message["total_cost_usd"].as_f64() {
            signals.cost_usd = Some(cost);
        }
        if let Some(window) =
            message["modelUsage"].as_object().and_then(|m| m.values().find_map(|u| u["contextWindow"].as_u64()))
        {
            signals.context_window = Some(window);
        }
        signals.turn_ended = true;
        signals.state = Some("idle".into());
        signals.activity = Some(None);
    }

    fn system(&mut self, message: &Value, signals: &mut Signals) {
        match s(&message["subtype"]).unwrap_or_default() {
            "init" => {
                signals.session_id = s(&message["session_id"]).map(String::from).or(signals.session_id.take());
                signals.model = s(&message["model"]).map(String::from).or(signals.model.take());
                if let Some(mode) = s(&message["permissionMode"]) {
                    signals.permission_mode = Some(mode.into());
                }
            }
            "commands_changed" => {
                if let Some(commands) = message["commands"].as_array() {
                    signals.commands = Some(commands.clone());
                }
            }
            "status" => {
                if let Some(mode) = s(&message["permissionMode"]) {
                    signals.permission_mode = Some(mode.into());
                }
                signals.activity =
                    Some((message["status"] == "compacting").then(|| "Compactage de la conversation…".to_string()));
            }
            "compact_boundary" => {
                let before = message["compact_metadata"]["pre_tokens"]
                    .as_u64()
                    .map(|t| format!(" ({}k tokens résumés)", (t + 500) / 1000))
                    .unwrap_or_default();
                self.add_notice(Tone::Info, &format!("Conversation compactée{before}"), false);
            }
            "api_retry" => {
                let attempt = message["attempt"].as_u64();
                let max = message["max_retries"].as_u64();
                let count = match (attempt, max) {
                    (Some(a), Some(m)) => format!(" {a}/{m}"),
                    (Some(a), None) => format!(" {a}"),
                    _ => String::new(),
                };
                signals.activity = Some(Some(format!("Nouvelle tentative{count}…")));
            }
            "session_state_changed" => {
                if let Some(state) =
                    s(&message["state"]).filter(|st| ["idle", "running", "requires_action"].contains(st))
                {
                    signals.state = Some(state.into());
                }
            }
            "local_command_output" => {
                let text = s(&message["content"]).map(strip_ansi).unwrap_or_default();
                let text = text.trim();
                if !text.is_empty() && !self.attach_command_output(text) {
                    self.add_notice(Tone::Info, text, looks_like_markdown(text));
                }
            }
            // Transcript: a command's output, wrapped in `<local-command-stdout>`.
            "local_command" => {
                if let Some(content) = s(&message["content"]) {
                    self.local_output(content.trim());
                }
            }
            "informational" | "notification" => {
                let text = s(&message["content"]).or(s(&message["message"])).unwrap_or_default();
                let text = strip_ansi(text);
                if !text.trim().is_empty() {
                    self.add_notice(Tone::Info, text.trim(), false);
                }
            }
            _ => {}
        }
    }

    /// `<local-command-stdout>` text: goes under the command just above. False when it isn't that.
    fn local_output(&mut self, text: &str) -> bool {
        let inner = ["stdout", "stderr"].iter().find_map(|kind| {
            text.strip_prefix(&format!("<local-command-{kind}>"))?.strip_suffix(&format!("</local-command-{kind}>"))
        });
        let Some(inner) = inner else { return false };
        let output = strip_ansi(inner);
        let output = output.trim();
        if !output.is_empty() && !self.attach_command_output(output) {
            self.add_notice(Tone::Info, output, looks_like_markdown(output));
        }
        true
    }

    /// Puts a command's answer under it: the last row is that command, or the `/…` message it was
    /// typed as (its answer may come before Claude echoes it back).
    fn attach_command_output(&mut self, text: &str) -> bool {
        let Some(at) = self.items.len().checked_sub(1) else { return false };
        match &mut self.items[at].kind {
            ItemKind::Command { output, .. } if output.is_none() => {
                *output = Some(text.into());
                self.touch(at);
                true
            }
            ItemKind::User { text: typed, state, images, .. }
                if images.is_empty() && *state != UserState::Cancelled && typed.starts_with('/') =>
            {
                let rest = &typed[1..];
                let (name, args) = match rest.split_once(char::is_whitespace) {
                    Some((n, a)) => (n.to_string(), a.trim().to_string()),
                    None => (rest.to_string(), String::new()),
                };
                if name.is_empty() {
                    return false;
                }
                self.items[at].kind = ItemKind::Command { name, args, output: Some(text.into()) };
                self.touch(at);
                true
            }
            _ => false,
        }
    }

    /// `/clear`: the transcript starts over, keeping only messages still waiting for Claude.
    fn reset(&mut self, message: &Value, signals: &mut Signals) {
        let trigger = s(&message["user_message_uuid"]).map(String::from);
        let mut kept: Vec<ChatItem> = Vec::new();
        if let Some(trigger) = &trigger {
            self.rev += 1;
            kept.push(ChatItem {
                id: format!("command:{trigger}"),
                parent_id: None,
                kind: ItemKind::Command { name: "clear".into(), args: String::new(), output: None },
                rev: self.rev,
            });
        }
        kept.extend(
            self.items
                .drain(..)
                .filter(|i| matches!(&i.kind, ItemKind::User { state: UserState::Queued, uuid, .. } if uuid.as_ref() != trigger.as_ref())),
        );
        self.items = kept;
        self.pending_blocks.clear();
        self.streaming_message.clear();
        self.block_ids.clear();
        self.partial_json.clear();
        self.reindex();
        signals.context_tokens = None;
        signals.reset = true;
    }

    fn push(&mut self, id: String, parent_id: Option<String>, kind: ItemKind) {
        self.rev += 1;
        self.index.insert(id.clone(), self.items.len());
        self.items.push(ChatItem { id, parent_id, kind, rev: self.rev });
        self.changed = true;
    }

    fn upsert(&mut self, id: String, parent_id: Option<String>, kind: ItemKind) {
        match self.index.get(&id).copied() {
            Some(at) => {
                self.items[at].kind = kind;
                self.items[at].parent_id = parent_id;
                self.touch(at);
            }
            None => self.push(id, parent_id, kind),
        }
    }

    fn touch(&mut self, at: usize) {
        self.rev += 1;
        self.items[at].rev = self.rev;
        self.changed = true;
    }
}

fn tool_result(block: &Value) -> ToolResult {
    let mut images = 0;
    let text = match &block["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| match s(&part["type"]) {
                Some("text") => s(&part["text"]).map(String::from),
                Some("image") => {
                    images += 1;
                    None
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    ToolResult { text: strip_ansi(&text), is_error: block["is_error"] == true, images }
}

/// Best-effort parse of a JSON object still being written: closes open strings and braces.
pub fn parse_partial_json(json: &str) -> Option<Map<String, Value>> {
    if json.trim().is_empty() {
        return None;
    }
    if let Ok(Value::Object(map)) = serde_json::from_str(json) {
        return Some(map);
    }
    let mut in_string = false;
    let mut escaped = false;
    let mut stack = Vec::new();
    for c in json.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = in_string,
            '"' => in_string = !in_string,
            '{' if !in_string => stack.push('}'),
            '[' if !in_string => stack.push(']'),
            '}' | ']' if !in_string => {
                stack.pop();
            }
            _ => {}
        }
    }
    let mut completed = json.to_string();
    if in_string {
        completed.push('"');
    }
    let trimmed = completed.trim_end();
    let trimmed = trimmed.strip_suffix(',').or_else(|| trimmed.strip_suffix(':')).unwrap_or(trimmed);
    let mut completed = trimmed.to_string();
    completed.extend(stack.iter().rev());
    match serde_json::from_str(&completed) {
        Ok(Value::Object(map)) => Some(map),
        _ => None,
    }
}

/// Name and arguments of a command Claude ran (`<command-name>/x</command-name>…`).
fn parse_command(text: &str) -> Option<(String, String)> {
    let name = between(text, "<command-name>", "</command-name>")?;
    let name = name.trim().trim_start_matches('/').trim().to_string();
    let args = between(text, "<command-args>", "</command-args>").map(|a| a.trim().to_string()).unwrap_or_default();
    Some((name, args))
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    let end = text[start..].find(close)? + start;
    Some(&text[start..end])
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .map(|b| s(&b["text"]).unwrap_or_default())
            .filter(|t| !t.starts_with(crate::mentions::CONTEXT_OPEN))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// `<tag>…</tag>` wrapping the whole text: a note Claude Code injected.
fn is_injected(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('<') else { return false };
    let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    !name.is_empty()
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && rest[name.len()..].starts_with('>')
        && text.ends_with(&format!("</{name}>"))
}

/// Command output worth rendering as Markdown (tables, headings, code); plain text keeps its layout.
pub fn looks_like_markdown(text: &str) -> bool {
    text.lines().any(|l| {
        let t = l.trim_end();
        (t.starts_with('#') && t.trim_start_matches('#').starts_with(' '))
            || (t.starts_with('|') && t.ends_with('|') && t.len() > 1)
    }) || text.contains("**")
        || text.matches('`').count() >= 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kinds(fold: &ChatFold) -> Vec<String> {
        fold.items
            .iter()
            .map(|i| match &i.kind {
                ItemKind::User { text, state, .. } => format!("user:{text}:{state:?}"),
                ItemKind::Command { name, output, .. } => {
                    format!("command:{name}:{}", output.clone().unwrap_or_default())
                }
                ItemKind::Text { text, streaming } => format!("text:{text}:{streaming}"),
                ItemKind::Thinking { text, .. } => format!("thinking:{text}"),
                ItemKind::Tool { name, result, .. } => {
                    format!("tool:{name}:{}", result.as_ref().map(|r| r.text.clone()).unwrap_or_default())
                }
                ItemKind::Notice { text, .. } => format!("notice:{text}"),
                ItemKind::Turn { outcome, .. } => format!("turn:{outcome:?}"),
            })
            .collect()
    }

    #[test]
    fn streams_then_settles_text() {
        let mut fold = ChatFold::default();
        fold.add_user("Bonjour", Vec::new(), "u1");
        fold.apply(&[json!({"type": "user", "uuid": "u1", "isReplay": true, "message": {"content": [{"type": "text", "text": "Bonjour"}]}})]);
        fold.apply(&[
            json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "m1"}}}),
            json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}}),
            json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Sal"}}}),
            json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "ut"}}}),
        ]);
        assert_eq!(kinds(&fold), ["user:Bonjour:Sent", "text:Salut:true"]);
        let signals = fold.apply(&[
            json!({"type": "assistant", "message": {"id": "m1", "model": "x", "content": [{"type": "text", "text": "Salut !"}], "usage": {"input_tokens": 10, "output_tokens": 5}}}),
            json!({"type": "result", "num_turns": 1, "duration_ms": 1200}),
        ]);
        assert_eq!(kinds(&fold), ["user:Bonjour:Sent", "text:Salut !:false", "turn:Success"]);
        assert_eq!(signals.context_tokens, Some(15));
        assert!(signals.turn_ended);
    }

    #[test]
    fn completes_tools_and_commands() {
        let mut fold = ChatFold::default();
        fold.apply(&[
            json!({"type": "assistant", "message": {"id": "m", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}]}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "a\nb"}]}}),
        ]);
        assert_eq!(kinds(&fold), ["tool:Bash:a\nb"]);

        fold.add_user("/context", Vec::new(), "c1");
        fold.apply(&[
            json!({"type": "assistant", "message": {"id": "s", "model": "<synthetic>", "content": [{"type": "text", "text": "## Context"}]}}),
            json!({"type": "user", "uuid": "c1", "isReplay": true, "message": {"content": "<command-name>/context</command-name><command-args></command-args>"}}),
            json!({"type": "result", "num_turns": 0}),
        ]);
        assert_eq!(kinds(&fold)[1], "command:context:## Context");
        assert_eq!(fold.items.len(), 2);
    }

    #[test]
    fn clears_and_parses_partial_json() {
        let mut fold = ChatFold::default();
        fold.add_user("salut", Vec::new(), "a");
        fold.apply(&[json!({"type": "user", "uuid": "a", "isReplay": true, "message": {"content": "salut"}})]);
        let signals = fold.apply(&[json!({"type": "conversation_reset", "user_message_uuid": "z"})]);
        assert!(signals.reset);
        assert_eq!(kinds(&fold), ["command:clear:"]);
        assert_eq!(parse_partial_json(r#"{"command": "npm ru"#).unwrap()["command"], "npm ru");
        assert_eq!(strip_ansi("\x1b[31mrouge\x1b[0m"), "rouge");
        assert!(is_injected("<system-reminder>x</system-reminder>"));
    }
}
