//! Drawing the chat: the transcript (a virtual list of blocks), tool calls, diffs, the pending
//! permission prompts and the composer with its pickers.


use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Escape, Input, InputState, Textarea};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::text::TextView;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::{Map, Value, json};

use std::sync::Arc;

use super::fold::{ChatImage, ChatItem, ItemKind, Outcome, Tone, UserState};
use super::images;
use crate::store::settings::{PERMISSION_MODES, mode_label};
use super::tools;
use super::{ChatView, ChatViewEvent, Permission, Status};
use crate::ui::{icons, theme};

const DENIED: &str = "L’utilisateur a refusé cette action.";
const MAX_OUTPUT_CHARS: usize = 20_000;
const MAX_DIFF_LINES: usize = 400;

/// One entry of the transcript list: a row, or a run of tool calls folded into one line.
#[derive(Clone, Debug)]
pub enum Block {
    Row(usize),
    Group { id: String, items: Vec<usize> },
}

impl Block {
    /// What the block shows, as (id, revision) pairs: it's redrawn when one changes.
    pub fn key(&self, items: &[ChatItem]) -> Vec<(String, u64)> {
        let indexes: Vec<usize> = match self {
            Block::Row(i) => vec![*i],
            Block::Group { items, .. } => items.clone(),
        };
        let mut key: Vec<(String, u64)> = indexes.iter().map(|i| (items[*i].id.clone(), items[*i].rev)).collect();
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

fn foldable(item: &ChatItem) -> bool {
    match &item.kind {
        ItemKind::Thinking { .. } => true,
        ItemKind::Tool { name, .. } => !tools::is_standalone(name),
        _ => false,
    }
}

/// Tool calls in a row (and Claude's thinking between them) fold into one group once there are
/// two of them, so the answers stay what the eye follows.
pub fn blocks_of(items: &[ChatItem]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    let flush = |run: &mut Vec<usize>, blocks: &mut Vec<Block>| {
        let tools = run.iter().filter(|i| matches!(items[**i].kind, ItemKind::Tool { .. })).count();
        if tools >= 2 {
            blocks.push(Block::Group { id: format!("group:{}", items[run[0]].id), items: std::mem::take(run) });
        } else {
            blocks.extend(run.drain(..).map(Block::Row));
        }
    };
    for (i, item) in items.iter().enumerate() {
        if item.parent_id.is_some() {
            continue;
        }
        if foldable(item) {
            run.push(i);
            continue;
        }
        flush(&mut run, &mut blocks);
        blocks.push(Block::Row(i));
    }
    flush(&mut run, &mut blocks);
    blocks
}

fn small_button(id: impl Into<ElementId>, label: impl Into<SharedString>, tone: Option<&'static str>) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .px_2p5()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .map(|d| match tone {
            Some("primary") => d.bg(theme::accent()).text_color(theme::bg()).hover(|d| d.bg(theme::hex(0xe9cea4))),
            Some("danger") => d.border_1().border_color(theme::line()).text_color(theme::hex(0xfca5a5)).hover(|d| d.bg(theme::danger().opacity(0.1))),
            _ => d.border_1().border_color(theme::line()).text_color(theme::fg()).hover(|d| d.bg(theme::panel_2())),
        })
        .child(label)
}

fn kbd(text: &'static str, on_accent: bool) -> Div {
    div()
        .rounded_sm()
        .px_1()
        .text_size(px(11.))
        .map(|d| if on_accent { d.bg(theme::bg().opacity(0.15)) } else { d.bg(theme::panel_2()).text_color(theme::faint()) })
        .child(text)
}

fn pre(text: impl Into<SharedString>, error: bool) -> Div {
    div()
        .w_full()
        .max_h(px(260.))
        .overflow_hidden()
        .rounded_md()
        .border_1()
        .border_color(if error { theme::danger().opacity(0.3) } else { theme::line() })
        .bg(theme::bg())
        .px_3()
        .py_2()
        .font_family(crate::ui::theme::mono_family())
        .text_size(px(12.))
        .text_color(if error { theme::hex(0xfca5a5) } else { theme::fg() })
        .child(text.into())
}

fn truncated(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut cut = max;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}\n… ({} caractères de plus)", &text[..cut], text.len() - cut)
}

/// A unified diff of `before` → `after`, line by line.
pub fn diff_view(path: Option<String>, before: &str, after: &str) -> Div {
    let diff = similar::TextDiff::from_lines(before, after);
    let mut lines: Vec<(char, String)> = Vec::new();
    for change in diff.iter_all_changes() {
        let sign = match change.tag() {
            similar::ChangeTag::Delete => '-',
            similar::ChangeTag::Insert => '+',
            similar::ChangeTag::Equal => ' ',
        };
        lines.push((sign, change.value().trim_end_matches('\n').to_string()));
    }
    let added = lines.iter().filter(|(s, _)| *s == '+').count();
    let removed = lines.iter().filter(|(s, _)| *s == '-').count();
    let hidden = lines.len().saturating_sub(MAX_DIFF_LINES);
    lines.truncate(MAX_DIFF_LINES);
    div()
        .w_full()
        .rounded_md()
        .border_1()
        .border_color(theme::line())
        .bg(theme::bg())
        .overflow_hidden()
        .child(
            div()
                .flex()
                .gap_2()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(theme::line())
                .text_size(px(11.))
                .when_some(path, |d, p| d.child(div().flex_1().truncate().font_family(crate::ui::theme::mono_family()).text_color(theme::muted()).child(p)))
                .child(div().text_color(theme::done()).child(format!("+{added}")))
                .child(div().text_color(theme::danger()).child(format!("−{removed}"))),
        )
        .child(
            div().max_h(px(320.)).overflow_hidden().py_1().font_family(crate::ui::theme::mono_family()).text_size(px(12.)).children(lines.into_iter().map(|(sign, text)| {
                let (bg, fg) = match sign {
                    '+' => (theme::done().opacity(0.12), theme::hex(0xbfe3a8)),
                    '-' => (theme::danger().opacity(0.12), theme::hex(0xf5b3b9)),
                    _ => (transparent_black(), theme::muted()),
                };
                div().flex().bg(bg).text_color(fg).px_2().child(div().w(px(14.)).flex_shrink_0().child(sign.to_string())).child(div().flex_1().min_w_0().child(text))
            })),
        )
        .when(hidden > 0, |d| d.child(div().px_3().py_1().text_size(px(11.)).text_color(theme::faint()).child(format!("… {hidden} lignes de plus"))))
}

/// The change a file tool is about to make (or made), as before / after pairs.
fn file_edits(tool: &str, input: &Map<String, Value>) -> Option<Vec<(String, String)>> {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let input_value = Value::Object(input.clone());
    match tool {
        "Write" => Some(vec![(String::new(), text(&input_value, "content"))]),
        "Edit" => Some(vec![(text(&input_value, "old_string"), text(&input_value, "new_string"))]),
        "MultiEdit" => input.get("edits").and_then(Value::as_array).map(|edits| edits.iter().map(|e| (text(e, "old_string"), text(e, "new_string"))).collect()),
        _ => None,
    }
}

