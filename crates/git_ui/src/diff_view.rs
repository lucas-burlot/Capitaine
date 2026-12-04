//! A diff tab: one side of a file against another (index → disk, HEAD → index, a stash, an AI
//! conflict resolution under review), side by side or unified, with line numbers.

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use git::{Blob, Side, read_side};
use ui::{icons, theme};

pub struct DiffRequest {
    /// Identity: reopening the same diff brings its tab back.
    pub key: String,
    pub title: String,
    pub repo_root: String,
    pub path: String,
    pub original: Side,
    pub modified: Side,
    /// An AI conflict resolution: the tab offers to accept or reject it.
    pub resolution: Option<String>,
}

pub enum DiffViewEvent {
    AcceptResolution { path: String, content: String },
    RejectResolution { path: String },
}

#[derive(Clone)]
struct Row {
    old: Option<(usize, String)>,
    new: Option<(usize, String)>,
    /// '-', '+', ' ', or '~' for a modified pair shown side by side.
    tag: char,
}

pub struct DiffView {
    pub key: String,
    pub title: String,
    pub path: String,
    repo_root: String,
    original: Side,
    modified: Side,
    resolution: Option<String>,
    rows: Vec<Row>,
    added: usize,
    removed: usize,
    notice: Option<String>,
    side_by_side: bool,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
}

impl EventEmitter<DiffViewEvent> for DiffView {}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DiffView {
    pub fn new(request: DiffRequest, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            key: request.key,
            title: request.title,
            path: request.path,
            repo_root: request.repo_root,
            original: request.original,
            modified: request.modified,
            resolution: request.resolution,
            rows: Vec::new(),
            added: 0,
            removed: 0,
            notice: Some("Chargement…".into()),
            side_by_side: true,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
        };
        view.reload(cx);
        view
    }

    /// Reads both sides again (the file changed on disk, the index moved…).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let (root, original, modified) = (self.repo_root.clone(), self.original.clone(), self.modified.clone());
        cx.spawn(async move |this, cx| {
            let (a, b) = cx
                .background_executor()
                .spawn(async move { (read_side(&root, &original), read_side(&root, &modified)) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.set_blobs(a, b);
                cx.notify();
            });
        })
        .detach();
    }

    fn set_blobs(&mut self, a: Blob, b: Blob) {
        let text = |blob: &Blob| match blob {
            Blob::Text(t) => Some(t.clone()),
            Blob::Missing => Some(String::new()),
            Blob::Binary => None,
        };
        let (Some(before), Some(after)) = (text(&a), text(&b)) else {
            self.rows.clear();
            self.notice = Some("Fichier binaire : pas de diff à montrer.".into());
            return;
        };
        self.notice = match (&a, &b) {
            (Blob::Missing, Blob::Missing) => Some("Le fichier n’existe d’aucun côté.".into()),
            _ if before == after => Some("Aucune différence.".into()),
            _ => None,
        };
        let (rows, added, removed) = compute_rows(&before, &after);
        // Open on the first change, with a few lines of context above it.
        let paired = if self.side_by_side { pair_rows(&rows) } else { rows.clone() };
        if let Some(first) = paired.iter().position(|r| r.tag != ' ') {
            self.scroll.scroll_to_item(first.saturating_sub(3), ScrollStrategy::Top);
        }
        self.rows = rows;
        self.added = added;
        self.removed = removed;
    }

    fn render_row(&self, row: &Row, side_by_side: bool) -> AnyElement {
        let number = |n: Option<usize>| {
            div()
                .w(px(44.))
                .flex_shrink_0()
                .pr_2()
                .text_right()
                .text_color(theme::faint())
                .child(n.map(|n| n.to_string()).unwrap_or_default())
        };
        let line_bg = |tag: char, old: bool| match (tag, old) {
            ('-', _) | ('~', true) => theme::danger().opacity(0.13),
            ('+', _) | ('~', false) => theme::done().opacity(0.13),
            _ => transparent_black(),
        };
        let text_of =
            |cell: &Option<(usize, String)>| cell.as_ref().map(|(_, t)| t.replace('\t', "    ")).unwrap_or_default();
        if side_by_side {
            let half = |cell: &Option<(usize, String)>, old: bool| {
                let present = cell.is_some();
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .when(present, |d| d.bg(line_bg(row.tag, old)))
                    .when(!present && row.tag != ' ', |d| d.bg(theme::panel()))
                    .child(number(cell.as_ref().map(|(n, _)| *n)))
                    .child(div().flex_1().min_w_0().whitespace_nowrap().child(text_of(cell)))
            };
            div()
                .flex()
                .w_full()
                .h(px(18.))
                .child(half(&row.old, true))
                .child(div().w(px(1.)).h_full().bg(theme::line()))
                .child(half(&row.new, false))
                .into_any_element()
        } else {
            let (bg, sign, text) = match row.tag {
                '-' => (line_bg('-', true), "-", text_of(&row.old)),
                '+' => (line_bg('+', false), "+", text_of(&row.new)),
                _ => (transparent_black(), " ", text_of(&row.new)),
            };
            div()
                .flex()
                .w_full()
                .h(px(18.))
                .bg(bg)
                .child(number(row.old.as_ref().map(|(n, _)| *n)))
                .child(number(row.new.as_ref().map(|(n, _)| *n)))
                .child(div().w(px(14.)).flex_shrink_0().text_color(theme::faint()).child(sign))
                .child(div().flex_1().whitespace_nowrap().child(text))
                .into_any_element()
        }
    }
}

