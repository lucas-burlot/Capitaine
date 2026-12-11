//! Drawing the chat: the transcript (a virtual list of blocks), tool calls, diffs, the pending
//! permission prompts and the composer with its pickers.

use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Escape, Input, InputState, Textarea};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::{Map, Value, json};

use std::collections::HashSet;
use std::sync::Arc;

use super::fold::{ChatImage, ChatItem, ItemKind, Outcome, Tone, UserState};
use super::images;
use super::tools;
use super::{ChatView, ChatViewEvent, Permission, Status};
use store::settings::{PERMISSION_MODES, mode_label};
use ui::widgets::{ButtonTone, button, kbd};
use ui::{icons, theme};

mod attachments;
mod composer;
mod permissions;
mod transcript;

pub(crate) use composer::quote_mention;
pub(crate) use transcript::file_edits;
pub use transcript::{blocks_of, diff_view};
use transcript::{markdown, pre};

pub(crate) const DENIED: &str = "L’utilisateur a refusé cette action.";
const MAX_OUTPUT_CHARS: usize = 20_000;
const MAX_DIFF_LINES: usize = 400;

/// One entry of the transcript list: a row, or a run of tool calls folded into one line.
#[derive(Clone, Debug)]
pub enum Block {
    Row(usize),
    /// Claude's text on the way to its answer, quieter than the answer itself.
    Aside(usize),
    Group {
        id: String,
        items: Vec<usize>,
    },
    /// A finished turn's work before its answer (texts, tool calls, thinking), on one line that
    /// opens; when open, the rows follow it in the list. `turn` is the turn's end row, when there's
    /// one (not in a conversation read back from its history).
    Steps {
        id: String,
        items: Vec<usize>,
        turn: Option<usize>,
        open: bool,
    },
}