fn markdown(id: impl Into<ElementId>, text: &str) -> TextView {
    TextView::markdown(id, text.to_string()).selectable(true)
}

/// Web links go to the browser; links to files (and file paths in `code`) to the editor.
pub(super) fn with_links(view: TextView, chat: WeakEntity<ChatView>, cwd: &str) -> TextView {
    let cwd = std::path::PathBuf::from(cwd);
    view.on_link_click(move |url, _, _, cx| match super::links::file_target(url, &cwd) {
        Some(target) => {
            let _ = chat.update(cx, |_, cx| cx.emit(ChatViewEvent::OpenFile(target)));
        }
        None if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") => cx.open_url(url),
        None => {}
    })
}

impl ChatView {
    pub(super) fn render_block(&mut self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(block) = self.blocks.get(ix).cloned() else { return div().into_any_element() };
        let working = self.status == Status::Working;
        let last = ix + 1 == self.blocks.len();
        let content = match block {
            Block::Row(i) => self.render_row(i, working, cx),
            Block::Group { id, items } => self.render_group(&id, &items, working && last, cx),
        };
        // Centered like the composer, whatever the pane's width.
        div().w_full().flex().justify_center().child(div().w_full().max_w(px(920.)).px_4().py_1p5().child(content)).into_any_element()
    }

