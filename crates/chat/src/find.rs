//! Find bar over the chat (Ctrl/⌘+F): every match of the
//! messages shown is highlighted, Enter / Maj+Entrée step through them and the list scrolls to each.
//!
//! While the bar is open, each message is drawn from a `TextViewState` of its own: the matches are
//! looked for in the text it renders (what the eye reads, without the Markdown marks) and painted
//! as range highlights. Folded tool groups keep their steps to themselves.

use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::text::{RangeHighlight, RenderedText, TextView, TextViewState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::ChatView;
use super::fold::ItemKind;
use super::view::Block;
use ui::{icons, theme};

const MAX_MATCHES: usize = 1000;

struct FindDoc {
    state: Entity<TextViewState>,
    /// The text last searched: a change of it (a parse landing) searches again.
    searched: Option<RenderedText>,
    _observer: Subscription,
}

struct Match {
    block: usize,
    item: String,
    range: Range<usize>,
}

pub(super) struct ChatFind {
    input: Entity<InputState>,
    docs: HashMap<String, FindDoc>,
    matches: Vec<Match>,
    current: usize,
    refresh_queued: bool,
    _subscription: Subscription,
}

/// Where `query` occurs in `text`, ignoring case where lowercasing keeps the byte offsets.
fn occurrences(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let lower = text.to_lowercase();
    let (hay, needle) =
        if lower.len() == text.len() { (lower, query.to_lowercase()) } else { (text.to_string(), query.to_string()) };
    hay.match_indices(&needle).map(|(at, m)| at..at + m.len()).collect()
}

impl ChatView {
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            let input = find.input.clone();
            input.update(cx, |state, cx| {
                state.focus(window, cx);
                state.select_all(window, cx);
            });
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Rechercher dans le chat"));
        input.update(cx, |state, cx| state.focus(window, cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                if let Some(find) = &mut this.find {
                    find.current = 0;
                }
                this.refresh_find(cx);
            }
            InputEvent::PressEnter { shift, .. } => this.step_find(if *shift { -1 } else { 1 }, cx),
            _ => {}
        });
        self.find = Some(ChatFind {
            input,
            docs: HashMap::new(),
            matches: Vec::new(),
            current: 0,
            refresh_queued: false,
            _subscription: subscription,
        });
        self.refresh_find(cx);
    }

    #[cfg(feature = "headless")]
    pub(super) fn set_find_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            let input = find.input.clone();
            input.update(cx, |state, cx| state.set_value(query.to_string(), window, cx));
        }
        self.refresh_find(cx);
    }

    #[cfg(feature = "headless")]
    /// Matches found by the open find bar (the end-to-end test).
    pub fn search_matches(&self) -> usize {
        self.find.as_ref().map(|f| f.matches.len()).unwrap_or(0)
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            self.focus(window, cx);
            cx.notify();
        }
    }

    /// The state a message is drawn from while the bar is open.
    pub(super) fn find_view(&self, item_id: &str) -> Option<TextView> {
        let doc = self.find.as_ref()?.docs.get(item_id)?;
        Some(TextView::new(&doc.state))
    }

    /// Searches again once the current update is over (a parse landing, the transcript changing).
    pub(super) fn queue_find_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        if find.refresh_queued {
            return;
        }
        find.refresh_queued = true;
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| this.refresh_find(cx));
        })
        .detach();
    }

    /// The bar has the keyboard: the chat's own keys (Enter allows, Escape interrupts) stand aside.
    pub(super) fn find_focused(&self, window: &Window, cx: &App) -> bool {
        self.find.as_ref().is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn refresh_find(&mut self, cx: &mut Context<Self>) {
        // The messages drawn, in order.
        let mut messages: Vec<(usize, String, String)> = Vec::new();
        let rows: Vec<(usize, usize)> = self
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(b, block)| if let Block::Row(i) = block { Some((b, *i)) } else { None })
            .collect();
        for (block_ix, i) in rows {
            let item = &self.fold.items[i];
            let searchable = matches!(&item.kind, ItemKind::User { text, .. } | ItemKind::Text { text, .. } if !text.trim().is_empty());
            if searchable {
                let id = item.id.clone();
                messages.push((block_ix, id, self.display_text(i)));
            }
        }
        let entity = cx.weak_entity();
        let Some(find) = &mut self.find else { return };
        find.refresh_queued = false;
        let query = find.input.read(cx).value().to_string();
        find.docs.retain(|id, _| messages.iter().any(|(_, m, _)| m == id));
        for (_, id, text) in &messages {
            match find.docs.get(id) {
                Some(doc) => doc.state.update(cx, |state, cx| state.set_text(text, cx)),
                None => {
                    let state = cx.new(|cx| TextViewState::markdown(text, cx).selectable(true));
                    let entity = entity.clone();
                    let id_for_observer = id.clone();
                    let observer = cx.observe(&state, move |_, state, cx| {
                        let Some(this) = entity.upgrade() else { return };
                        let rendered = state.read(cx).rendered_text();
                        this.update(cx, |this, cx| {
                            let changed = this
                                .find
                                .as_ref()
                                .and_then(|f| f.docs.get(&id_for_observer))
                                .is_some_and(|d| d.searched.as_ref() != Some(&rendered));
                            if changed {
                                this.queue_find_refresh(cx);
                            }
                        });
                    });
                    find.docs.insert(id.clone(), FindDoc { state, searched: None, _observer: observer });
                }
            }
        }
        let mut matches = Vec::new();
        for (block, id, _) in &messages {
            let Some(doc) = find.docs.get_mut(id) else { continue };
            let rendered = doc.state.read(cx).rendered_text();
            for range in occurrences(rendered.as_str(), query.trim()) {
                if matches.len() < MAX_MATCHES {
                    matches.push(Match { block: *block, item: id.clone(), range });
                }
            }
            doc.searched = Some(rendered);
        }
        find.current = if matches.is_empty() { 0 } else { find.current.min(matches.len() - 1) };
        find.matches = matches;
        self.paint_find(false, cx);
    }

    fn step_find(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let count = find.matches.len();
        if count == 0 {
            return;
        }
        find.current = (find.current as isize + delta).rem_euclid(count as isize) as usize;
        self.paint_find(true, cx);
    }

    /// Highlights every match (the current one stronger), and brings the current one into view.
    fn paint_find(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let mut by_doc: HashMap<&str, Vec<RangeHighlight>> =
            find.docs.keys().map(|id| (id.as_str(), Vec::new())).collect();
        for (i, m) in find.matches.iter().enumerate() {
            let color = if i == find.current { theme::accent().opacity(0.85) } else { theme::accent().opacity(0.3) };
            by_doc.entry(m.item.as_str()).or_default().push(RangeHighlight::new(m.range.clone(), color));
        }
        for (id, highlights) in by_doc {
            if let Some(doc) = find.docs.get(id) {
                doc.state.update(cx, |state, cx| {
                    let _ = state.set_range_highlights(highlights, cx);
                });
            }
        }
        if let Some(m) = find.matches.get(find.current).filter(|_| reveal || find.current == 0) {
            self.list.scroll_to_reveal_item(m.block);
            if let Some(doc) = find.docs.get(&m.item) {
                let range = m.range.clone();
                doc.state.update(cx, |state, cx| {
                    let _ = state.reveal_range(range, cx);
                });
            }
        }
        cx.notify();
    }

    pub(super) fn render_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let find = self.find.as_ref()?;
        let query = find.input.read(cx).value().trim().to_string();
        let count = find.matches.len();
        let status = if query.is_empty() {
            String::new()
        } else if count == 0 {
            "Aucun".into()
        } else {
            format!("{}/{count}{}", find.current + 1, if count == MAX_MATCHES { "+" } else { "" })
        };
        let button = |id: &'static str, icon: &'static str, tip: &'static str, enabled: bool| {
            div()
                .id(id)
                .rounded_sm()
                .p_1()
                .text_color(theme::muted())
                .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(theme::panel_2()).text_color(theme::fg())))
                .when(!enabled, |d| d.opacity(0.3))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
                .child(icons::icon(icon).size(px(13.)))
        };
        Some(
            div()
                .absolute()
                .top_2()
                .right_4()
                .flex()
                .items_center()
                .gap_1()
                .rounded_lg()
                .border_1()
                .border_color(theme::line())
                .bg(theme::panel())
                .py_1()
                .pr_1()
                .pl_2p5()
                .shadow_xl()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().w(px(192.)).child(Input::new(&find.input).appearance(false).text_size(px(13.))))
                .child(div().min_w(px(48.)).text_right().text_size(px(11.)).text_color(theme::faint()).child(status))
                .child(
                    button("find-prev", "chevron-up", "Précédent (Maj+Entrée)", count > 0)
                        .on_click(cx.listener(|this, _, _, cx| this.step_find(-1, cx))),
                )
                .child(
                    button("find-next", "chevron-down", "Suivant (Entrée)", count > 0)
                        .on_click(cx.listener(|this, _, _, cx| this.step_find(1, cx))),
                )
                .child(
                    button("find-close", "close", "Fermer (Échap)", true)
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::occurrences;

    #[test]
    fn finds_case_insensitively() {
        assert_eq!(occurrences("Fold the fold", "fold"), vec![0..4, 9..13]);
        assert!(occurrences("abc", "").is_empty());
        // "İ" lowercases to more bytes: the search falls back to the exact case.
        assert_eq!(occurrences("İ fold Fold", "Fold"), vec![8..12]);
    }
}