impl Block {
    /// What the block shows, as (id, revision) pairs: it's redrawn when one changes.
    pub fn key(&self, items: &[ChatItem]) -> Vec<(String, u64)> {
        let indexes: Vec<usize> = match self {
            Block::Row(i) | Block::Aside(i) => vec![*i],
            Block::Group { items, .. } => items.clone(),
            Block::Steps { items, turn, .. } => items.iter().chain(turn).copied().collect(),
        };
        let mut key: Vec<(String, u64)> = indexes.iter().map(|i| (items[*i].id.clone(), items[*i].rev)).collect();
        match self {
            Block::Aside(_) => key.push(("aside".into(), 0)),
            Block::Steps { open, .. } => key.push(("steps".into(), *open as u64)),
            _ => {}
        }
        // A subagent's rows redraw the Task call that holds them.
        for i in &indexes {
            let id = &items[*i].id;
            let nested = items.iter().filter(|c| c.parent_id.as_ref() == Some(id)).map(|c| c.rev).max().unwrap_or(0);
            if nested > 0 {
                key.push((format!("{id}/children"), nested));
            }
        }
        key
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_draft(window, cx);
        let empty = self.fold.items.is_empty();
        let working = self.status == Status::Working;
        let permissions = self.permissions.clone();
        let cards: Vec<AnyElement> =
            permissions.iter().enumerate().map(|(i, p)| self.render_permission(p, i == 0, window, cx)).collect();
        let composer = self.render_composer(window, cx);
        let exited = (self.status == Status::Exited).then(|| self.error.clone()).flatten();
        let list =
            list(self.list.clone(), cx.processor(|this, ix, window, cx| this.render_block(ix, window, cx))).size_full();
        let suggestions = self.suggestions(cx).len();

        div()
            .id("chat")
            .key_context("Chat")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::fg())
            .on_drop(cx.listener(|this, paths: &ui::drag::DraggedPaths, window, cx| {
                let mentions: Vec<String> = paths
                    .0
                    .iter()
                    .map(|p| format!("@{}", quote_mention(&tools::short_path(&p.to_string_lossy(), &this.cwd))))
                    .collect();
                this.insert(&mentions.join(" "), window, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                // Images go along with the message; other files are mentioned.
                let (pictures, others): (Vec<_>, Vec<_>) =
                    paths.paths().iter().partition(|p| images::format_of_path(p).is_some());
                let attached: Vec<_> = pictures.iter().filter_map(|p| images::from_path(p)).collect();
                let refused = pictures.len() - attached.len();
                this.attach(attached, cx);
                if refused > 0 {
                    this.notice(Tone::Warning, &format!("{refused} image(s) ignorée(s) : 5 Mo au plus."), cx);
                }
                let mentions: Vec<String> = others
                    .iter()
                    .map(|p| format!("@{}", quote_mention(&tools::short_path(&p.to_string_lossy(), &this.cwd))))
                    .collect();
                if mentions.is_empty() {
                    this.focus(window, cx);
                } else {
                    this.insert(&mentions.join(" "), window, cx);
                }
            }))
            // Keys for the first pending prompt and the suggestions, before the composer reads them.
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if this.find_focused(window, cx) {
                    return;
                }
                let key = event.keystroke.key.as_str();
                let plain = !event.keystroke.modifiers.modified();
                if suggestions > 0 && plain && (key == "up" || key == "down" || key == "tab") {
                    if key == "tab" {
                        this.accept_suggestion(window, cx);
                    } else if key == "up" {
                        this.suggestion = this.suggestion.saturating_sub(1);
                    } else {
                        this.suggestion = (this.suggestion + 1).min(suggestions - 1);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                let composer_empty = this.composer.read(cx).value().trim().is_empty();
                if let Some(first) = this.permissions.first().cloned()
                    && plain
                    && composer_empty
                    && this.refusing.is_none()
                    && !matches!(first.tool_name.as_str(), "AskUserQuestion")
                {
                    if key == "enter" {
                        let response = json!({"behavior": "allow", "updatedInput": first.input});
                        this.answer_permission(&first.request_id, response, cx);
                        if first.tool_name == "ExitPlanMode" && this.permission_mode == "plan" {
                            this.set_permission_mode("default", cx);
                        }
                        cx.stop_propagation();
                        return;
                    }
                    if key == "escape" && first.tool_name != "ExitPlanMode" {
                        this.start_refusing(&first.request_id, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                }
                if key == "escape" && plain && this.status == Status::Working && this.permissions.is_empty() {
                    this.interrupt(cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.lightbox.take().is_some() || this.refusing.take().is_some() {
                    cx.notify();
                } else if this.find.is_some() {
                    this.close_find(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &super::FindInChat, window, cx| this.open_find(window, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .when(!empty, |d| d.child(ui::widgets::vertical_scrollbar("chat-scrollbar", &self.list)))
                    .when(empty, |d| d.child(self.render_empty()))
                    .children(self.render_find(cx)),
            )
            // While Claude waits on you, the cards say so: no "working" line above them.
            .when_some(
                self.activity.clone().or((working && self.permissions.is_empty()).then(String::new)),
                |d, activity| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .pb_1()
                            .max_w(px(920.))
                            .w_full()
                            .mx_auto()
                            .text_size(px(12.))
                            .text_color(theme::muted())
                            .child(Spinner::new().xsmall().color(theme::working()))
                            .child(if activity.is_empty() { "Claude travaille…".to_string() } else { activity }),
                    )
                },
            )
            .when(!cards.is_empty(), |d| {
                d.child(
                    div()
                        .id("permission-cards")
                        .max_h(relative(0.6))
                        .overflow_y_scroll()
                        .flex_shrink_0()
                        .px_6()
                        .pb_2()
                        .child(div().max_w(px(920.)).w_full().mx_auto().flex().flex_col().gap_2().children(cards)),
                )
            })
            .when(self.confirming_bypass, |d| d.child(self.render_bypass_confirm(cx)))
            .when_some(exited, |d, error| {
                d.child(
                    div()
                        .mx_4()
                        .mb_2()
                        .flex()
                        .items_center()
                        .gap_3()
                        .rounded_md()
                        .border_1()
                        .border_color(theme::danger().opacity(0.3))
                        .px_3()
                        .py_2()
                        .text_size(px(12.))
                        .child(div().flex_1().text_color(theme::danger_text()).child(error))
                        .child(
                            button("restart", "Relancer", ButtonTone::Secondary)
                                .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
                        ),
                )
            })
            .child(composer)
            .when_some(self.lightbox.clone(), |d, image| d.child(self.render_lightbox(image, cx)))
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's own `test` macro would shadow Rust's.
    use super::composer::fuzzy_score;
    use super::{Block, blocks_of};
    use crate::fold::ChatFold;
    use serde_json::json;

    #[test]
    fn groups_tool_runs() {
        let mut fold = ChatFold::default();
        fold.apply(&[
            json!({"type": "assistant", "message": {"id": "a", "content": [{"type": "text", "text": "Je regarde."}]}}),
            json!({"type": "assistant", "message": {"id": "b", "content": [{"type": "tool_use", "id": "t1", "name": "Read", "input": {}}]}}),
            json!({"type": "assistant", "message": {"id": "c", "content": [{"type": "tool_use", "id": "t2", "name": "Bash", "input": {}}]}}),
            json!({"type": "assistant", "message": {"id": "d", "content": [{"type": "text", "text": "Fini."}]}}),
            json!({"type": "assistant", "message": {"id": "e", "content": [{"type": "tool_use", "id": "t3", "name": "Read", "input": {}}]}}),
        ]);
        let blocks = blocks_of(&fold.items, &Default::default());
        // Still going: everything shows, the texts before the last one quieter.
        assert!(matches!(blocks[0], Block::Aside(0)));
        assert!(matches!(&blocks[1], Block::Group { items, .. } if items == &vec![1, 2]));
        assert!(matches!(blocks[2], Block::Row(3)));
        assert!(matches!(blocks[3], Block::Row(4)));
        assert_eq!(fuzzy_score("src/chat/fold.rs", "fold"), Some(9));
        assert!(fuzzy_score("src/main.rs", "xyz").is_none());
    }

    fn finished_turn() -> ChatFold {
        let mut fold = ChatFold::default();
        fold.apply(&[
            json!({"type": "assistant", "message": {"id": "a", "content": [{"type": "text", "text": "Je regarde."}]}}),
            json!({"type": "assistant", "message": {"id": "b", "content": [{"type": "tool_use", "id": "t1", "name": "Read", "input": {}}]}}),
            json!({"type": "assistant", "message": {"id": "c", "content": [{"type": "text", "text": "Je corrige."}]}}),
            json!({"type": "assistant", "message": {"id": "d", "content": [{"type": "tool_use", "id": "t2", "name": "Edit", "input": {}}]}}),
            json!({"type": "assistant", "message": {"id": "e", "content": [{"type": "text", "text": "Corrigé."}]}}),
            json!({"type": "result", "num_turns": 1, "duration_ms": 1200}),
        ]);
        fold
    }

    #[test]
    fn a_finished_turn_folds_its_work_before_the_answer() {
        let fold = finished_turn();
        let blocks = blocks_of(&fold.items, &Default::default());
        assert_eq!(blocks.len(), 2, "{blocks:?}");
        assert!(
            matches!(&blocks[0], Block::Steps { items, turn: Some(5), open: false, .. } if items == &vec![0, 1, 2, 3])
        );
        assert!(matches!(blocks[1], Block::Row(4)));

        // Opened: the work follows its line, Claude's texts on the way quieter than the answer.
        let Block::Steps { id, .. } = &blocks[0] else { unreachable!() };
        let blocks = blocks_of(&fold.items, &[id.clone()].into());
        assert!(matches!(blocks[0], Block::Steps { open: true, .. }));
        assert!(matches!(blocks[1], Block::Aside(0)));
        assert!(matches!(blocks[2], Block::Row(1)));
        assert!(matches!(blocks[3], Block::Aside(2)));
        assert!(matches!(blocks[4], Block::Row(3)));
        assert!(matches!(blocks[5], Block::Row(4)));
        assert_eq!(blocks.len(), 6);
    }

    #[test]
    fn a_turn_without_tools_stays_as_it_is() {
        let mut fold = ChatFold::default();
        fold.apply(&[
            json!({"type": "assistant", "message": {"id": "a", "content": [{"type": "text", "text": "Bonjour."}]}}),
            json!({"type": "result", "num_turns": 1, "duration_ms": 800}),
        ]);
        let blocks = blocks_of(&fold.items, &Default::default());
        assert!(matches!(blocks[0], Block::Row(0)));
        assert!(matches!(blocks[1], Block::Row(1)));
    }
}