    fn render_group(&mut self, id: &str, items: &[usize], live: bool, cx: &mut Context<Self>) -> AnyElement {
        let open = self.open_groups.contains(id);
        let rows: Vec<&ChatItem> = items.iter().map(|i| &self.fold.items[*i]).collect();
        let tool_rows: Vec<(&String, &Map<String, Value>, bool, bool)> = rows
            .iter()
            .filter_map(|r| match &r.kind {
                ItemKind::Tool { name, input, result, .. } => Some((name, input, result.is_none(), result.as_ref().is_some_and(|r| r.is_error))),
                _ => None,
            })
            .collect();
        let failed = tool_rows.iter().filter(|t| t.3).count();
        let pending = if live { tool_rows.iter().rev().find(|t| t.2) } else { None };
        let thinking = live && matches!(rows.last().map(|r| &r.kind), Some(ItemKind::Thinking { streaming: true, .. }));
        let count = tool_rows.len();
        let summary = tools::summarize_tools(tool_rows.iter().map(|t| t.0.as_str()));
        let group_id = id.to_string();

        let header = div()
            .id(SharedString::from(format!("{id}:header")))
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .min_w_0()
            .px_1()
            .py(px(2.))
            .rounded_md()
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(theme::muted())
            .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open_groups.remove(&group_id) {
                    this.open_groups.insert(group_id.clone());
                }
                this.list_changed(cx);
            }))
            .child(icons::icon(if open { "chevron-down" } else { "chevron-right" }).size(px(12.)).text_color(theme::faint()))
            .map(|d| match (pending, thinking) {
                (Some((name, input, _, _)), _) => {
                    let display = tools::display(name, input, &self.cwd);
                    d.child(Spinner::new().xsmall().color(theme::working()))
                        .child(div().flex_shrink_0().text_color(theme::fg()).child(display.title))
                        .child(div().min_w_0().truncate().font_family(crate::ui::theme::mono_family()).text_size(px(12.)).text_color(theme::faint()).child(display.detail))
                        .child(div().ml_auto().flex_shrink_0().pl_2().text_size(px(11.)).text_color(theme::faint()).child(format!("{count} actions")))
                }
                (None, true) => d
                    .child(div().text_color(theme::faint()).child("Réflexion…"))
                    .child(div().ml_auto().flex_shrink_0().pl_2().text_size(px(11.)).text_color(theme::faint()).child(format!("{count} actions"))),
                _ => d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(format!("{count} actions · {summary}"))
                        .when(failed > 0, |d| d.child(div().text_color(theme::danger()).child(format!(" · {failed} erreur{}", if failed > 1 { "s" } else { "" })))),
                ),
            });
        let body = open.then(|| {
            let children: Vec<AnyElement> = items.to_vec().into_iter().map(|i| self.render_row(i, live, cx)).collect();
            div().mt_1().ml(px(9.)).pl_3().border_l_1().border_color(theme::line()).flex().flex_col().gap_1().children(children)
        });
        div().flex().flex_col().child(header).children(body).into_any_element()
    }

    fn render_row(&mut self, index: usize, working: bool, cx: &mut Context<Self>) -> AnyElement {
        let item = self.fold.items[index].clone();
        match &item.kind {
            ItemKind::User { text, images, state, .. } => {
                let queued = *state == UserState::Queued;
                let cancelled = *state == UserState::Cancelled;
                div()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .max_w(relative(0.85))
                            .rounded_lg()
                            .bg(theme::panel_2())
                            .border_1()
                            .border_color(theme::line())
                            .px_3p5()
                            .py_2()
                            .text_size(px(14.))
                            .when(cancelled, |d| d.opacity(0.5).line_through())
                            .when(!images.is_empty(), |d| d.child(self.render_images(&item.id, images, cx)))
                            .when(!text.is_empty(), |d| d.child(self.message_view(index, cx)))
                            .when(queued, |d| d.child(div().mt_1().text_size(px(11.)).text_color(theme::faint()).child("En attente — Claude le lira ensuite")))
                            .when(cancelled, |d| d.child(div().mt_1().text_size(px(11.)).text_color(theme::faint()).child("Annulé"))),
                    )
                    .into_any_element()
            }
            ItemKind::Text { .. } => div().text_size(px(14.)).child(self.message_view(index, cx)).into_any_element(),
            ItemKind::Thinking { text, streaming } => {
                if text.trim().is_empty() && !streaming {
                    return div().into_any_element();
                }
                let id = item.id.clone();
                let open = self.open_tools.contains(&id);
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(SharedString::from(format!("{id}:toggle")))
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(theme::faint())
                            .hover(|d| d.text_color(theme::muted()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.open_tools.remove(&id) {
                                    this.open_tools.insert(id.clone());
                                }
                                this.list_changed(cx);
                            }))
                            .child(icons::icon(if open { "chevron-down" } else { "chevron-right" }).size(px(11.)))
                            .child(if *streaming { "Réflexion…" } else { "Réflexion" }),
                    )
                    .when(open, |d| d.child(div().mt_1().pl_4().text_size(px(13.)).text_color(theme::muted()).child(text.clone())))
                    .into_any_element()
            }
            ItemKind::Tool { .. } => self.render_tool(&item, working, cx),
            ItemKind::Command { name, args, output } => {
                if name == "clear" {
                    return div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_2()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(div().flex_1().h(px(1.)).bg(theme::line()))
                        .child("Nouvelle conversation")
                        .child(div().flex_1().h(px(1.)).bg(theme::line()))
                        .into_any_element();
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .child(div().rounded_md().bg(theme::panel_2()).px_2().py(px(2.)).font_family(crate::ui::theme::mono_family()).text_size(px(12.)).text_color(theme::accent()).child(format!("/{name} {args}"))),
                    )
                    .when_some(output.clone(), |d, out| {
                        d.child(if super::fold::looks_like_markdown(&out) {
                            div().text_size(px(13.)).child(markdown(SharedString::from(format!("{}:out", item.id)), &out)).into_any_element()
                        } else {
                            pre(out, false).into_any_element()
                        })
                    })
                    .into_any_element()
            }
            ItemKind::Notice { tone, text, markdown: md, terminal_action } => {
                let color = match tone {
                    Tone::Info => theme::muted(),
                    Tone::Warning => theme::hex(0xe5c07b),
                    Tone::Error => theme::hex(0xfca5a5),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .rounded_md()
                    .when(*tone == Tone::Error, |d| d.border_1().border_color(theme::danger().opacity(0.3)).bg(theme::danger().opacity(0.05)).px_3().py_2())
                    .text_size(px(13.))
                    .text_color(color)
                    .child(if *md { markdown(SharedString::from(item.id.clone()), text).into_any_element() } else { div().child(text.clone()).into_any_element() })
                    .when(*terminal_action, |d| {
                        d.child(
                            div().child(
                                small_button(SharedString::from(format!("{}:terminal", item.id)), "Ouvrir dans un terminal", None)
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ChatViewEvent::OpenInTerminal))),
                            ),
                        )
                    })
                    .into_any_element()
            }
            ItemKind::Turn { duration_ms, outcome, error, .. } => match outcome {
                Outcome::Error => div()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::danger().opacity(0.3))
                    .bg(theme::danger().opacity(0.05))
                    .px_3()
                    .py_2()
                    .text_size(px(13.))
                    .text_color(theme::hex(0xfca5a5))
                    .child(error.clone().unwrap_or_default())
                    .into_any_element(),
                _ => match duration_ms {
                    Some(ms) => div().text_size(px(11.)).text_color(theme::faint()).child(tools::format_duration(*ms)).into_any_element(),
                    None => div().into_any_element(),
                },
            },
        }
    }

    fn render_tool(&mut self, item: &ChatItem, working: bool, cx: &mut Context<Self>) -> AnyElement {
        let ItemKind::Tool { name, input, result, streaming } = &item.kind else { return div().into_any_element() };
        if name == "TodoWrite" {
            return render_todos(input);
        }
        let display = tools::display(name, input, &self.cwd);
        let id = item.id.clone();
        let open = self.open_tools.contains(&id);
        let running = result.is_none() && (working || *streaming);
        let failed = result.as_ref().is_some_and(|r| r.is_error);
        let is_task = name == "Task" || name == "Agent";
        let children: Vec<usize> = if is_task { self.fold.items.iter().enumerate().filter(|(_, c)| c.parent_id.as_ref() == Some(&id)).map(|(i, _)| i).collect() } else { Vec::new() };
        let toggle_id = id.clone();

        let header = div()
            .id(SharedString::from(format!("{id}:tool")))
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .px_1()
            .py(px(2.))
            .rounded_md()
            .cursor_pointer()
            .text_size(px(13.))
            .hover(|d| d.bg(theme::panel_2()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open_tools.remove(&toggle_id) {
                    this.open_tools.insert(toggle_id.clone());
                }
                this.list_changed(cx);
            }))
            .child(if running {
                Spinner::new().xsmall().color(theme::working()).into_any_element()
            } else {
                icons::icon(display.icon).size(px(13.)).text_color(if failed { theme::danger() } else { theme::faint() }).into_any_element()
            })
            .child(div().flex_shrink_0().text_color(theme::fg()).child(display.title.clone()))
            .child(div().min_w_0().truncate().font_family(crate::ui::theme::mono_family()).text_size(px(12.)).text_color(theme::faint()).child(display.detail.clone()))
            .when(failed, |d| d.child(div().flex_shrink_0().text_size(px(11.)).text_color(theme::danger()).child("erreur")))
            .when(is_task && !children.is_empty(), |d| d.child(div().ml_auto().flex_shrink_0().text_size(px(11.)).text_color(theme::faint()).child(format!("{} étapes", children.len()))));

        let details = open.then(|| {
            let mut body = div().mt_1().ml(px(9.)).pl_3().border_l_1().border_color(theme::line()).flex().flex_col().gap_1p5();
            if let Some(edits) = file_edits(name, input) {
                for (i, (before, after)) in edits.into_iter().enumerate() {
                    body = body.child(diff_view((i == 0).then(|| display.detail.clone()), &before, &after));
                }
            } else if let Some(command) = input.get("command").and_then(Value::as_str) {
                body = body.child(pre(command.to_string(), false));
            } else if is_task {
                if let Some(prompt) = input.get("prompt").and_then(Value::as_str) {
                    body = body.child(div().text_size(px(12.)).text_color(theme::muted()).child(truncated(prompt, 2000)));
                }
            } else if !input.is_empty() && !matches!(name.as_str(), "Read" | "Grep" | "Glob") {
                body = body.child(pre(serde_json::to_string_pretty(input).unwrap_or_default(), false));
            }
            if is_task {
                let rows: Vec<AnyElement> = children.iter().map(|i| self.render_row(*i, working, cx)).collect();
                body = body.children(rows);
            }
            if let Some(result) = result
                && !result.text.trim().is_empty()
                && !matches!(name.as_str(), "Edit" | "MultiEdit" | "Write")
            {
                body = body.child(pre(truncated(&result.text, MAX_OUTPUT_CHARS), result.is_error));
            }
            body
        });
        div().flex().flex_col().child(header).children(details).into_any_element()
    }

    /// The list must re-measure what was opened or closed.
    fn list_changed(&mut self, cx: &mut Context<Self>) {
        let len = self.blocks.len();
        self.list.splice(0..len, len);
        cx.notify();
    }

    fn render_status_bar(&self) -> Div {
        let waiting = !self.permissions.is_empty();
        let (label, color) = if waiting {
            ("Attend ta réponse", theme::waiting())
        } else {
            match self.status {
                Status::Starting => ("Démarrage de Claude…", theme::working()),
                Status::Working => ("Claude travaille…", theme::working()),
                Status::Exited => ("Arrêté", theme::danger()),
                Status::New => ("En attente", theme::faint()),
                Status::Ready => ("Prêt", theme::done()),
            }
        };
        let model = self.active_model.clone().or(self.model.clone());
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(px(28.))
            .px_3()
            .border_b_1()
            .border_color(theme::line())
            .text_size(px(12.))
            .child(div().size(px(6.)).rounded_full().bg(color))
            .child(div().text_color(theme::muted()).child(label))
            .when_some(model, |d, m| d.child(div().text_color(theme::faint()).child(format!("· {m}"))))
            .child(div().flex_1())
            .child(div().min_w_0().truncate().font_family(crate::ui::theme::mono_family()).text_size(px(11.)).text_color(theme::faint()).child(crate::store::paths::tildify(&self.cwd)))
    }

    fn render_empty(&self) -> Div {
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(icons::icon("sparkles").size(px(22.)).text_color(theme::accent()))
            .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child("Nouvelle conversation avec Claude"))
            .child(div().max_w(px(440.)).text_center().font_family(crate::ui::theme::mono_family()).text_size(px(12.)).text_color(theme::faint()).child(crate::store::paths::tildify(&self.cwd)))
            .child(div().mt_2().max_w(px(440.)).text_center().text_size(px(12.)).text_color(theme::muted()).child(format!(
                "/ pour les commandes et skills, @ pour citer un fichier. {} pour passer la conversation dans un terminal.",
                if cfg!(target_os = "macos") { "⌘⇧M" } else { "Ctrl+Shift+M" }
            )))
    }

    // ---- Permission cards -----------------------------------------------------------------

    fn card(&self, icon: &'static str, title: impl Into<SharedString>, subtitle: Option<&'static str>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .rounded_lg()
            .border_1()
            .border_color(theme::waiting().opacity(0.4))
            .bg(theme::panel())
            .px_3p5()
            .py_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icons::icon(icon).size(px(14.)).text_color(theme::waiting()))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(title.into()))
                    .when_some(subtitle, |d, s| d.child(div().text_size(px(12.)).text_color(theme::faint()).child(format!("· {s}")))),
            )
    }

    fn render_permission(&mut self, permission: &Permission, active: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match permission.tool_name.as_str() {
            "AskUserQuestion" => self.render_question(permission, window, cx),
            "ExitPlanMode" => self.render_plan(permission, active, window, cx),
            _ => self.render_tool_permission(permission, active, window, cx),
        }
    }

    fn render_tool_permission(&mut self, permission: &Permission, active: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let display = tools::display(&permission.tool_name, &permission.input, &self.cwd);
        let command = permission.input.get("command").and_then(Value::as_str).map(String::from);
        let rules: Vec<Value> = permission.suggestions.iter().filter(|s| s["type"] == "addRules" || s["type"] == "addDirectories").cloned().collect();
        let always = always_label(permission, &self.cwd);
        let refusing = self.refusing.as_ref().filter(|(id, _)| *id == permission.request_id).map(|(_, input)| input.clone());
        let id = permission.request_id.clone();
        let input = permission.input.clone();

        let mut card = self.card("shield-alert", tools::permission_title(&permission.tool_name), permission.agent_id.as_ref().map(|_| "demandé par un sous-agent"));
        card = if let Some(command) = &command {
            card.child(pre(command.clone(), false))
        } else if let Some(edits) = file_edits(&permission.tool_name, &permission.input) {
            card.child(div().flex().flex_col().gap_1p5().children(edits.into_iter().enumerate().map(|(i, (b, a))| diff_view((i == 0).then(|| display.detail.clone()), &b, &a))))
        } else if !display.detail.is_empty() {
            card.child(div().font_family(crate::ui::theme::mono_family()).text_size(px(12.)).child(display.detail.clone()))
        } else {
            card
        };
        if let Some(description) = permission.description.as_ref().filter(|d| Some(*d) != command.as_ref() && d.trim() != display.detail.trim()) {
            card = card.child(div().text_size(px(12.)).text_color(theme::muted()).child(description.clone()));
        }
        if let Some(reason) = &permission.decision_reason {
            card = card.child(div().text_size(px(12.)).text_color(theme::faint()).child(reason.clone()));
        }
        if let Some(path) = &permission.blocked_path {
            let short = tools::short_path(path, &self.cwd);
            if short.trim_start_matches("./") != display.detail.trim_start_matches("./") {
                card = card.child(div().text_size(px(12.)).text_color(theme::faint()).child(format!("Chemin concerné : {short}")));
            }
        }
        let actions = match refusing {
            Some(feedback) => {
                let (deny_id, f2) = (id.clone(), feedback.clone());
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&feedback)))
                    .child(small_button(SharedString::from(format!("{id}:deny")), "Refuser", Some("danger")).on_click(cx.listener(move |this, _, window, cx| {
                        let text = f2.read(cx).value().trim().to_string();
                        let message = if text.is_empty() { DENIED.to_string() } else { format!("{DENIED} Sa remarque : {text}") };
                        this.answer_permission(&deny_id, json!({"behavior": "deny", "message": message}), cx);
                        this.focus(window, cx);
                    })))
            }
            None => {
                let (allow_id, allow_input) = (id.clone(), input.clone());
                let (always_id, always_input) = (id.clone(), input.clone());
                let refuse_id = id.clone();
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        small_button(SharedString::from(format!("{id}:allow")), "Autoriser", Some("primary"))
                            .when(active, |d| d.child(kbd("Entrée", true)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.answer_permission(&allow_id, json!({"behavior": "allow", "updatedInput": allow_input}), cx);
                                this.focus(window, cx);
                            })),
                    )
                    .when(!rules.is_empty(), |d| {
                        // Session only: nothing is written to the project's settings files.
                        let rules: Vec<Value> = rules
                            .iter()
                            .map(|r| {
                                let mut r = r.clone();
                                r["destination"] = json!("session");
                                r
                            })
                            .collect();
                        d.child(small_button(SharedString::from(format!("{id}:always")), always.clone(), None).on_click(cx.listener(move |this, _, window, cx| {
                            this.answer_permission(&always_id, json!({"behavior": "allow", "updatedInput": always_input, "updatedPermissions": rules}), cx);
                            this.focus(window, cx);
                        })))
                    })
                    .child(
                        small_button(SharedString::from(format!("{id}:refuse")), "Refuser…", Some("danger"))
                            .when(active, |d| d.child(kbd("Échap", false)))
                            .on_click(cx.listener(move |this, _, window, cx| this.start_refusing(&refuse_id, window, cx))),
                    )
            }
        };
        let _ = window;
        card.child(actions).into_any_element()
    }

    pub(super) fn start_refusing(&mut self, request_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Dire à Claude quoi faire à la place (facultatif)"));
        let id = request_id.to_string();
        let sub = cx.subscribe_in(&input, window, move |this, input, event: &gpui_kit::component::input::InputEvent, window, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = event {
                let text = input.read(cx).value().trim().to_string();
                let message = if text.is_empty() { DENIED.to_string() } else { format!("{DENIED} Sa remarque : {text}") };
                this.answer_permission(&id, json!({"behavior": "deny", "message": message}), cx);
                this.focus(window, cx);
            }
        });
        self._subscriptions.push(sub);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.refusing = Some((request_id.to_string(), input));
        cx.notify();
    }

    fn render_question(&mut self, permission: &Permission, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let questions: Vec<Value> = permission.input.get("questions").and_then(Value::as_array).cloned().unwrap_or_default();
        let request = permission.request_id.clone();
        let mut card = self.card("circle-question-mark", "Claude te pose une question", None);
        let mut complete = true;
        let mut answers = Map::new();
        for (qi, question) in questions.iter().enumerate() {
            let multi = question["multiSelect"] == true;
            let key = (request.clone(), qi);
            let other = self.question_other.entry(key.clone()).or_insert_with(|| cx.new(|cx| InputState::new(window, cx).placeholder("Autre réponse…"))).clone();
            let picks = self.question_picks.get(&key).cloned().unwrap_or_default();
            let other_text = other.read(cx).value().trim().to_string();
            let mut chosen = picks.clone();
            if !other_text.is_empty() {
                chosen.push(other_text);
            }
            if chosen.is_empty() {
                complete = false;
            } else {
                let label = question["question"].as_str().or(question["header"].as_str()).map(String::from).unwrap_or(qi.to_string());
                answers.insert(label, if multi { json!(chosen) } else { json!(chosen.last()) });
            }
            let mut block = div().flex().flex_col().gap_1p5();
            if let Some(header) = question["header"].as_str() {
                block = block.child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child(header.to_uppercase()));
            }
            block = block.child(div().text_size(px(13.)).child(question["question"].as_str().unwrap_or_default().to_string()));
            let options = question["options"].as_array().cloned().unwrap_or_default();
            let mut list = div().flex().flex_col().gap_1();
            for option in options {
                let label = option["label"].as_str().unwrap_or_default().to_string();
                let checked = picks.contains(&label);
                let (k, l) = (key.clone(), label.clone());
                list = list.child(
                    div()
                        .id(SharedString::from(format!("{request}:{qi}:{label}")))
                        .flex()
                        .items_start()
                        .gap_2()
                        .rounded_md()
                        .border_1()
                        .px_2p5()
                        .py_1p5()
                        .cursor_pointer()
                        .map(|d| if checked { d.border_color(theme::accent().opacity(0.6)).bg(theme::accent().opacity(0.1)) } else { d.border_color(theme::line()).hover(|d| d.bg(theme::panel_2())) })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let picks = this.question_picks.entry(k.clone()).or_default();
                            if multi {
                                if let Some(at) = picks.iter().position(|p| *p == l) {
                                    picks.remove(at);
                                } else {
                                    picks.push(l.clone());
                                }
                            } else {
                                *picks = vec![l.clone()];
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .mt(px(3.))
                                .size(px(12.))
                                .flex_shrink_0()
                                .border_1()
                                .map(|d| if multi { d.rounded_sm() } else { d.rounded_full() })
                                .map(|d| if checked { d.border_color(theme::accent()).bg(theme::accent()) } else { d.border_color(theme::faint()) }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(div().text_size(px(13.)).child(label.clone()))
                                .when_some(option["description"].as_str().map(String::from), |d, desc| d.child(div().text_size(px(12.)).text_color(theme::muted()).child(desc))),
                        ),
                );
            }
            list = list.child(Input::new(&other));
            card = card.child(block.child(list));
        }
        let (submit_id, dismiss_id) = (request.clone(), request.clone());
        let input = permission.input.clone();
        card.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    small_button(SharedString::from(format!("{request}:answer")), "Répondre", Some("primary"))
                        .when(!complete, |d| d.opacity(0.4))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !complete {
                                return;
                            }
                            let mut updated = input.clone();
                            updated.insert("answers".into(), Value::Object(answers.clone()));
                            this.answer_permission(&submit_id, json!({"behavior": "allow", "updatedInput": updated}), cx);
                            this.focus(window, cx);
                        })),
                )
                .child(small_button(SharedString::from(format!("{request}:dismiss")), "Ignorer", None).on_click(cx.listener(move |this, _, window, cx| {
                    this.answer_permission(&dismiss_id, json!({"behavior": "deny", "message": "L’utilisateur a ignoré ces questions. Termine ton tour et attends sa prochaine instruction."}), cx);
                    this.focus(window, cx);
                }))),
        )
        .into_any_element()
    }

    fn render_plan(&mut self, permission: &Permission, active: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let plan = permission.input.get("plan").and_then(Value::as_str).unwrap_or_default().to_string();
        let request = permission.request_id.clone();
        if self.plan_feedback.as_ref().is_none_or(|(id, _)| *id != request) {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Ce qu’il faut changer dans le plan (facultatif)"));
            self.plan_feedback = Some((request.clone(), input));
        }
        let feedback = self.plan_feedback.as_ref().map(|(_, i)| i.clone()).unwrap();
        let input = permission.input.clone();
        let approve = move |mode: &'static str, id: String, input: Map<String, Value>| {
            move |this: &mut Self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>| {
                // Out of plan mode first, or Claude would keep planning after the approval.
                if this.permission_mode == "plan" {
                    this.set_permission_mode(mode, cx);
                }
                this.answer_permission(&id, json!({"behavior": "allow", "updatedInput": input}), cx);
                this.focus(window, cx);
            }
        };
        let keep_id = request.clone();
        let f2 = feedback.clone();
        self.card("clipboard-list", "Claude propose un plan", None)
            .child(
                div()
                    .id(SharedString::from(format!("{request}:plan")))
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::bg())
                    .px_4()
                    .py_3()
                    .text_size(px(13.))
                    .child(markdown(SharedString::from(format!("{request}:plan-text")), &plan)),
            )
            .child(Input::new(&feedback))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        small_button(SharedString::from(format!("{request}:approve")), "Approuver", Some("primary"))
                            .when(active, |d| d.child(kbd("Entrée", true)))
                            .on_click(cx.listener(approve("default", request.clone(), input.clone()))),
                    )
                    .child(small_button(SharedString::from(format!("{request}:approve-edits")), "Approuver et accepter les modifs", None).on_click(cx.listener(approve("acceptEdits", request.clone(), input))))
                    .child(small_button(SharedString::from(format!("{request}:keep")), "Continuer à planifier", None).on_click(cx.listener(move |this, _, window, cx| {
                        let text = f2.read(cx).value().trim().to_string();
                        let remark = if text.is_empty() { String::new() } else { format!(" Sa remarque : {text}") };
                        this.answer_permission(
                            &keep_id,
                            json!({"behavior": "deny", "message": format!("L’utilisateur veut que tu continues à planifier. Revois le plan et appelle ExitPlanMode à nouveau.{remark}")}),
                            cx,
                        );
                        this.focus(window, cx);
                    }))),
            )
            .into_any_element()
    }

    // ---- Composer -------------------------------------------------------------------------

    /// Completions for what's being typed: `/commands` while it's the only word, `@files` at the end.
    fn suggestions(&mut self, cx: &mut Context<Self>) -> Vec<(String, String, String)> {
        let text = self.composer.read(cx).value().to_string();
        if let Some(query) = text.strip_prefix('/').filter(|q| !q.contains(char::is_whitespace)) {
            let query = query.to_lowercase();
            let mut matches: Vec<(String, String, String)> = self
                .commands
                .iter()
                .filter(|c| c.name.to_lowercase().contains(&query) || c.description.to_lowercase().contains(&query))
                .map(|c| (format!("/{}", c.name), c.description.clone(), format!("/{} ", c.name)))
                .collect();
            matches.sort_by_key(|(name, _, _)| !name[1..].to_lowercase().starts_with(&query));
            matches.truncate(8);
            return matches;
        }
        let last = text.rsplit(char::is_whitespace).next().unwrap_or_default();
        if let Some(query) = last.strip_prefix('@') {
            let files = self.project_files.get_or_insert_with(|| list_files(&self.cwd));
            let query = query.to_lowercase();
            let mut scored: Vec<(usize, &String)> = files.iter().filter_map(|f| fuzzy_score(&f.to_lowercase(), &query).map(|s| (s, f))).collect();
            scored.sort_by_key(|(s, f)| (*s, f.len()));
            let prefix = &text[..text.len() - last.len()];
            return scored.into_iter().take(8).map(|(_, f)| (f.clone(), String::new(), format!("{prefix}@{} ", quote_mention(f)))).collect();
        }
        Vec::new()
    }

    pub(super) fn accept_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let suggestions = self.suggestions(cx);
        let Some((label, _, replacement)) = suggestions.get(self.suggestion.min(suggestions.len().saturating_sub(1))).cloned() else { return false };
        let text = self.composer.read(cx).value().to_string();
        // A full command typed and Enter pressed: send it rather than completing it again.
        if text.trim() == label {
            return false;
        }
        self.composer.update(cx, |state, cx| state.set_value(replacement, window, cx));
        self.suggestion = 0;
        cx.notify();
        true
    }

    fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let suggestions = self.suggestions(cx);
        let selected = self.suggestion.min(suggestions.len().saturating_sub(1));
        let working = self.status == Status::Working;
        let blocked = !self.permissions.is_empty();
        let placeholder: SharedString = if blocked {
            "Réponds à Claude ci-dessus, ou écris un message…".into()
        } else if working {
            "Claude travaille — ton message sera lu ensuite (Échap pour interrompre)".into()
        } else {
            "Écris à Claude…  ( / pour les commandes, @ pour un fichier )".into()
        };
        if self.composer_placeholder != placeholder {
            self.composer_placeholder = placeholder.clone();
            self.composer.update(cx, |state, cx| state.set_placeholder(placeholder, window, cx));
        }

        let popup = (!suggestions.is_empty()).then(|| {
            div()
                .absolute()
                .bottom_full()
                .left_0()
                .right_0()
                .mb_1()
                .rounded_lg()
                .border_1()
                .border_color(theme::line())
                .bg(theme::panel_2())
                .py_1()
                .shadow_lg()
                .children(suggestions.iter().enumerate().map(|(i, (label, description, replacement))| {
                    let replacement = replacement.clone();
                    div()
                        .id(SharedString::from(format!("suggestion-{i}")))
                        .flex()
                        .gap_3()
                        .px_3()
                        .py_1()
                        .cursor_pointer()
                        .text_size(px(13.))
                        .when(i == selected, |d| d.bg(theme::line()))
                        .hover(|d| d.bg(theme::line()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.composer.update(cx, |state, cx| state.set_value(replacement.clone(), window, cx));
                            this.focus(window, cx);
                        }))
                        .child(div().flex_shrink_0().font_family(crate::ui::theme::mono_family()).text_color(theme::accent()).child(label.clone()))
                        .child(div().min_w_0().truncate().text_color(theme::muted()).child(description.clone()))
                }))
        });

        let models: Vec<(String, String)> = if self.models.is_empty() {
            vec![("default".into(), "Par défaut".into()), ("opus".into(), "Opus".into()), ("sonnet".into(), "Sonnet".into()), ("haiku".into(), "Haiku".into())]
        } else {
            self.models.iter().map(|m| (m.value.clone(), m.display_name.clone())).collect()
        };
        let model_value = self.model.clone().unwrap_or_else(|| "default".into());
        let model_label = models.iter().find(|(v, _)| *v == model_value).map(|(_, l)| l.clone()).unwrap_or(model_value.clone());
        let efforts: Vec<String> = self.models.iter().find(|m| m.value == model_value).map(|m| m.effort_levels.clone()).unwrap_or_default();
        let context = match (self.context_tokens, self.context_window) {
            (Some(t), Some(w)) if w > 0 => Some(format!("{} % du contexte", (t * 100 / w).min(100))),
            (Some(t), _) => Some(format!("{}k tokens", (t + 500) / 1000)),
            _ => None,
        };
        let mode = self.permission_mode.clone();
        let effort = self.effort.clone();
        let entity = cx.entity();

        let toolbar = div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .pb_1p5()
            .child(
                div()
                    .id("attach-image")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(22.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(theme::faint())
                    .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Joindre une image (ou colle-la directement)").build(window, cx))
                    .child(icons::icon("image").size(px(14.)))
                    .on_click(cx.listener(|this, _, window, cx| this.pick_images(window, cx))),
            )
            .child({
                let e = entity.clone();
                Button::new("model").ghost().xsmall().label(model_label).dropdown_menu(move |mut menu, _, _| {
                    for (value, label) in &models {
                        let (e, value) = (e.clone(), value.clone());
                        let checked = value == model_value;
                        menu = menu.item(PopupMenuItem::new(label.clone()).checked(checked).on_click(move |_, _, cx| {
                            e.update(cx, |this, cx| this.set_model((value != "default").then(|| value.clone()), cx));
                        }));
                    }
                    menu
                })
            })
            .child({
                let e = entity.clone();
                let current = mode.clone();
                Button::new("mode").ghost().xsmall().label(mode_label(&mode)).dropdown_menu(move |mut menu, _, _| {
                    for (value, label, _) in PERMISSION_MODES {
                        let e = e.clone();
                        menu = menu.item(PopupMenuItem::new(label).checked(current == value).on_click(move |_, _, cx| {
                            e.update(cx, |this, cx| {
                                if value == "bypassPermissions" {
                                    // Asked each time: "Tout autoriser" lets Claude run anything without a word.
                                    this.confirming_bypass = true;
                                    cx.notify();
                                } else {
                                    this.set_permission_mode(value, cx);
                                }
                            });
                        }));
                    }
                    menu
                })
            })
            .when(!efforts.is_empty(), |d| {
                let e = entity.clone();
                let current = effort.clone();
                d.child(Button::new("effort").ghost().xsmall().label(format!("Effort : {}", effort.clone().unwrap_or_else(|| "auto".into()))).dropdown_menu(move |mut menu, _, _| {
                    for level in &efforts {
                        let (e, level) = (e.clone(), level.clone());
                        menu = menu.item(PopupMenuItem::new(level.clone()).checked(current.as_deref() == Some(level.as_str())).on_click(move |_, _, cx| {
                            e.update(cx, |this, cx| this.set_effort(Some(level.clone()), cx));
                        }));
                    }
                    menu
                }))
            })
            .child(div().flex_1())
            .when_some(context, |d, c| d.child(div().text_size(px(11.)).text_color(theme::faint()).child(c)))
            .when_some(self.cost_usd.filter(|c| *c > 0.), |d, c| d.child(div().text_size(px(11.)).text_color(theme::faint()).child(format!("· {c:.2} $"))))
            .child(if working {
                small_button("interrupt", "Arrêter", None).on_click(cx.listener(|this, _, _, cx| this.interrupt(cx))).into_any_element()
            } else {
                small_button("send", "Envoyer", Some("primary")).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))).into_any_element()
            });

        div()
            .relative()
            .flex_shrink_0()
            .px_4()
            .pb_3()
            .pt_1()
            .child(
                div()
                    .relative()
                    .max_w(px(920.))
                    .w_full()
                    .mx_auto()
                    .children(popup)
                    .child(
                        div()
                            .rounded_xl()
                            .border_1()
                            .border_color(theme::line())
                            .bg(theme::panel())
                            .when(!self.attachments.is_empty(), |d| d.child(self.render_attachments(cx)))
                            .child(div().px_1().pt_1().child(Textarea::new(&self.composer).appearance(false).text_size(px(14.)).on_paste({
                                let chat = cx.entity().downgrade();
                                move |item, _, cx| chat.update(cx, |this, cx| this.paste_images(item, cx)).unwrap_or(false)
                            })))
                            .child(toolbar),
                    ),
            )
    }

    fn render_bypass_confirm(&self, cx: &mut Context<Self>) -> Div {
        div()
            .mx_4()
            .mb_2()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(theme::danger().opacity(0.4))
            .bg(theme::panel())
            .px_3p5()
            .py_3()
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child("Tout autoriser ?"))
            .child(div().text_size(px(12.)).text_color(theme::muted()).child("Claude lancera des commandes et modifiera des fichiers sans rien demander, pour cette conversation. À réserver aux environnements jetables."))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(small_button("bypass-yes", "Tout autoriser", Some("danger")).on_click(cx.listener(|this, _, _, cx| {
                        this.confirming_bypass = false;
                        this.set_permission_mode("bypassPermissions", cx);
                    })))
                    .child(small_button("bypass-no", "Annuler", None).on_click(cx.listener(|this, _, _, cx| {
                        this.confirming_bypass = false;
                        cx.notify();
                    }))),
            )
    }
}