/// Line pairs for display. Side by side, a run of deletions facing a run of insertions shares rows.
fn compute_rows(before: &str, after: &str) -> (Vec<Row>, usize, usize) {
    let diff = similar::TextDiff::from_lines(before, after);
    let mut rows = Vec::new();
    let (mut added, mut removed) = (0, 0);
    for op in diff.ops() {
        for change in diff.iter_changes(op) {
            let text = change.value().trim_end_matches(['\n', '\r']).to_string();
            let old = change.old_index().map(|i| (i + 1, text.clone()));
            let new = change.new_index().map(|i| (i + 1, text));
            match change.tag() {
                similar::ChangeTag::Equal => rows.push(Row { old, new, tag: ' ' }),
                similar::ChangeTag::Delete => {
                    removed += 1;
                    rows.push(Row { old, new: None, tag: '-' });
                }
                similar::ChangeTag::Insert => {
                    added += 1;
                    rows.push(Row { old: None, new, tag: '+' });
                }
            }
        }
    }
    (rows, added, removed)
}

/// Side by side: each deletion faces the insertion at the same rank of its block.
fn pair_rows(rows: &[Row]) -> Vec<Row> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        if rows[i].tag != '-' {
            out.push(rows[i].clone());
            i += 1;
            continue;
        }
        let dels: Vec<&Row> = rows[i..].iter().take_while(|r| r.tag == '-').collect();
        let ins: Vec<&Row> = rows[i + dels.len()..].iter().take_while(|r| r.tag == '+').collect();
        for k in 0..dels.len().max(ins.len()) {
            let old = dels.get(k).and_then(|r| r.old.clone());
            let new = ins.get(k).and_then(|r| r.new.clone());
            let tag = match (&old, &new) {
                (Some(_), Some(_)) => '~',
                (Some(_), None) => '-',
                _ => '+',
            };
            out.push(Row { old, new, tag });
        }
        i += dels.len() + ins.len();
    }
    out
}

impl Render for DiffView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = if self.side_by_side { pair_rows(&self.rows) } else { self.rows.clone() };
        let count = rows.len();
        let side_by_side = self.side_by_side;
        let resolution = self.resolution.clone();
        let path = self.path.clone();
        let entity = cx.entity();

        div()
            .id("diff")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .h(px(32.))
                    .px_3()
                    .border_b_1()
                    .border_color(theme::line())
                    .text_size(px(12.))
                    .child(icons::icon("file-pen").size(px(13.)))
                    .child(div().min_w_0().truncate().font_family(theme::mono_family()).child(self.title.clone()))
                    .child(div().text_color(theme::done()).child(format!("+{}", self.added)))
                    .child(div().text_color(theme::danger()).child(format!("−{}", self.removed)))
                    .child(div().flex_1())
                    .when_some(resolution.clone(), |d, content| {
                        let (accept_path, reject_path) = (path.clone(), path.clone());
                        d.child(
                            div()
                                .id("accept")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(theme::accent())
                                .text_color(theme::bg())
                                .font_weight(FontWeight::MEDIUM)
                                .child("Accepter la proposition")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(DiffViewEvent::AcceptResolution {
                                        path: accept_path.clone(),
                                        content: content.clone(),
                                    })
                                })),
                        )
                        .child(
                            div()
                                .id("reject")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .border_1()
                                .border_color(theme::line())
                                .child("Rejeter")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(DiffViewEvent::RejectResolution { path: reject_path.clone() })
                                })),
                        )
                    })
                    .child(
                        div()
                            .id("layout")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(theme::muted())
                            .hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                            .child(if side_by_side { "Vue unifiée" } else { "Côte à côte" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.side_by_side = !this.side_by_side;
                                cx.notify();
                            })),
                    ),
            )
            .child(match &self.notice {
                Some(notice) if count == 0 || notice == "Chargement…" => div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(theme::muted())
                    .child(notice.clone())
                    .into_any_element(),
                _ => uniform_list("diff-lines", count, move |range, _, cx| {
                    let view = entity.read(cx);
                    range.map(|i| view.render_row(&rows[i], side_by_side)).collect()
                })
                .track_scroll(&self.scroll)
                .flex_1()
                .font_family(theme::mono_family())
                .text_size(px(12.))
                .into_any_element(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_rows, pair_rows};

    #[test]
    fn pairs_changed_lines() {
        let (rows, added, removed) = compute_rows("a\nb\nc\n", "a\nB\nc\nd\n");
        assert_eq!((added, removed), (2, 1));
        let paired = pair_rows(&rows);
        assert_eq!(paired.iter().map(|r| r.tag).collect::<String>(), " ~ +");
    }
}
