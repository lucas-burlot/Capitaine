//! What the end-to-end test (tests/e2e.rs) and the screenshots tool (src/bin/screenshots.rs) drive a
//! chat with and read from it. Built with the `headless` feature only.

use super::*;

impl ChatView {
    /// Adds images to the next message, as if pasted.
    pub fn attach_images(&mut self, images: Vec<(ChatImage, Arc<Image>)>, cx: &mut Context<Self>) {
        self.attach(images, cx);
    }

    /// Replaces what the composer holds, as if typed.
    pub fn set_composer(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |state, cx| state.set_value(text.to_string(), window, cx));
        self.suggestion = 0;
        cx.notify();
    }

    /// What the composer holds.
    pub fn composer_text(&self, cx: &App) -> String {
        self.composer.read(cx).value().to_string()
    }

    /// How many suggestions the composer shows.
    pub fn suggestion_count(&mut self, cx: &mut Context<Self>) -> usize {
        self.suggestions(cx).len()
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