fn render_todos(input: &Map<String, Value>) -> AnyElement {
    let todos = input.get("todos").and_then(Value::as_array).cloned().unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .rounded_md()
        .border_1()
        .border_color(theme::line())
        .bg(theme::panel())
        .px_3()
        .py_2()
        .child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(theme::faint()).child("TÂCHES"))
        .children(todos.iter().map(|todo| {
            let status = todo["status"].as_str().unwrap_or("pending");
            let text = todo["content"].as_str().or(todo["activeForm"].as_str()).unwrap_or_default().to_string();
            let (mark, color) = match status {
                "completed" => ("✓", theme::done()),
                "in_progress" => ("●", theme::working()),
                _ => ("○", theme::faint()),
            };
            div()
                .flex()
                .gap_2()
                .text_size(px(13.))
                .child(div().w(px(12.)).text_color(color).child(mark))
                .child(div().map(|d| if status == "completed" { d.text_color(theme::faint()).line_through() } else { d.text_color(theme::fg()) }).child(text))
        }))
        .into_any_element()
}

/// "Toujours autoriser …" with what the rule covers.
fn always_label(permission: &Permission, cwd: &str) -> String {
    for suggestion in &permission.suggestions {
        if suggestion["type"] == "addRules"
            && let Some(rule) = suggestion["rules"].get(0)
        {
            if let Some(content) = rule["ruleContent"].as_str() {
                let short: String = if content.chars().count() > 40 { format!("{}…", content.chars().take(39).collect::<String>()) } else { content.to_string() };
                return format!("Toujours autoriser « {short} »");
            }
            if let Some(tool) = rule["toolName"].as_str() {
                return format!("Toujours autoriser {tool}");
            }
        }
        if suggestion["type"] == "addDirectories"
            && let Some(dir) = suggestion["directories"].get(0).and_then(Value::as_str)
        {
            let short = tools::short_path(dir, cwd);
            return format!("Toujours autoriser dans {}", if short.is_empty() { "ce dossier".into() } else { short });
        }
    }
    "Toujours autoriser".into()
}

