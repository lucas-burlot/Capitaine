//! A coding agent as a chat: transcript, pending prompts and composer, in a pane of the workspace.
//! Claude Code runs as `claude -p` in stream-json (`process`, `claude`); the other agents speak the
//! Agent Client Protocol (`acp`, `acp_chat`). Both fold into the same rows, and the interface
//! branches on what the agent can do (`Capabilities`), never on its name.

pub mod acp;
pub mod digest;
mod find;
// What the end-to-end test and the screenshots tool drive a chat with.
pub mod fold;
pub mod history;
#[cfg(feature = "headless")]
mod hooks;
pub mod images;
pub mod links;
pub mod mentions;
pub mod process;
pub mod tools;

mod acp_chat;
mod agent;
mod claude;
mod messages;
mod options;
mod rewind;
mod view;

use options::carried_options;

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use serde_json::{Map, Value, json};

use agents::sessions::SavedAgent;
use agents::status::{AgentChild, AgentSession, AgentState, BlockKind};
use fold::{ChatFold, ChatImage, ItemKind, Signals, Tone};
pub use mentions::Terminals;
use process::{ChatEvent, ChatProcess};
use store::session::AgentKind;
use store::settings::AgentSettings;

gpui_kit::actions!(chat, [FindInChat]);

/// The chat's shortcuts: Ctrl/⌘+F searches the conversation.
pub fn init(cx: &mut App) {
    let key = if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" };
    cx.bind_keys([KeyBinding::new(key, FindInChat, Some("Chat"))]);
}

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
    /// Who asks: the agent's name.
    pub agent: &'static str,
}

impl Permission {
    fn is_question(&self) -> bool {
        self.tool_name == "AskUserQuestion" || self.tool_name == "ExitPlanMode"
    }

    /// One line for the sidebar and the notification: what Claude is waiting on.
    fn summary(&self) -> String {
        match self.tool_name.as_str() {
            "AskUserQuestion" => return format!("{} te pose une question", self.agent),
            "ExitPlanMode" => return format!("{} propose un plan", self.agent),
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

/// What the chat offers, by what its agent can do.
#[derive(Clone, Copy, Debug)]
pub struct Capabilities {
    /// "Revenir ici": the conversation and the files back to before a message.
    pub rewind: bool,
    /// The same conversation goes on in a terminal (chat ↔ terminal).
    pub terminal: bool,
    /// Claude's own model, permission mode and effort pickers; the others offer theirs (ACP choices).
    pub claude_options: bool,
}

impl Capabilities {
    pub fn of(kind: AgentKind) -> Self {
        let claude = kind.is_claude();
        Self { rewind: claude, terminal: claude, claude_options: claude }
    }
}

/// Where the chat starts from.
pub struct ChatOptions {
    pub cwd: String,
    pub agent: Option<SavedAgent>,
    /// Don't start Claude before this: the terminal's Claude must be gone first.
    pub not_before: Option<Instant>,
}

pub struct ChatView {
    /// The agent the chat runs.
    pub kind: AgentKind,
    pub caps: Capabilities,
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
    /// The ACP agent, for the agents other than Claude.
    acp: Option<Arc<acp::AcpProcess>>,
    acp_state: acp_chat::AcpChat,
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
    /// Finished turns whose work is shown (`steps:<first row id>`); the others show their answer.
    open_steps: HashSet<String>,
    open_tools: HashSet<String>,
    /// The permission being refused, and what to tell Claude instead.
    refusing: Option<(String, Entity<InputState>)>,
    question_picks: HashMap<(String, usize), Vec<String>>,
    question_other: HashMap<(String, usize), Entity<InputState>>,
    plan_feedback: Option<(String, Entity<InputState>)>,
    confirming_bypass: bool,
    suggestion: usize,
    /// The composer's text when Échap closed its suggestions: they stay closed until it changes.
    suggestions_closed: Option<String>,
    project_files: Option<Vec<String>>,
    /// What the `@commit:`, `@diff:` and `@issue:` completions list, read once per message.
    mention_lists: view::MentionLists,
    /// The project's terminals, for `@terminal` (the workspace hands them over).
    terminals: Option<Rc<dyn Terminals>>,
    /// Messages sent, in order, until they reach Claude: (uuid, content), the content None while
    /// their mentions are being read.
    outbox: VecDeque<(String, Option<Value>)>,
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
    /// The next start resumes the conversation just after this record ("Revenir ici").
    resume_at: Option<String>,
    /// Text to put back in the composer at the next frame (a message gone back to).
    draft: Option<String>,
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
        let kind = options.agent.as_ref().map(|a| a.kind).unwrap_or_default();
        let name = kind.label();
        let carried = options.agent.as_ref().map(|a| carried_options(&a.args)).unwrap_or_default();
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 12)
                .submit_on_enter(true)
                .placeholder(format!("Écris à {name}…  ( / pour les commandes, @ pour un fichier, @diff, @issue… )"))
        });
        let mut subscriptions =
            vec![cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| match event {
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
        // The message field binds ↑ ↓ Tab Échap itself (cursor, indent) before any listener of the
        // chat hears them: while the suggestions are open, they're taken before it.
        let chat = cx.entity().downgrade();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            let _ = chat.update(cx, |this, cx| this.suggestion_key(&event.keystroke, window, cx));
        }));
        let session_id = options.agent.as_ref().and_then(|a| a.session_id.clone());
        let list = ListState::new(0, ListAlignment::Bottom, px(800.));
        list.set_follow_mode(FollowMode::Tail);
        let mut this = Self {
            kind,
            caps: Capabilities::of(kind),
            cwd: options
                .agent
                .as_ref()
                .map(|a| a.cwd.clone())
                .filter(|d| store::paths::is_dir(d))
                .unwrap_or(options.cwd),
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
            acp: None,
            acp_state: Default::default(),
            not_before: options.not_before,
            titled: false,
            focus,
            composer,
            list,
            block_keys: Vec::new(),
            blocks: Vec::new(),
            open_groups: HashSet::new(),
            open_steps: HashSet::new(),
            open_tools: HashSet::new(),
            refusing: None,
            question_picks: HashMap::new(),
            question_other: HashMap::new(),
            plan_feedback: None,
            confirming_bypass: false,
            suggestion: 0,
            suggestions_closed: None,
            project_files: None,
            mention_lists: Default::default(),
            terminals: None,
            outbox: VecDeque::new(),
            composer_placeholder: SharedString::default(),
            attachments: Vec::new(),
            drawn_images: HashMap::new(),
            lightbox: None,
            find: None,
            linked: HashMap::new(),
            resume_at: None,
            draft: None,
            _subscriptions: subscriptions,
            _tasks: Vec::new(),
        };
        // Claude's conversation is read from its file; an ACP agent reads it back itself (`session/load`).
        if let Some(id) = session_id.filter(|_| kind.is_claude()) {
            this.load_history(id, cx);
        }
        this
    }

    /// The agent's name, as the interface says it.
    pub fn agent_name(&self) -> &'static str {
        self.kind.label()
    }

    /// The pane was shown: the agent starts then (restored background tabs stay idle until looked at).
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

    /// Where `@terminal` reads from: the project's terminals.
    pub fn set_terminals(&mut self, terminals: Rc<dyn Terminals>) {
        self.terminals = Some(terminals);
    }
}
