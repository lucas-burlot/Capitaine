//! Program Status Protocol (OSC 7501): agents such as Claude Code report their own state in the
//! terminal stream once the terminal answers the `OSC 7501 ; ?` probe.
//! Spec: https://www.superlogical.com/rex/docs/build/program-status
//!
//! Observed with Claude Code 2.1.316:
//!   state=idle:app=claude-code                         prompt waiting for a task
//!   state=working:app=claude-code                      turn in progress
//!   state=working:id=<agentId>:title=<b64>             a subagent (cleared with state=clear:id=…)
//!   state=blocked:kind=question:msg=<b64>              waiting on the user (also permission, auth)
//!   state=done                                         turn finished
//!   state=clear                                        Claude exited

use base64::Engine as _;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

impl AgentState {
    pub const ALL: [AgentState; 5] = [Self::Idle, Self::Working, Self::Done, Self::Blocked, Self::Error];

    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "idle" => Self::Idle,
            "working" => Self::Working,
            "done" => Self::Done,
            "blocked" => Self::Blocked,
            "error" => Self::Error,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Permission,
    Question,
    Auth,
}

impl BlockKind {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "permission" => Self::Permission,
            "question" => Self::Question,
            "auth" => Self::Auth,
            _ => return None,
        })
    }
}

/// What the terminal answers to `OSC 7501 ; ?`: the states and kinds it understands.
pub const QUERY_REPLY: &str = "\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportState {
    State(AgentState),
    Clear,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentReport {
    /// None addresses the program itself; otherwise a child such as a subagent.
    pub id: Option<String>,
    pub state: ReportState,
    pub kind: Option<BlockKind>,
    pub app: Option<String>,
    pub title: Option<String>,
    pub msg: Option<String>,
    pub progress: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentMessage {
    Query,
    Report(AgentReport),
}

const MAX_BODY: usize = 4096;

fn valid_id_segment(segment: &str) -> bool {
    (1..=32).contains(&segment.len())
        && segment.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
}

fn valid_id(id: &str) -> bool {
    let segments: Vec<&str> = id.split('/').collect();
    segments.len() <= 8 && segments.iter().all(|s| valid_id_segment(s))
}

fn decode_base64_text(value: &str) -> Option<String> {
    let padded = format!("{value:=<width$}", width = value.len().div_ceil(4) * 4);
    let bytes = base64::engine::general_purpose::STANDARD.decode(padded).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    if text.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(text)
}

/// Parses the body between `ESC ] 7501 ;` and the terminator. None = ignore.
pub fn parse(body: &str) -> Option<AgentMessage> {
    if body.len() > MAX_BODY {
        return None;
    }
    if body.trim() == "?" {
        return Some(AgentMessage::Query);
    }

    let mut fields: Vec<(&str, &str)> = Vec::new();
    for pair in body.split(':') {
        if let Some(eq) = pair.find('=')
            && eq > 0
        {
            let key = pair[..eq].trim();
            let value = pair[eq + 1..].trim();
            fields.retain(|(k, _)| *k != key);
            fields.push((key, value));
        }
    }
    let get = |key: &str| fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);

    let state = match get("state")? {
        "clear" => ReportState::Clear,
        other => ReportState::State(AgentState::parse(other)?),
    };
    let id = match get("id") {
        Some(id) if valid_id(id) => Some(id.to_string()),
        Some(_) => return None,
        None => None,
    };
    let mut report = AgentReport { id, state, kind: None, app: None, title: None, msg: None, progress: None };
    if state == ReportState::State(AgentState::Blocked) {
        report.kind = get("kind").and_then(BlockKind::parse);
    }
    if let Some(app) = get("app")
        && valid_id_segment(app)
    {
        report.app = Some(app.to_string());
    }
    for key in ["title", "msg"] {
        let Some(raw) = get(key) else { continue };
        let text = decode_base64_text(raw)?;
        if !text.is_empty() {
            if key == "title" {
                report.title = Some(text);
            } else {
                report.msg = Some(text);
            }
        }
    }
    if matches!(state, ReportState::State(AgentState::Working | AgentState::Blocked))
        && let Some(progress) = get("progress").and_then(|p| p.parse::<u8>().ok())
        && progress <= 100
    {
        report.progress = Some(progress);
    }
    Some(AgentMessage::Report(report))
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentChild {
    pub id: String,
    pub state: AgentState,
    pub kind: Option<BlockKind>,
    pub title: Option<String>,
    pub msg: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentSession {
    pub app: String,
    pub state: AgentState,
    pub kind: Option<BlockKind>,
    pub msg: Option<String>,
    pub progress: Option<u8>,
    /// When the current state started.
    pub since: Instant,
    pub children: Vec<AgentChild>,
    /// The agent says what it does (OSC 7501, or a chat). False: only seen running in a terminal
    /// (an agent that doesn't report), so its state isn't known.
    pub tracked: bool,
}

impl AgentSession {
    /// Its state as the interface says it; an agent that doesn't report is only known to run.
    pub fn state_text(&self) -> &'static str {
        if self.tracked { state_label(self.state, self.kind) } else { "Ouvert dans le terminal" }
    }
}

/// Applies one report; returns the new session, or None when the agent is gone.
pub fn apply(session: Option<&AgentSession>, report: &AgentReport, now: Instant) -> Option<AgentSession> {
    let Some(id) = &report.id else {
        let ReportState::State(state) = report.state else { return None };
        let since = match session {
            Some(s) if s.state == state && s.kind == report.kind => s.since,
            _ => now,
        };
        return Some(AgentSession {
            app: report.app.clone().or_else(|| session.map(|s| s.app.clone())).unwrap_or_else(|| "agent".into()),
            state,
            kind: report.kind,
            msg: report.msg.clone(),
            progress: report.progress,
            since,
            children: session.map(|s| s.children.clone()).unwrap_or_default(),
            tracked: true,
        });
    };

    let mut base = session.cloned().unwrap_or_else(|| AgentSession {
        app: report.app.clone().unwrap_or_else(|| "agent".into()),
        state: AgentState::Working,
        kind: None,
        msg: None,
        progress: None,
        since: now,
        children: Vec::new(),
        tracked: true,
    });
    let ReportState::State(state) = report.state else {
        let nested = format!("{id}/");
        base.children.retain(|c| c.id != *id && !c.id.starts_with(&nested));
        return Some(base);
    };
    let child =
        AgentChild { id: id.clone(), state, kind: report.kind, title: report.title.clone(), msg: report.msg.clone() };
    if let Some(existing) = base.children.iter_mut().find(|c| c.id == *id) {
        *existing = child;
    } else {
        insert_child(&mut base.children, child);
    }
    Some(base)
}

/// A nested subagent goes right after its parent's subtree, so the sidebar draws it under its parent.
fn insert_child(children: &mut Vec<AgentChild>, child: AgentChild) {
    let Some(slash) = child.id.rfind('/') else {
        children.push(child);
        return;
    };
    let parent = &child.id[..slash];
    let nested = format!("{parent}/");
    let at = children.iter().rposition(|c| c.id == parent || c.id.starts_with(&nested));
    match at {
        Some(at) => children.insert(at + 1, child),
        None => children.push(child),
    }
}

pub fn display_name(app: &str) -> String {
    if app == "claude-code" {
        return "Claude".into();
    }
    let mut chars = app.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn state_label(state: AgentState, kind: Option<BlockKind>) -> &'static str {
    match state {
        AgentState::Working => "Travaille",
        AgentState::Blocked => match kind {
            Some(BlockKind::Permission) => "Attend ta permission",
            Some(BlockKind::Question) => "Attend ta réponse",
            Some(BlockKind::Auth) => "Connexion requise",
            None => "Attend une action",
        },
        AgentState::Done => "Terminé",
        AgentState::Error => "Erreur",
        AgentState::Idle => "En attente d’une consigne",
    }
}

/// Claude's `msg` repeats what the state label already says ("answer: …", "approve Write: …").
pub fn message_text(msg: &str) -> &str {
    for prefix in ["answer", "approve"] {
        if msg.len() >= prefix.len() && msg[..prefix.len()].eq_ignore_ascii_case(prefix) {
            return msg[prefix.len()..].trim_start_matches(|c: char| c.is_whitespace() || c == ':');
        }
    }
    msg
}

/// Claude prefixes its window title with a spinner/✳ glyph until the terminal answers the probe.
pub fn strip_status_glyph(title: &str) -> &str {
    title
        .trim_start_matches(|c: char| {
            ('\u{2800}'..='\u{28ff}').contains(&c) || "✳✶✻✽✢·*⏺●◯○◉".contains(c) || c.is_whitespace()
        })
        .trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(text: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(text)
    }

    #[test]
    fn parses_query() {
        assert_eq!(parse(" ? "), Some(AgentMessage::Query));
    }

    #[test]
    fn parses_reports() {
        let Some(AgentMessage::Report(r)) = parse("state=idle:app=claude-code") else { panic!() };
        assert_eq!(r.state, ReportState::State(AgentState::Idle));
        assert_eq!(r.app.as_deref(), Some("claude-code"));

        let body = format!("state=blocked:kind=question:msg={}", b64("answer: Lequel ?"));
        let Some(AgentMessage::Report(r)) = parse(&body) else { panic!() };
        assert_eq!(r.kind, Some(BlockKind::Question));
        assert_eq!(message_text(r.msg.as_deref().unwrap()), "Lequel ?");

        // Unpadded base64 is accepted.
        let title = b64("Explore").trim_end_matches('=').to_string();
        let Some(AgentMessage::Report(r)) = parse(&format!("state=working:id=a1:title={title}")) else { panic!() };
        assert_eq!(r.title.as_deref(), Some("Explore"));
        assert_eq!(r.id.as_deref(), Some("a1"));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse("state=sleeping"), None);
        assert_eq!(parse("state=working:id=bad id"), None);
        assert_eq!(parse(&format!("state=working:title={}", b64("a\u{7}b"))), None);
        assert_eq!(parse("state=working:title=***"), None);
    }

    #[test]
    fn tracks_children() {
        let now = Instant::now();
        let report = |body: &str| match parse(body) {
            Some(AgentMessage::Report(r)) => r,
            _ => panic!("{body}"),
        };
        let s = apply(None, &report("state=working:app=claude-code"), now).unwrap();
        let s = apply(Some(&s), &report("state=working:id=a"), now).unwrap();
        let s = apply(Some(&s), &report("state=working:id=b"), now).unwrap();
        let s = apply(Some(&s), &report("state=working:id=a/x"), now).unwrap();
        let ids: Vec<_> = s.children.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["a", "a/x", "b"]);
        let s = apply(Some(&s), &report("state=clear:id=a"), now).unwrap();
        let ids: Vec<_> = s.children.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["b"]);
        assert_eq!(apply(Some(&s), &report("state=clear"), now), None);
    }

    #[test]
    fn strips_glyphs() {
        assert_eq!(strip_status_glyph("✳ Claude Code"), "Claude Code");
        assert_eq!(strip_status_glyph("⠂ Refactor"), "Refactor");
        assert_eq!(display_name("claude-code"), "Claude");
        assert_eq!(display_name("codex"), "Codex");
    }
}
