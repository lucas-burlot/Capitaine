//! What is dragged between views: files from the explorer, dropped on a terminal or a chat.

use std::path::PathBuf;

use gpui_kit::*;

use crate::theme;

/// Paths dragged out of the explorer, dropped on a terminal or a chat.
#[derive(Clone)]
pub struct DraggedPaths(pub Vec<PathBuf>);

impl Render for DraggedPaths {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let label = match self.0.as_slice() {
            [one] => one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            many => format!("{} éléments", many.len()),
        };
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme::panel_2())
            .border_1()
            .border_color(theme::accent().opacity(0.5))
            .text_size(px(12.))
            .text_color(theme::fg())
            .child(label)
    }
}
