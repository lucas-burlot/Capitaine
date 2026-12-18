//! The chat as an agent: its status for the sidebar, its subagents, and what a terminal needs
//! to resume it.

use super::*;

impl ChatView {
    /// Why the pane can't switch to a terminal right now.
    pub fn switch_blocker(&self) -> Option<String> {
        let name = self.kind.label();
        if !self.caps.terminal {
            return Some(format!("La conversation avec {name} reste en chat : elle ne passe pas dans un terminal."));
        }
        if matches!(self.status, Status::Working | Status::Starting) {
            return Some(format!(
                "{name} travaille : attends la fin de son tour (ou interromps-le) avant de basculer."
            ));
        }
        if !self.permissions.is_empty() {
            return Some(format!("{name} attend ta réponse : réponds-lui avant de basculer."));
        }
        None
    }

    /// What a terminal needs to carry on this conversation (also what the session file keeps).
    pub fn agent(&self) -> SavedAgent {
        let mut args = Vec::new();
        if !self.caps.claude_options {
            return SavedAgent { kind: self.kind, session_id: self.session_id.clone(), cwd: self.cwd.clone(), args };
        }
        if let Some(model) = &self.model {
            args.extend(["--model".to_string(), model.clone()]);
        }
        if self.permission_mode != "default" {
            args.extend(["--permission-mode".to_string(), self.permission_mode.clone()]);
        }
        if let Some(effort) = &self.effort {
            args.extend(["--effort".to_string(), effort.clone()]);
        }
        SavedAgent { kind: self.kind, session_id: self.session_id.clone(), cwd: self.cwd.clone(), args }
    }

    /// The chat as the sidebar shows agents: like a terminal Claude would report itself. A chat at
    /// rest (or not started yet) is "En attente d’une consigne", so it stays listed.
    pub fn agent_session(&self, previous: Option<&AgentSession>) -> Option<AgentSession> {
        let (state, kind, msg) = if let Some(permission) = self.permissions.first() {
            (
                AgentState::Blocked,
                Some(if permission.is_question() { BlockKind::Question } else { BlockKind::Permission }),
                Some(permission.summary()),
            )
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
        Some(AgentSession {
            app: match self.kind {
                AgentKind::Claude => "claude-code".into(),
                other => other.label().to_lowercase(),
            },
            state,
            kind,
            msg,
            progress: None,
            since,
            children: self.running_subagents(),
            tracked: true,
        })
    }

    /// The subagents still at work: one per Task / Agent call without a result.
    pub(super) fn running_subagents(&self) -> Vec<AgentChild> {
        if !matches!(self.status, Status::Working | Status::Starting) {
            return Vec::new();
        }
        let calls: HashMap<&str, &fold::ChatItem> = self
            .fold
            .items
            .iter()
            .filter(|i| matches!(&i.kind, ItemKind::Tool { name, .. } if name == "Task" || name == "Agent"))
            .map(|i| (i.id.as_str(), i))
            .collect();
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
                perm.tool_use_id
                    .as_ref()
                    .and_then(|t| self.fold.items.iter().find(|i| &i.id == t))
                    .and_then(|i| i.parent_id.as_ref())
                    == Some(&item.id)
            });
            let title = ["description", "subagent_type"]
                .iter()
                .find_map(|k| input.get(*k).and_then(Value::as_str).filter(|t| !t.trim().is_empty()))
                .map(String::from);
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