/// The project's files for `@` mentions: tracked and untracked, minus what git ignores.
fn list_files(cwd: &str) -> Vec<String> {
    crate::git::git(cwd, &["ls-files", "--cached", "--others", "--exclude-standard"])
        .map(|out| out.lines().map(String::from).take(50_000).collect())
        .unwrap_or_default()
}

/// Lower is better; None when `query` isn't a subsequence of `path`.
fn fuzzy_score(path: &str, query: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(path.matches('/').count() * 100 + path.len());
    }
    if let Some(at) = path.rfind(query) {
        let in_name = path[at..].find('/').is_none();
        return Some(if in_name { 0 } else { 50 } + at);
    }
    let mut chars = path.char_indices();
    let mut first = None;
    let mut last = 0;
    for q in query.chars() {
        let (i, _) = chars.find(|(_, c)| *c == q)?;
        first.get_or_insert(i);
        last = i;
    }
    Some(1000 + last - first.unwrap_or(0))
}

fn quote_mention(path: &str) -> String {
    if path.contains(char::is_whitespace) { format!("\"{path}\"") } else { path.to_string() }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.fold.items.is_empty();
        let working = self.status == Status::Working;
        let permissions = self.permissions.clone();
        let cards: Vec<AnyElement> = permissions.iter().enumerate().map(|(i, p)| self.render_permission(p, i == 0, window, cx)).collect();
        let composer = self.render_composer(window, cx);
        let exited = (self.status == Status::Exited).then(|| self.error.clone()).flatten();
        let list = list(self.list.clone(), cx.processor(|this, ix, window, cx| this.render_block(ix, window, cx))).size_full();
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
            .on_drop(cx.listener(|this, paths: &crate::ui::drag::DraggedPaths, window, cx| {
                let mentions: Vec<String> = paths.0.iter().map(|p| format!("@{}", quote_mention(&tools::short_path(&p.to_string_lossy(), &this.cwd)))).collect();
                this.insert(&mentions.join(" "), window, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                // Images go along with the message; other files are mentioned.
                let (pictures, others): (Vec<_>, Vec<_>) = paths.paths().iter().partition(|p| images::format_of_path(p).is_some());
                let attached: Vec<_> = pictures.iter().filter_map(|p| images::from_path(p)).collect();
                let refused = pictures.len() - attached.len();
                this.attach(attached, cx);
                if refused > 0 {
                    this.notice(Tone::Warning, &format!("{refused} image(s) ignorée(s) : 5 Mo au plus."), cx);
                }
                let mentions: Vec<String> = others.iter().map(|p| format!("@{}", quote_mention(&tools::short_path(&p.to_string_lossy(), &this.cwd)))).collect();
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
            .child(self.render_status_bar())
            .child(div().relative().flex_1().min_h_0().child(list).when(empty, |d| d.child(self.render_empty())).children(self.render_find(cx)))
            // While Claude waits on you, the cards say so: no "working" line above them.
            .when_some(self.activity.clone().or((working && self.permissions.is_empty()).then(String::new)), |d, activity| {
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
            })
            .when(!cards.is_empty(), |d| {
                d.child(div().id("permission-cards").max_h(relative(0.6)).overflow_y_scroll().flex_shrink_0().px_4().pb_2().child(div().max_w(px(920.)).w_full().mx_auto().flex().flex_col().gap_2().children(cards)))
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
                        .child(div().flex_1().text_color(theme::hex(0xfca5a5)).child(error))
                        .child(small_button("restart", "Relancer", None).on_click(cx.listener(|this, _, _, cx| this.restart(cx)))),
                )
            })
            .child(composer)
            .when_some(self.lightbox.clone(), |d, image| d.child(self.render_lightbox(image, cx)))
    }
}

impl ChatView {
    /// A message's Markdown with its file paths linked (kept until the message changes).
    pub(super) fn display_text(&mut self, index: usize) -> String {
        let item = &self.fold.items[index];
        let text = match &item.kind {
            ItemKind::User { text, .. } | ItemKind::Text { text, .. } => text,
            _ => return String::new(),
        };
        if let Some((rev, linked)) = self.linked.get(&item.id)
            && *rev == item.rev
        {
            return linked.clone();
        }
        let linked = super::links::link_file_paths(text, std::path::Path::new(&self.cwd));
        self.linked.insert(item.id.clone(), (item.rev, linked.clone()));
        linked
    }

    /// A user message or an answer, as Markdown with its links working.
    fn message_view(&mut self, index: usize, cx: &mut Context<Self>) -> TextView {
        let id = self.fold.items[index].id.clone();
        let view = match self.find_view(&id) {
            Some(view) => view,
            None => {
                let text = self.display_text(index);
                markdown(SharedString::from(id), &text)
            }
        };
        with_links(view, cx.weak_entity(), &self.cwd)
    }

    /// Images from the clipboard join the next message; true when the paste was one.
    fn paste_images(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut found = Vec::new();
        let mut refused = 0;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => match images::from_bytes(image.format, image.bytes.clone()) {
                    Some(a) => found.push(a),
                    None => refused += 1,
                },
                ClipboardEntry::ExternalPaths(paths) => {
                    for path in paths.paths().iter().filter(|p| images::format_of_path(p).is_some()) {
                        match images::from_path(path) {
                            Some(a) => found.push(a),
                            None => refused += 1,
                        }
                    }
                }
                _ => {}
            }
        }
        if refused > 0 {
            self.notice(Tone::Warning, &format!("{refused} image(s) ignorée(s) : PNG, JPEG, GIF ou WebP de 5 Mo au plus."), cx);
        }
        if found.is_empty() {
            return refused > 0;
        }
        self.attach(found, cx);
        true
    }

    fn pick_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Joindre".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let found: Vec<_> = paths.iter().filter_map(|p| images::from_path(p)).collect();
                let refused = paths.len() - found.len();
                this.attach(found, cx);
                if refused > 0 {
                    this.notice(Tone::Warning, &format!("{refused} fichier(s) ignoré(s) : PNG, JPEG, GIF ou WebP de 5 Mo au plus."), cx);
                }
                this.focus(window, cx);
            });
        })
        .detach();
    }

    /// Thumbnails waiting in the composer, each with a button to take it out.
    fn render_attachments(&self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_wrap().gap_1p5().px_2().pt_2().children(self.attachments.iter().enumerate().map(|(i, (_, image))| {
            div()
                .relative()
                .group("attachment")
                .size(px(56.))
                .overflow_hidden()
                .rounded_md()
                .border_1()
                .border_color(theme::line())
                .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                .child(
                    div()
                        .id(SharedString::from(format!("attachment-remove-{i}")))
                        .absolute()
                        .top(px(2.))
                        .right(px(2.))
                        .rounded_sm()
                        .p(px(1.))
                        .bg(theme::bg().opacity(0.8))
                        .cursor_pointer()
                        .invisible()
                        .group_hover("attachment", |d| d.visible())
                        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Retirer").build(window, cx))
                        .child(icons::icon("close").size(px(11.)).text_color(theme::fg()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if i < this.attachments.len() {
                                this.attachments.remove(i);
                            }
                            cx.notify();
                        })),
                )
        }))
    }

    /// A message's images; a click shows one full size.
    fn render_images(&mut self, row_id: &str, sent: &[ChatImage], cx: &mut Context<Self>) -> Div {
        let drawn = self.drawn_images.entry(row_id.to_string()).or_insert_with(|| sent.iter().filter_map(images::drawable).collect()).clone();
        let others = sent.len().saturating_sub(drawn.len());
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap_1p5()
            .mb_1()
            .children(drawn.into_iter().enumerate().map(|(i, image)| {
                div()
                    .id(SharedString::from(format!("{row_id}:image-{i}")))
                    .size(px(80.))
                    .overflow_hidden()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::line())
                    .cursor_pointer()
                    .hover(|d| d.border_color(theme::accent().opacity(0.6)))
                    .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.lightbox = Some(image.clone());
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
            }))
            .when(others > 0, |d| d.child(div().text_size(px(11.)).text_color(theme::faint()).child(format!("{others} image{} non affichable{}", plural_s(others), plural_s(others)))))
    }

    fn render_lightbox(&self, image: Arc<Image>, cx: &mut Context<Self>) -> impl IntoElement {
        deferred(
            div()
                .id("lightbox")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p_8()
                .bg(gpui_kit::black().opacity(0.8))
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.lightbox = None;
                    cx.notify();
                }))
                .child(img(image).max_w_full().max_h_full().object_fit(ObjectFit::Contain))
                .child(div().absolute().top_3().right_4().text_size(px(12.)).text_color(theme::muted()).child("Échap ou clic pour fermer")),
        )
        .with_priority(1)
    }
}

fn plural_s(n: usize) -> &'static str {
    if n > 1 { "s" } else { "" }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's own `test` macro would shadow Rust's.
    use super::{Block, blocks_of, fuzzy_score};
    use crate::chat::fold::ChatFold;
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
        let blocks = blocks_of(&fold.items);
        assert!(matches!(blocks[0], Block::Row(0)));
        assert!(matches!(&blocks[1], Block::Group { items, .. } if items == &vec![1, 2]));
        assert!(matches!(blocks[2], Block::Row(3)));
        assert!(matches!(blocks[3], Block::Row(4)));
        assert_eq!(fuzzy_score("src/chat/fold.rs", "fold"), Some(9));
        assert!(fuzzy_score("src/main.rs", "xyz").is_none());
    }
}
