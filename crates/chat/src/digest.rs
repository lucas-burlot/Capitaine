//! A chat at a glance, for the views outside it (home screen, plan panel): what it waits on, its
//! plan (the last todo list), the files it changed, and where its conversation can go back to.

use std::cell::RefCell;

use super::*;
use fold::ItemKind;
use view::{DENIED, file_edits};

/// The prompt a chat waits on.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingPrompt {
    pub request_id: String,
    /// "Claude veut lancer une commande"…
    pub title: String,
    /// The command, the file, or the question.
    pub detail: String,
    /// A question or a plan to approve: answered in the chat, not with Allow / Refuse.
    pub question: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Todo {
    pub content: String,
    /// "Lance les tests" while it's the step in progress.
    pub active_form: Option<String>,
    pub status: TodoStatus,
}

/// A file Claude changed in this conversation, with the lines its edits added and removed.
#[derive(Clone, Debug, PartialEq)]
pub struct FileEdit {
    /// Relative to the chat's folder when inside it.
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

/// One of your messages: where "Revenir ici" takes the conversation (and the files) back to.
#[derive(Clone, Debug, PartialEq)]
pub struct Checkpoint {
    pub uuid: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatDigest {
    pub prompt: Option<PendingPrompt>,
    pub todos: Vec<Todo>,
    pub edits: Vec<FileEdit>,
    /// The start of Claude's last answer.
    pub last_text: Option<String>,
    pub checkpoints: Vec<Checkpoint>,
    pub model: Option<String>,
    pub permission_mode: String,
}

impl ChatDigest {
    pub fn todos_done(&self) -> usize {
        self.todos.iter().filter(|t| t.status == TodoStatus::Completed).count()
    }

    /// The step at work, as Claude words it.
    pub fn current_step(&self) -> Option<String> {
        self.todos
            .iter()
            .find(|t| t.status == TodoStatus::InProgress)
            .map(|t| t.active_form.clone().unwrap_or_else(|| t.content.clone()))
    }

    pub fn lines_added(&self) -> usize {
        self.edits.iter().map(|e| e.added).sum()
    }

    pub fn lines_removed(&self) -> usize {
        self.edits.iter().map(|e| e.removed).sum()
    }
}

/// What a digest was made from: the conversation's revision and length, the prompts and the mode.
type DigestKey = (u64, usize, usize);

thread_local! {
    /// The last digest of each chat, by entity, with what it was made from.
    static CACHE: RefCell<HashMap<EntityId, (DigestKey, ChatDigest)>> = RefCell::new(HashMap::new());
}

fn snippet(text: &str, max: usize) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let line = line.trim_start_matches(['#', '*', '-', '>', ' ']).replace("**", "").replace('`', "");
    if line.chars().count() > max { format!("{}…", line.chars().take(max - 1).collect::<String>()) } else { line }
}

impl ChatView {
    /// What this chat shows outside itself; computed again only when the conversation changed.
    pub fn digest(&self, cx: &Context<Self>) -> ChatDigest {
        let key =
            (self.fold.revision(), self.fold.items.len(), self.permissions.len() * 1000 + self.permission_mode.len());
        let id = cx.entity_id();
        if let Some(found) = CACHE.with(|c| c.borrow().get(&id).filter(|(k, _)| *k == key).map(|(_, d)| d.clone())) {
            return found;
        }
        let digest = self.make_digest();
        CACHE.with(|c| c.borrow_mut().insert(id, (key, digest.clone())));
        digest
    }

