//! Claude Code as a chat: transcript, pending prompts and composer, in a pane of the workspace.
//! Port of the Electron app's chat (`chat-store.ts`, `ChatView.tsx`, `ChatTranscript.tsx`,
//! `ChatComposer.tsx`, `PermissionCard.tsx`).

mod find;
pub mod fold;
pub mod history;
pub mod images;
pub mod links;
pub mod process;
pub mod settings;
pub mod tools;

mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use serde_json::{Map, Value, json};

use crate::agent_status::{AgentChild, AgentSession, AgentState, BlockKind};
use crate::claude_sessions::SavedAgent;
use fold::{ChatFold, ChatImage, ItemKind, Signals, Tone};
use process::{ChatEvent, ChatProcess};
use settings::AgentSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    New,
    Starting,
    Ready,
    Working,
    Exited,
}

#[derive(Clone, Debug)]
pub struct CommandInfo {
    pub name: String,
    pub description: String,
    pub argument_hint: String,
}

#[derive(Clone, Debug)]
pub struct ModelInfo {
    pub value: String,
    pub display_name: String,
    pub effort_levels: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Permission {
    pub request_id: String,
    pub tool_name: String,
    pub input: Map<String, Value>,
    pub tool_use_id: Option<String>,
    /// Claude's "always allow" proposals (rules, directories, mode).
    pub suggestions: Vec<Value>,
    pub blocked_path: Option<String>,
    pub description: Option<String>,
    pub decision_reason: Option<String>,
    /// Set when a subagent asks.
    pub agent_id: Option<String>,
}

impl Permission {
    fn is_question(&self) -> bool {
        self.tool_name == "AskUserQuestion" || self.tool_name == "ExitPlanMode"
    }

    /// One line for the sidebar and the notification: what Claude is waiting on.
    fn summary(&self) -> String {
        match self.tool_name.as_str() {
            "AskUserQuestion" => return "Claude te pose une question".into(),
            "ExitPlanMode" => return "Claude propose un plan".into(),
            _ => {}
        }
        let what = self.input.get("command").or_else(|| self.input.get("file_path")).and_then(Value::as_str);
        let text = match what {
            Some(w) => format!("{} : {w}", self.tool_name),
            None => self.tool_name.clone(),
        };
        if text.chars().count() > 200 { format!("{}…", text.chars().take(199).collect::<String>()) } else { text }
    }
}

pub enum ChatViewEvent {
    /// The first message names the chat.
    Title(String),
    /// Status, permissions or subagents changed: the sidebar mirrors them.
    StatusChanged,
    Focused,
    /// `/xyz` only works in the terminal: switch the pane over.
    OpenInTerminal,
    /// A file named in the chat was clicked: open it in the editor, at that line.
    OpenFile(links::FileTarget),
}

/// Where the chat starts from.
pub struct ChatOptions {
    pub cwd: String,
    pub agent: Option<SavedAgent>,
    /// Don't start Claude before this: the terminal's Claude must be gone first.
    pub not_before: Option<Instant>,
}

pub struct ChatView {
    pub cwd: String,
    pub session_id: Option<String>,
    pub status: Status,
    error: Option<String>,
    fold: ChatFold,
    permissions: Vec<Permission>,
    model: Option<String>,
    active_model: Option<String>,
    permission_mode: String,
    effort: Option<String>,
    commands: Vec<CommandInfo>,
    models: Vec<ModelInfo>,
    cost_usd: Option<f64>,
    context_tokens: Option<u64>,
    context_window: Option<u64>,
    activity: Option<String>,
    history_truncated: bool,
    /// The last turn ended while the chat wasn't looked at.
    pub unseen_done: bool,
    capabilities: Vec<String>,
    /// Claude said its turn is over, though queued messages kept the chat busy.
    idle_seen: bool,
    process: Option<Arc<ChatProcess>>,
    not_before: Option<Instant>,
    titled: bool,

