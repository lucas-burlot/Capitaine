//! "Revenir ici": back to just before one of your messages. Claude Code restores the files it changed
//! since (from the copies it keeps, `rewind_files`), the conversation resumes from the record before
//! the message (`--resume-session-at`), and the message comes back in the composer, to send again or
//! rewrite.

use super::*;

impl ChatView {
    pub fn rewind_to(&mut self, uuid: &str, cx: &mut Context<Self>) {
        if matches!(self.status, Status::Working | Status::Starting) {
            return self.notice(Tone::Warning, "Claude travaille : interromps-le avant de revenir en arrière.", cx);
        }
        let Some(session) = self.session_id.clone() else {
            return self.notice(Tone::Warning, "Rien à quoi revenir : la conversation n’a pas encore commencé.", cx);
        };
        let row = format!("user:{uuid}");
        let Some(text) = self.fold.items.iter().find(|i| i.id == row).and_then(|i| match &i.kind {
            ItemKind::User { text, .. } => Some(text.clone()),
            _ => None,
        }) else {
            return;
        };
        let uuid = uuid.to_string();
        self.control(json!({"subtype": "rewind_files", "user_message_id": uuid}), cx, move |this, answer, cx| {
            let files = match answer {
                Ok(_) => "Les fichiers sont revenus à leur état d’alors.".to_string(),
                Err(error) => format!("Fichiers laissés tels quels ({error})."),
            };
            let Some(parent) = history::parent_of(&session, &uuid, &text) else {
                return this.notice(
                    Tone::Warning,
                    &format!("{files} La conversation n’a pas pu revenir en arrière."),
                    cx,
                );
            };
            this.stop();
            this.fold.truncate_from(&row);
            match parent {
                Some(parent) => this.resume_at = Some(parent),
                // Back to the very first message: a new conversation.
                None => this.session_id = None,
            }
            this.permissions.clear();
            this.status = Status::New;
            this.draft = Some(text.clone());
            this.notice(
                Tone::Info,
                &format!("Revenu avant « {} ». {files} Ton message est dans la zone de saisie.", short(&text)),
                cx,
            );
            this.ensure_started(cx);
            cx.emit(ChatViewEvent::StatusChanged);
            this.flush(cx);
        });
    }

    /// The message gone back to, put back in the composer.
    pub(crate) fn apply_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.draft.take() {
            self.composer.update(cx, |state, cx| state.set_value(text, window, cx));
            self.focus(window, cx);
        }
    }
}

fn short(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() > 48 {
        format!("{}…", line.chars().take(47).collect::<String>())
    } else {
        line.to_string()
    }
}