    fn make_digest(&self) -> ChatDigest {
        let mut todos = Vec::new();
        let mut edits: Vec<FileEdit> = Vec::new();
        let mut last_text = None;
        let mut checkpoints = Vec::new();
        for item in &self.fold.items {
            match &item.kind {
                ItemKind::Tool { name, input, result, .. } if item.parent_id.is_none() || name != "TodoWrite" => {
                    if name == "TodoWrite" {
                        todos = parse_todos(input);
                    }
                    let refused = result.as_ref().is_some_and(|r| r.is_error || r.text.contains(DENIED));
                    if let (Some(changes), false) = (file_edits(name, input), refused) {
                        let Some(path) = input.get("file_path").and_then(Value::as_str) else { continue };
                        let path = tools::short_path(path, &self.cwd).trim_start_matches("./").to_string();
                        let (mut added, mut removed) = (0, 0);
                        for (before, after) in changes {
                            let diff = similar::TextDiff::from_lines(&before, &after);
                            for change in diff.iter_all_changes() {
                                match change.tag() {
                                    similar::ChangeTag::Insert => added += 1,
                                    similar::ChangeTag::Delete => removed += 1,
                                    similar::ChangeTag::Equal => {}
                                }
                            }
                        }
                        match edits.iter_mut().find(|e| e.path == path) {
                            Some(e) => {
                                e.added += added;
                                e.removed += removed;
                            }
                            None => edits.push(FileEdit { path, added, removed }),
                        }
                    }
                }
                ItemKind::Text { text, .. } if item.parent_id.is_none() && !text.trim().is_empty() => {
                    last_text = Some(snippet(text, 160));
                }
                ItemKind::User { text, uuid: Some(uuid), state: fold::UserState::Sent, .. }
                    if item.parent_id.is_none() && !text.trim().is_empty() =>
                {
                    checkpoints.push(Checkpoint { uuid: uuid.clone(), text: snippet(text, 80) });
                }
                ItemKind::Command { name, .. } if name == "clear" => {
                    // A new conversation: what came before can't be gone back to.
                    checkpoints.clear();
                    todos.clear();
                }
                _ => {}
            }
        }
        let prompt = self.permissions.first().map(|p| PendingPrompt {
            request_id: p.request_id.clone(),
            title: match p.tool_name.as_str() {
                "AskUserQuestion" => "Claude te pose une question".into(),
                "ExitPlanMode" => "Claude propose un plan".into(),
                other => tools::permission_title(other),
            },
            detail: match p.tool_name.as_str() {
                "AskUserQuestion" => p.input["questions"][0]["question"].as_str().unwrap_or_default().to_string(),
                _ => {
                    let display = tools::display(&p.tool_name, &p.input, &self.cwd);
                    p.input.get("command").and_then(Value::as_str).map(String::from).unwrap_or(display.detail)
                }
            },
            question: p.is_question(),
        });
        ChatDigest {
            prompt,
            todos,
            edits,
            last_text,
            checkpoints,
            model: self.active_model.clone().or(self.model.clone()),
            permission_mode: self.permission_mode.clone(),
        }
    }

    /// Sends a message, as if typed and sent.
    pub fn send(&mut self, text: &str, cx: &mut Context<Self>) {
        self.send_with(text, Vec::new(), cx);
    }

    /// Answers a pending prompt from outside the chat: allow it as is, or refuse it.
    pub fn answer_prompt(&mut self, request_id: &str, allow: bool, cx: &mut Context<Self>) {
        let Some(permission) = self.permissions.iter().find(|p| p.request_id == request_id).cloned() else { return };
        let response = if allow {
            json!({"behavior": "allow", "updatedInput": permission.input})
        } else {
            json!({"behavior": "deny", "message": DENIED})
        };
        self.answer_permission(&permission.request_id, response, cx);
    }

    /// Answers the first pending prompt: allow it as is, or refuse it.
    pub fn answer_first(&mut self, allow: bool, cx: &mut Context<Self>) {
        if let Some(first) = self.permissions.first().map(|p| p.request_id.clone()) {
            self.answer_prompt(&first, allow, cx);
        }
    }
}

fn parse_todos(input: &Map<String, Value>) -> Vec<Todo> {
    input
        .get("todos")
        .and_then(Value::as_array)
        .map(|todos| {
            todos
                .iter()
                .filter_map(|t| {
                    Some(Todo {
                        content: t["content"].as_str()?.to_string(),
                        active_form: t["activeForm"].as_str().map(String::from),
                        status: match t["status"].as_str() {
                            Some("completed") => TodoStatus::Completed,
                            Some("in_progress") => TodoStatus::InProgress,
                            _ => TodoStatus::Pending,
                        },
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's own `test` macro would shadow Rust's.
    use super::{ChatDigest, parse_todos, snippet};
    use serde_json::json;

    #[test]
    fn reads_todos() {
        let input = json!({"todos": [
            {"content": "Lire", "status": "completed", "activeForm": "Lit"},
            {"content": "Corriger", "status": "in_progress", "activeForm": "Corrige"},
            {"content": "Tester", "status": "pending"},
        ]});
        let todos = parse_todos(input.as_object().unwrap());
        let digest = ChatDigest { todos, ..Default::default() };
        assert_eq!(digest.todos_done(), 1);
        assert_eq!(digest.current_step().as_deref(), Some("Corrige"));
        assert_eq!(snippet("## Titre\n\nsuite", 40), "Titre");
        assert_eq!(snippet("abcdefghij", 5), "abcd…");
        assert_eq!(snippet("Les **42 tests** passent, `cargo test`.", 80), "Les 42 tests passent, cargo test.");
    }
}