    // View state.
    focus: FocusHandle,
    composer: Entity<TextareaState>,
    list: ListState,
    /// What each list entry shows, to tell which ones changed.
    block_keys: Vec<Vec<(String, u64)>>,
    blocks: Vec<view::Block>,
    open_groups: HashSet<String>,
    open_tools: HashSet<String>,
    /// The permission being refused, and what to tell Claude instead.
    refusing: Option<(String, Entity<InputState>)>,
    question_picks: HashMap<(String, usize), Vec<String>>,
    question_other: HashMap<(String, usize), Entity<InputState>>,
    plan_feedback: Option<(String, Entity<InputState>)>,
    confirming_bypass: bool,
    suggestion: usize,
    project_files: Option<Vec<String>>,
    composer_placeholder: SharedString,
    /// Images to send with the next message.
    attachments: Vec<(ChatImage, Arc<Image>)>,
    /// Decoded images of the transcript rows, by row id.
    drawn_images: HashMap<String, Vec<Arc<Image>>>,
    /// The image shown full size.
    lightbox: Option<Arc<Image>>,
    find: Option<find::ChatFind>,
    /// Each message's Markdown with its file paths linked, by row id, as of a revision.
    linked: HashMap<String, (u64, String)>,
    _subscriptions: Vec<Subscription>,
    _tasks: Vec<Task<()>>,
}

impl EventEmitter<ChatViewEvent> for ChatView {}

impl Focusable for ChatView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn str_field(value: &Value, key: &str) -> Option<String> {
    value[key].as_str().map(String::from)
}

impl ChatView {
    pub fn new(options: ChatOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let defaults = AgentSettings::load();
        let carried = options.agent.as_ref().map(|a| carried_options(&a.args)).unwrap_or_default();
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 12)
                .submit_on_enter(true)
                .placeholder("Écris à Claude…  ( / pour les commandes, @ pour un fichier )")
        });
        let mut subscriptions = vec![cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.submit(window, cx),
            InputEvent::Change => {
                this.suggestion = 0;
                cx.notify();
            }
            InputEvent::Focus => cx.emit(ChatViewEvent::Focused),
            _ => {}
        })];
        let focus = cx.focus_handle();
        subscriptions.push(cx.on_focus(&focus, window, |_, _, cx| cx.emit(ChatViewEvent::Focused)));
        let session_id = options.agent.as_ref().and_then(|a| a.session_id.clone());
        let list = ListState::new(0, ListAlignment::Bottom, px(800.));
        list.set_follow_mode(FollowMode::Tail);
        let mut this = Self {
            cwd: options.agent.as_ref().map(|a| a.cwd.clone()).filter(|d| crate::paths::is_dir(d)).unwrap_or(options.cwd),
            session_id: session_id.clone(),
            status: Status::New,
            error: None,
            fold: ChatFold::default(),
            permissions: Vec::new(),
            model: carried.model.or(defaults.model),
            active_model: None,
            permission_mode: carried.permission_mode.or(defaults.permission_mode).unwrap_or_else(|| "default".into()),
            effort: carried.effort.or(defaults.effort),
            commands: Vec::new(),
            models: Vec::new(),
            cost_usd: None,
            context_tokens: None,
            context_window: None,
            activity: None,
            history_truncated: false,
            unseen_done: false,
            capabilities: Vec::new(),
            idle_seen: false,
            process: None,
            not_before: options.not_before,
            titled: false,
            focus,
            composer,
            list,
            block_keys: Vec::new(),
            blocks: Vec::new(),
            open_groups: HashSet::new(),
            open_tools: HashSet::new(),
            refusing: None,
            question_picks: HashMap::new(),
            question_other: HashMap::new(),
            plan_feedback: None,
            confirming_bypass: false,
            suggestion: 0,
            project_files: None,
            composer_placeholder: SharedString::default(),
            attachments: Vec::new(),
            drawn_images: HashMap::new(),
            lightbox: None,
            find: None,
            linked: HashMap::new(),
            _subscriptions: subscriptions,
            _tasks: Vec::new(),
        };
        if let Some(id) = session_id {
            this.load_history(id, cx);
        }
        this
    }

    /// The pane was shown: Claude starts then (restored background tabs stay idle until looked at).
    pub fn shown(&mut self, cx: &mut Context<Self>) {
        if self.unseen_done {
            self.unseen_done = false;
            cx.emit(ChatViewEvent::StatusChanged);
        }
        if self.status == Status::New {
            self.ensure_started(cx);
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.composer.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Text dropped or pasted from elsewhere goes into the composer.
    pub fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.composer.read(cx).value().to_string();
        let sep = if current.is_empty() || current.ends_with(char::is_whitespace) { "" } else { " " };
        let next = format!("{current}{sep}{text}");
        self.composer.update(cx, |state, cx| state.set_value(next, window, cx));
        self.focus(window, cx);
    }

    /// A path dropped or inserted from the explorer, as an `@` mention.
    pub fn mention(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let short = tools::short_path(&path.to_string_lossy(), &self.cwd);
        let quoted = if short.contains(char::is_whitespace) { format!("\"{short}\"") } else { short };
        self.insert(&format!("@{quoted} "), window, cx);
    }

    fn load_history(&mut self, session_id: String, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            let history = cx.background_executor().spawn(async move { history::read(&session_id) }).await;
            let _ = this.update(cx, |this, cx| {
                let mut replay = ChatFold::default();
                replay.apply(&history.records);
                replay.settle_streaming();
                let first_user = replay.items.iter().find_map(|i| match &i.kind {
                    ItemKind::User { text, .. } => Some(text.clone()),
                    _ => None,
                });
                this.fold.prepend(replay.items);
                this.history_truncated = history.truncated;
                if let Some(text) = first_user {
                    this.set_title_from(&text, cx);
                }
                this.flush(cx);
            });
        });
        self._tasks.push(task);
    }

    /// Starts Claude for the chat if it isn't running.
    pub fn ensure_started(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, Status::Starting | Status::Ready | Status::Working) && self.process.is_some() {
            return;
        }
        if self.status == Status::Starting {
            return;
        }
        let was_working = self.status == Status::Working;
        self.status = Status::Starting;
        self.error = None;
        cx.emit(ChatViewEvent::StatusChanged);
        cx.notify();
        let options = process::StartOptions {
            cwd: self.cwd.clone(),
            session_id: self.session_id.clone(),
            model: self.model.clone(),
            permission_mode: Some(self.permission_mode.clone()),
            effort: self.effort.clone(),
        };
        let not_before = self.not_before.take();
        let task = cx.spawn(async move |this, cx| {
            if let Some(at) = not_before {
                let wait = at.saturating_duration_since(Instant::now());
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
            }
            let started = cx.background_executor().spawn(async move { ChatProcess::start(options) }).await;
            let process = match started {
                Ok(p) => p,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.status = Status::Exited;
                        this.error = Some(format!("{error:#}"));
                        this.notice(Tone::Error, &format!("{error:#}"), cx);
                        cx.emit(ChatViewEvent::StatusChanged);
                    });
                    return;
                }
            };
            let events = process.events.clone();
            let init = process.control(json!({"subtype": "initialize"}));
            let _ = this.update(cx, |this, _| this.process = Some(process.clone()));
            // Frames from Claude, until it exits.
            let reader = cx.spawn({
                let this = this.clone();
                async move |cx| {
                    while let Ok(event) = events.recv().await {
                        if this.update(cx, |this, cx| this.on_event(event, cx)).is_err() {
                            break;
                        }
                    }
                }
            });
            let answer = init.recv().await.unwrap_or_else(|_| Err("Claude s’est arrêté.".into()));
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(init) => {
                        this.status = if was_working || this.fold.has_queued() { Status::Working } else { Status::Ready };
                        this.commands = parse_commands(&init["commands"]);
                        this.models = parse_models(&init["models"]);
                        this.capabilities = init["capabilities"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
                        // Claude re-asks what was pending when it was restarted.
                        for request in init["pending_permission_requests"].as_array().cloned().unwrap_or_default() {
                            this.add_permission(&request);
                        }
                        if init["account"]["tokenSource"] == "none" && init["account"]["apiKeySource"].is_null() {
                            this.notice(Tone::Error, "Claude Code n’est pas connecté. Bascule ce chat en terminal et lance /login.", cx);
                        }
                    }
                    Err(error) => {
                        if let Some(p) = this.process.take() {
                            p.stop();
                        }
                        this.status = Status::Exited;
                        this.error = Some(error);
                    }
                }
                cx.emit(ChatViewEvent::StatusChanged);
                cx.notify();
            });
            reader.await;
        });
        self._tasks.push(task);
    }

    fn on_event(&mut self, event: ChatEvent, cx: &mut Context<Self>) {
        match event {
            ChatEvent::Messages(messages) => {
                let signals = self.fold.apply(&messages);
                self.apply_signals(signals, cx);
                self.flush(cx);
            }
            ChatEvent::Exit(reason) => {
                self.fold.settle_streaming();
                if let Some(reason) = &reason {
                    self.fold.add_notice(Tone::Error, reason, false);
                }
                self.process = None;
                self.status = Status::Exited;
                self.error = reason;
                self.permissions.clear();
                self.activity = None;
                self.flush(cx);
                cx.emit(ChatViewEvent::StatusChanged);
            }
        }
    }

    fn apply_signals(&mut self, signals: Signals, cx: &mut Context<Self>) {
        let before = (self.status, self.permissions.len());
        for request in &signals.permission_requests {
            self.add_permission(request);
        }
        if let Some(id) = signals.session_id {
            self.session_id = Some(id);
        }
        if let Some(model) = signals.model {
            self.active_model = Some(model);
        }
        if let Some(mode) = signals.permission_mode.filter(|m| process::PERMISSION_MODES.contains(&m.as_str())) {
            self.permission_mode = mode;
        }
        if signals.context_tokens.is_some() || signals.reset {
            self.context_tokens = signals.context_tokens;
        }
        if signals.context_window.is_some() {
            self.context_window = signals.context_window;
        }
        if signals.cost_usd.is_some() {
            self.cost_usd = signals.cost_usd;
        }
        if let Some(activity) = signals.activity {
            self.activity = activity;
        }
        if let Some(commands) = signals.commands {
            self.commands = parse_commands(&Value::Array(commands));
        }
        if signals.reset {
            self.history_truncated = false;
            self.titled = false;
        }
        if !signals.cancelled_requests.is_empty() {
            self.permissions.retain(|p| !signals.cancelled_requests.contains(&p.request_id));
        }
        match signals.state.as_deref() {
            Some("running") => {
                self.idle_seen = false;
                if self.status == Status::Ready {
                    self.status = Status::Working;
                }
            }
            Some("idle") if self.status == Status::Working => self.turn_over(),
            _ => {}
        }
        if signals.turn_ended {
            self.turn_over();
        }
        if signals.auth_failed {
            self.notice(Tone::Error, "Claude Code n’est pas connecté. Bascule ce chat en terminal et lance /login.", cx);
        }
        if before != (self.status, self.permissions.len()) || self.status == Status::Working {
            cx.emit(ChatViewEvent::StatusChanged);
        }
    }

    fn turn_over(&mut self) {
        self.idle_seen = true;
        // Messages typed during the turn are still queued: Claude goes on with them.
        if !self.fold.has_queued() && self.status == Status::Working {
            self.status = Status::Ready;
            self.activity = None;
            self.unseen_done = true;
        }
    }

    fn add_permission(&mut self, message: &Value) {
        let request = &message["request"];
        let Some(request_id) = str_field(message, "request_id") else { return };
        if self.permissions.iter().any(|p| p.request_id == request_id) {
            return;
        }
        self.permissions.push(Permission {
            request_id,
            tool_name: str_field(request, "tool_name").unwrap_or_else(|| "outil".into()),
            input: request["input"].as_object().cloned().unwrap_or_default(),
            tool_use_id: str_field(request, "tool_use_id"),
            suggestions: request["permission_suggestions"].as_array().cloned().unwrap_or_default(),
            blocked_path: str_field(request, "blocked_path"),
            description: str_field(request, "description"),
            decision_reason: str_field(request, "decision_reason"),
            agent_id: str_field(request, "agent_id"),
        });
    }

    fn notice(&mut self, tone: Tone, text: &str, cx: &mut Context<Self>) {
        self.fold.add_notice(tone, text, false);
        self.flush(cx);
    }

    /// Hands the changed rows to the list, re-measuring from the first block that differs.
    fn flush(&mut self, cx: &mut Context<Self>) {
        self.fold.take_changed();
        let blocks = view::blocks_of(&self.fold.items);
        let keys: Vec<Vec<(String, u64)>> = blocks.iter().map(|b| b.key(&self.fold.items)).collect();
        let first_changed = keys.iter().zip(&self.block_keys).position(|(a, b)| a != b).unwrap_or(keys.len().min(self.block_keys.len()));
        let old_len = self.block_keys.len();
        if first_changed < old_len || keys.len() != old_len {
            self.list.splice(first_changed..old_len, keys.len() - first_changed);
        }
        self.blocks = blocks;
        self.block_keys = keys;
        self.queue_find_refresh(cx);
        cx.notify();
    }

    fn set_title_from(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.titled {
            return;
        }
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() || line.starts_with('/') {
            return;
        }
        self.titled = true;
        let title = if line.chars().count() > 48 { format!("{}…", line.chars().take(47).collect::<String>()) } else { line };
        cx.emit(ChatViewEvent::Title(title));
    }

    /// Sends what the composer holds (Enter), with its images.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A suggestion is open: Enter completes it rather than sending.
        if self.accept_suggestion(window, cx) {
            return;
        }
        let text = self.composer.read(cx).value().to_string();
        let text = text.trim_start().trim_end_matches('\n').to_string();
        if text.trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        self.composer.update(cx, |state, cx| state.set_value("", window, cx));
        let images = std::mem::take(&mut self.attachments).into_iter().map(|(image, _)| image).collect();
        self.send_with(&text, images, cx);
    }

    pub fn send(&mut self, text: &str, cx: &mut Context<Self>) {
        self.send_with(text, Vec::new(), cx);
    }

    /// Adds images to the next message; returns how many were taken.
    pub fn attach(&mut self, images: Vec<(ChatImage, Arc<Image>)>, cx: &mut Context<Self>) -> usize {
        let count = images.len();
        self.attachments.extend(images);
        cx.notify();
        count
    }

    fn send_with(&mut self, text: &str, images: Vec<ChatImage>, cx: &mut Context<Self>) {
        if images.is_empty()
            && let Some(model) = text.strip_prefix("/model ").map(str::trim).filter(|m| !m.is_empty() && !m.contains(' '))
            && self.status != Status::Working
        {
            return self.run_model_command(model.to_string(), cx);
        }
        let uuid = uuid::Uuid::new_v4().to_string();
        // Images first, then one text block: Claude reads slash commands from the last text block.
        let mut blocks: Vec<Value> = images.iter().map(ChatImage::block).collect();
        if !text.trim().is_empty() {
            blocks.push(json!({"type": "text", "text": text}));
        }
        self.fold.add_user(text, images, &uuid);
        self.flush(cx);
        self.set_title_from(text, cx);
        self.idle_seen = false;
        self.unseen_done = false;
        if self.status == Status::Ready {
            self.status = Status::Working;
        }
        let content = Value::Array(blocks);
        match &self.process {
            Some(process) if matches!(self.status, Status::Ready | Status::Working) => {
                self.status = Status::Working;
                process.send_user(&uuid, content);
            }
            _ => {
                // Sent once Claude is up.
                self.status = Status::Working;
                self.ensure_started(cx);
                self.status = Status::Starting;
                let task = cx.spawn(async move |this, cx| {
                    loop {
                        let state = this.update(cx, |this, _| (this.status, this.process.clone())).ok();
                        match state {
                            Some((Status::Ready | Status::Working, Some(process))) => {
                                let _ = this.update(cx, |this, cx| {
                                    this.status = Status::Working;
                                    cx.emit(ChatViewEvent::StatusChanged);
                                });
                                process.send_user(&uuid, content);
                                return;
                            }
                            Some((Status::Exited, _)) | None => {
                                let _ = this.update(cx, |this, cx| this.notice(Tone::Error, "Message non envoyé : Claude n’a pas pu démarrer.", cx));
                                return;
                            }
                            _ => cx.background_executor().timer(Duration::from_millis(50)).await,
                        }
                    }
                });
                self._tasks.push(task);
            }
        }
        cx.emit(ChatViewEvent::StatusChanged);
        cx.notify();
    }

    /// `/model <name>` goes through `set_model`, like the picker, for this conversation only.
    fn run_model_command(&mut self, name: String, cx: &mut Context<Self>) {
        let row = self.fold.add_command("model", &name);
        self.flush(cx);
        self.control(json!({"subtype": "set_model", "model": name}), cx, move |this, answer, cx| {
            let text = match answer {
                Ok(answer) => {
                    let active = answer["model"].as_str().map(String::from);
                    let label = this.models.iter().find(|m| m.value == name).map(|m| m.display_name.clone()).or(active.clone()).unwrap_or(name.clone());
                    this.model = (name != "default").then(|| name.clone());
                    if active.is_some() {
                        this.active_model = active;
                    }
                    format!("Modèle : {label} (pour cette conversation)")
                }
                Err(error) => match error.strip_prefix("Model '").and_then(|e| e.strip_suffix("' not found")) {
                    Some(unknown) => format!("Modèle inconnu : « {unknown} ». Tape /model pour voir la liste."),
                    None => error,
                },
            };
            this.fold.set_command_output(&row, &text);
            this.flush(cx);
        });
    }

    /// Sends a control request once Claude runs, and hands its answer to `then`.
    fn control(&mut self, request: Value, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + 'static) {
        if self.process.is_none() {
            self.ensure_started(cx);
        }
        let task = cx.spawn(async move |this, cx| {
            let process = loop {
                match this.update(cx, |this, _| (this.status, this.process.clone())).ok() {
                    Some((Status::Ready | Status::Working, Some(p))) => break Some(p),
                    Some((Status::Exited, _)) | None => break None,
                    _ => cx.background_executor().timer(Duration::from_millis(50)).await,
                }
            };
            let answer = match process {
                Some(p) => p.control(request).recv().await.unwrap_or_else(|_| Err("Claude s’est arrêté.".into())),
                None => Err("Claude n’a pas pu démarrer.".into()),
            };
            let _ = this.update(cx, |this, cx| then(this, answer, cx));
        });
        self._tasks.push(task);
    }

    pub fn interrupt(&mut self, cx: &mut Context<Self>) {
        if self.status != Status::Working {
            return;
        }
        let request = if self.capabilities.iter().any(|c| c == "interrupt_cancel_queued_v1") {
            json!({"subtype": "interrupt", "cancel_queued": true})
        } else {
            json!({"subtype": "interrupt"})
        };
        self.control(request, cx, |this, answer, cx| match answer {
            Ok(answer) => {
                let cancelled: Vec<String> = answer["cancelled"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
                if cancelled.is_empty() {
                    return;
                }
                this.fold.cancel_queued(&cancelled);
                // The turn may already have ended: nothing is left to wait for.
                if this.idle_seen && !this.fold.has_queued() && this.status == Status::Working {
                    this.status = Status::Ready;
                    cx.emit(ChatViewEvent::StatusChanged);
                }
                this.flush(cx);
            }
            Err(error) => this.notice(Tone::Warning, &format!("Interruption impossible : {error}"), cx),
        });
    }

    fn answer_permission(&mut self, request_id: &str, mut response: Value, cx: &mut Context<Self>) {
        let Some(permission) = self.permissions.iter().find(|p| p.request_id == request_id) else { return };
        if let Some(tool_use) = &permission.tool_use_id {
            response["toolUseID"] = Value::String(tool_use.clone());
        }
        if let Some(process) = &self.process {
            process.respond(request_id, response);
        }
        self.permissions.retain(|p| p.request_id != request_id);
        self.refusing = None;
        self.plan_feedback = None;
        self.question_picks.retain(|(r, _), _| r != request_id);
        self.question_other.retain(|(r, _), _| r != request_id);
        cx.emit(ChatViewEvent::StatusChanged);
        cx.notify();
    }

    /// Answers the first pending prompt: allow it as is, or refuse it.
    pub fn answer_first(&mut self, allow: bool, cx: &mut Context<Self>) {
        let Some(first) = self.permissions.first().cloned() else { return };
        let response = if allow { json!({"behavior": "allow", "updatedInput": first.input}) } else { json!({"behavior": "deny", "message": "L’utilisateur a refusé cette action."}) };
        self.answer_permission(&first.request_id, response, cx);
    }

    fn set_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        AgentSettings::update(|s| s.model = model.clone());
        self.model = model.clone();
        cx.notify();
        if self.process.is_some() {
            self.control(json!({"subtype": "set_model", "model": model.unwrap_or_else(|| "default".into())}), cx, |this, answer, cx| {
                if let Err(error) = answer {
                    this.notice(Tone::Warning, &format!("Changement de modèle impossible : {error}"), cx);
                }
            });
        }
    }

    fn set_permission_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        let previous = std::mem::replace(&mut self.permission_mode, mode.to_string());
        AgentSettings::update(|s| s.permission_mode = Some(mode.to_string()));
        cx.emit(ChatViewEvent::StatusChanged);
        cx.notify();
        if self.process.is_none() {
            return;
        }
        let mode = mode.to_string();
        self.control(json!({"subtype": "set_permission_mode", "mode": mode}), cx, move |this, answer, cx| {
            let Err(error) = answer else { return };
            // Claude only bypasses permissions when launched that way: relaunch it on the same conversation.
            if mode == "bypassPermissions" && (error.contains("dangerously-skip-permissions") || error.contains("bypass_not_launched")) {
                if this.status == Status::Working {
                    this.permission_mode = previous;
                    this.notice(Tone::Warning, "Attends la fin du tour pour passer en « Tout autoriser » : Claude doit être relancé.", cx);
                    return;
                }
                if let Some(p) = this.process.take() {
                    p.stop();
                }
                this.status = Status::New;
                this.ensure_started(cx);
                this.notice(Tone::Info, "Claude relancé en mode « Tout autoriser ».", cx);
                return;
            }
            this.notice(Tone::Warning, &format!("Changement de mode impossible : {error}"), cx);
        });
    }

    fn set_effort(&mut self, effort: Option<String>, cx: &mut Context<Self>) {
        AgentSettings::update(|s| s.effort = effort.clone());
        self.effort = effort.clone();
        cx.notify();
        if let (Some(effort), true) = (effort, self.process.is_some()) {
            self.control(json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": effort}}), cx, |this, answer, cx| {
                if let Err(error) = answer {
                    this.notice(Tone::Warning, &format!("Changement d’effort impossible : {error}"), cx);
                }
            });
        }
    }

    /// Relaunches Claude after it stopped.
    fn restart(&mut self, cx: &mut Context<Self>) {
        self.status = Status::New;
        self.error = None;
        self.ensure_started(cx);
    }

    /// Stops Claude (pane closed or switched to a terminal).
    pub fn stop(&mut self) {
        if let Some(p) = self.process.take() {
            p.stop();
        }
    }

    /// Why the pane can't switch to a terminal right now.
    pub fn switch_blocker(&self) -> Option<&'static str> {
        if matches!(self.status, Status::Working | Status::Starting) {
            return Some("Claude travaille : attends la fin de son tour (ou interromps-le) avant de basculer.");
        }
        if !self.permissions.is_empty() {
            return Some("Claude attend ta réponse : réponds-lui avant de basculer.");
        }
        None
    }

    /// The conversation as plain text, one row per line (the end-to-end test reads it).
    pub fn transcript(&self) -> String {
        self.fold
            .items
            .iter()
            .filter_map(|item| match &item.kind {
                ItemKind::User { text, .. } => Some(format!("> {text}")),
                ItemKind::Text { text, .. } | ItemKind::Notice { text, .. } => Some(text.clone()),
                ItemKind::Tool { name, .. } => Some(format!("[{name}]")),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn pending_permissions(&self) -> usize {
        self.permissions.len()
    }

    /// How many images each of your messages carries.
    pub fn sent_images(&self) -> Vec<usize> {
        self.fold.items.iter().filter_map(|i| if let ItemKind::User { images, .. } = &i.kind { Some(images.len()) } else { None }).collect()
    }

    /// Ctrl+F with `query` typed.
    pub fn search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
        self.set_find_query(query, window, cx);
    }

    /// What a terminal needs to carry on this conversation (also what the session file keeps).
    pub fn agent(&self) -> SavedAgent {
        let mut args = Vec::new();
        if let Some(model) = &self.model {
            args.extend(["--model".to_string(), model.clone()]);
        }
        if self.permission_mode != "default" {
            args.extend(["--permission-mode".to_string(), self.permission_mode.clone()]);
        }
        if let Some(effort) = &self.effort {
            args.extend(["--effort".to_string(), effort.clone()]);
        }
        SavedAgent { session_id: self.session_id.clone(), cwd: self.cwd.clone(), args }
    }

    /// The chat as the sidebar shows agents: like a terminal Claude would report itself. A chat at
    /// rest (or not started yet) is "En attente d’une consigne", so it stays listed.
    pub fn agent_session(&self, previous: Option<&AgentSession>) -> Option<AgentSession> {
        let (state, kind, msg) = if let Some(permission) = self.permissions.first() {
            (AgentState::Blocked, Some(if permission.is_question() { BlockKind::Question } else { BlockKind::Permission }), Some(permission.summary()))
        } else if matches!(self.status, Status::Working | Status::Starting) {
            (AgentState::Working, None, None)
        } else if self.status == Status::Exited && self.error.is_some() {
            (AgentState::Error, None, None)
        } else if self.unseen_done {
            (AgentState::Done, None, None)
        } else {
            (AgentState::Idle, None, None)
        };
        let since = match previous {
            Some(p) if p.state == state && p.kind == kind => p.since,
            _ => Instant::now(),
        };
        Some(AgentSession { app: "claude-code".into(), state, kind, msg, progress: None, since, children: self.running_subagents() })
    }

    /// The subagents still at work: one per Task / Agent call without a result.
    fn running_subagents(&self) -> Vec<AgentChild> {
        if !matches!(self.status, Status::Working | Status::Starting) {
            return Vec::new();
        }
        let calls: HashMap<&str, &fold::ChatItem> =
            self.fold.items.iter().filter(|i| matches!(&i.kind, ItemKind::Tool { name, .. } if name == "Task" || name == "Agent")).map(|i| (i.id.as_str(), i)).collect();
        let mut children = Vec::new();
        for item in self.fold.items.iter().filter(|i| calls.contains_key(i.id.as_str())) {
            let ItemKind::Tool { input, result: None, .. } = &item.kind else { continue };
            let mut path = vec![item.id.clone()];
            let mut parent = item.parent_id.clone();
            while let Some(p) = parent.filter(|_| path.len() < 8) {
                path.insert(0, p.clone());
                parent = calls.get(p.as_str()).and_then(|c| c.parent_id.clone());
            }
            // A permission asked from inside a subagent blocks that subagent.
            let waiting = self.permissions.iter().find(|perm| {
                perm.tool_use_id.as_ref().and_then(|t| self.fold.items.iter().find(|i| &i.id == t)).and_then(|i| i.parent_id.as_ref()) == Some(&item.id)
            });
            let title = ["description", "subagent_type"].iter().find_map(|k| input.get(*k).and_then(Value::as_str).filter(|t| !t.trim().is_empty())).map(String::from);
            children.push(AgentChild {
                id: path.join("/"),
                state: if waiting.is_some() { AgentState::Blocked } else { AgentState::Working },
                kind: waiting.map(|p| if p.is_question() { BlockKind::Question } else { BlockKind::Permission }),
                title,
                msg: waiting.map(|p| p.summary()),
            });
        }
        children
    }
}

#[derive(Default)]
struct Carried {
    model: Option<String>,
    permission_mode: Option<String>,
    effort: Option<String>,
}

/// Model, permission mode and effort carried over from a terminal's `claude` command line.
fn carried_options(args: &[String]) -> Carried {
    let mut carried = Carried::default();
    for (i, arg) in args.iter().enumerate() {
        let value = args.get(i + 1).cloned();
        match arg.as_str() {
            "--model" => carried.model = value,
            "--permission-mode" => carried.permission_mode = value.filter(|v| process::PERMISSION_MODES.contains(&v.as_str())),
            "--effort" => carried.effort = value,
            "--dangerously-skip-permissions" => carried.permission_mode = Some("bypassPermissions".into()),
            _ => {}
        }
    }
    carried
}

fn parse_commands(raw: &Value) -> Vec<CommandInfo> {
    raw.as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| {
                    Some(CommandInfo {
                        name: e["name"].as_str()?.to_string(),
                        description: e["description"].as_str().unwrap_or_default().to_string(),
                        argument_hint: e["argumentHint"].as_str().unwrap_or_default().to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_models(raw: &Value) -> Vec<ModelInfo> {
    raw.as_array()
        .map(|entries| {
            entries
                .iter()
                .filter(|e| e["disabled"] != true)
                .filter_map(|e| {
                    let value = e["value"].as_str()?.to_string();
                    Some(ModelInfo {
                        display_name: e["displayName"].as_str().map(String::from).unwrap_or_else(|| value.clone()),
                        value,
                        effort_levels: e["supportedEffortLevels"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}
