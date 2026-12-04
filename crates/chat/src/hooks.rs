//! What the end-to-end test (tests/e2e.rs) and the screenshots tool (src/bin/screenshots.rs) drive a
//! chat with and read from it. Built with the `headless` feature only.

use super::*;

impl ChatView {
    /// Sends a message, as if typed and sent.
    pub fn send(&mut self, text: &str, cx: &mut Context<Self>) {
        self.send_with(text, Vec::new(), cx);
    }

    /// Answers the first pending prompt: allow it as is, or refuse it.
    pub fn answer_first(&mut self, allow: bool, cx: &mut Context<Self>) {
        let Some(first) = self.permissions.first().cloned() else { return };
        let response = if allow {
            json!({"behavior": "allow", "updatedInput": first.input})
        } else {
            json!({"behavior": "deny", "message": "L’utilisateur a refusé cette action."})
        };
        self.answer_permission(&first.request_id, response, cx);
    }

    /// Adds images to the next message, as if pasted.
    pub fn attach_images(&mut self, images: Vec<(ChatImage, Arc<Image>)>, cx: &mut Context<Self>) {
        self.attach(images, cx);
    }

    /// Sends what the composer holds (Enter).
    pub fn submit_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit(window, cx);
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
        self.fold
            .items
            .iter()
            .filter_map(|i| if let ItemKind::User { images, .. } = &i.kind { Some(images.len()) } else { None })
            .collect()
    }

    /// Ctrl+F with `query` typed.
    pub fn search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
        self.set_find_query(query, window, cx);
    }
}
