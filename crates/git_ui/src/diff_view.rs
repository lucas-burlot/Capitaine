//! A diff tab: one side of a file against another (index → disk, HEAD → index, a stash, an AI
//! conflict resolution under review), side by side or unified, highlighted with Tree-sitter, the
//! changed words emphasised and the unchanged stretches folded (click to unfold).

use gpui_kit::component::diff::{
    Diff, DiffAnnotation, DiffFile, DiffHoverHighlight, DiffHunkSeparator, DiffLinePosition, DiffLineRange, DiffMode,
    DiffSide, DiffState,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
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
    AcceptResolution {
        path: String,
        content: String,
    },
    RejectResolution {
        path: String,
    },
    /// A review comment was added, saved or removed.
    CommentsChanged,
}

/// A comment on lines of the diff, for Claude: written in place, then sent with the others.
struct Comment {
    id: usize,
    range: DiffLineRange,
    input: Entity<InputState>,
    /// The text once saved; None while it's being written.
    saved: Option<String>,
    _subscription: Subscription,
}

/// A saved comment, as it goes to Claude.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewComment {
    pub path: String,
    /// On the new side of the file (or the old one, for removed lines).
    pub removed_side: bool,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl ReviewComment {
    /// `src/a.rs ligne 12` or `src/a.rs lignes 12 à 15`, "(avant le changement)" for removed lines.
    pub fn place(&self) -> String {
        let lines = if self.start == self.end {
            format!("ligne {}", self.start)
        } else {
            format!("lignes {} à {}", self.start, self.end)
        };
        let side = if self.removed_side { " (avant le changement)" } else { "" };
        format!("{} {lines}{side}", self.path)
    }
}

pub struct DiffView {
    pub key: String,
    pub title: String,
    pub path: String,
    repo_root: String,
    original: Side,
    modified: Side,
    resolution: Option<String>,
    state: Entity<DiffState>,
    added: usize,
    removed: usize,
    notice: Option<String>,
    side_by_side: bool,
    /// Lines can be commented (the full-screen review).
    commentable: bool,
    comments: Vec<Comment>,
    next_comment: usize,
}

impl EventEmitter<DiffViewEvent> for DiffView {}

impl Focusable for DiffView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.focus_handle(cx)
    }
}

impl DiffView {
    pub fn new(request: DiffRequest, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| DiffState::new([], cx).with_mode(DiffMode::Split));
        let mut view = Self {
            key: request.key,
            title: request.title,
            path: request.path,
            repo_root: request.repo_root,
            original: request.original,
            modified: request.modified,
            resolution: request.resolution,
            state,
            added: 0,
            removed: 0,
            notice: Some("Chargement…".into()),
            side_by_side: true,
            commentable: false,
            comments: Vec::new(),
            next_comment: 0,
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
                this.set_blobs(a, b, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn set_blobs(&mut self, a: Blob, b: Blob, cx: &mut Context<Self>) {
        let text = |blob: &Blob| match blob {
            Blob::Text(t) => Some(t.clone()),
            Blob::Missing => Some(String::new()),
            Blob::Binary => None,
        };
        let (Some(before), Some(after)) = (text(&a), text(&b)) else {
            self.state.update(cx, |state, cx| state.set_files([], cx));
            self.notice = Some("Fichier binaire : pas de diff à montrer.".into());
            return;
        };
        self.notice = match (&a, &b) {
            (Blob::Missing, Blob::Missing) => Some("Le fichier n’existe d’aucun côté.".into()),
            _ if before == after => Some("Aucune différence.".into()),
            _ => None,
        };
        let patch =
            whole_file_patch(&self.path, &before, &after, matches!(a, Blob::Missing), matches!(b, Blob::Missing));
        // The editor's grammars, which include the ones the app adds (XML…).
        let language = ui::languages::language_for(std::path::Path::new(&self.path));
        let files = match DiffFile::parse(&patch) {
            Ok(files) => files.into_iter().map(|file| file.with_language(language)).collect(),
            Err(error) => {
                log::warn!("diff of {}: {error}", self.path);
                self.notice = Some("Impossible d’afficher ce diff.".into());
                Vec::new()
            }
        };
        self.added = files.iter().map(|f| f.additions()).sum();
        self.removed = files.iter().map(|f| f.deletions()).sum();
        self.state.update(cx, |state, cx| state.set_files(files, cx));
    }

    /// Lets lines be commented: a + beside the hovered line, or the selected ones.
    pub fn set_commentable(&mut self, commentable: bool, cx: &mut Context<Self>) {
        self.commentable = commentable;
        cx.notify();
    }

    /// The saved comments, in the order they were written.
    pub fn comments(&self) -> Vec<ReviewComment> {
        self.comments
            .iter()
            .filter_map(|c| {
                let text = c.saved.clone()?;
                let removed_side = c.range.side() == DiffSide::Original && c.range.end_side() == DiffSide::Original;
                let (start, end) = (c.range.start().min(c.range.end()), c.range.start().max(c.range.end()));
                Some(ReviewComment { path: self.path.clone(), removed_side, start, end, text })
            })
            .collect()
    }

    /// A saved comment on a line of the new side (the screenshot tool).
    #[cfg(feature = "headless")]
    pub fn comment_line(&mut self, line: usize, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let range = DiffLineRange::new(self.path.clone(), DiffSide::Modified, line, line);
        self.add_comment(range, window, cx);
        if let Some(comment) = self.comments.last_mut() {
            comment.saved = Some(text.to_string());
        }
        cx.emit(DiffViewEvent::CommentsChanged);
    }

    /// The comments went to Claude: they're cleared.
    pub fn clear_comments(&mut self, cx: &mut Context<Self>) {
        self.comments.clear();
        cx.emit(DiffViewEvent::CommentsChanged);
        cx.notify();
    }

    fn add_comment(&mut self, range: DiffLineRange, window: &mut Window, cx: &mut Context<Self>) {
        // One comment being written at a time: an empty draft gives way to the new one.
        self.comments.retain(|c| c.saved.is_some() || !c.input.read(cx).value().trim().is_empty());
        let id = self.next_comment;
        self.next_comment += 1;
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Ton commentaire pour l’agent… (Entrée pour l’enregistrer)")
        });
        let subscription = cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save_comment(id, cx);
            }
        });
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.comments.push(Comment { id, range, input, saved: None, _subscription: subscription });
        cx.notify();
    }

    fn save_comment(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(comment) = self.comments.iter_mut().find(|c| c.id == id) else { return };
        let text = comment.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            self.comments.retain(|c| c.id != id);
        } else {
            comment.saved = Some(text);
        }
        cx.emit(DiffViewEvent::CommentsChanged);
        cx.notify();
    }

    fn edit_comment(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(comment) = self.comments.iter_mut().find(|c| c.id == id) else { return };
        if let Some(text) = comment.saved.take() {
            comment.input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        window.focus(&comment.input.read(cx).focus_handle(cx), cx);
        cx.emit(DiffViewEvent::CommentsChanged);
        cx.notify();
    }

    fn remove_comment(&mut self, id: usize, cx: &mut Context<Self>) {
        self.comments.retain(|c| c.id != id);
        cx.emit(DiffViewEvent::CommentsChanged);
        cx.notify();
    }

    /// A comment under its lines: the text, or the field it's written in.
    fn render_comment(&self, id: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(comment) = self.comments.iter().find(|c| c.id == id) else { return div().into_any_element() };
        let place = {
            let (a, b) =
                (comment.range.start().min(comment.range.end()), comment.range.start().max(comment.range.end()));
            if a == b { format!("sur la ligne {a}") } else { format!("sur les lignes {a} à {b}") }
        };
        let action = |label: &'static str, accent: bool| {
            div()
                .id(SharedString::from(format!("comment-{id}-{label}")))
                .px_2()
                .py(px(3.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .map(|d| {
                    if accent {
                        d.bg(theme::accent()).text_color(theme::on_accent()).hover(|d| d.bg(theme::accent_hover()))
                    } else {
                        d.text_color(theme::muted()).hover(|d| d.bg(theme::panel_2()).text_color(theme::fg()))
                    }
                })
                .child(label)
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .my_2()
            .mx_4()
            .max_w(px(560.))
            .px(px(13.))
            .py(px(11.))
            .rounded(px(10.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::line_strong())
            .font_family(theme::current_ui_family())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::accent())
                            .child("TOI"),
                    )
                    .child(div().text_size(px(12.)).text_color(theme::muted()).child(place)),
            )
            .child(match &comment.saved {
                Some(text) => div().text_size(px(13.5)).child(text.clone()).into_any_element(),
                None => Input::new(&comment.input).into_any_element(),
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(theme::muted()).child(
                        if comment.saved.is_some() {
                            "Partira avec tes autres commentaires."
                        } else {
                            "Entrée pour l’enregistrer."
                        },
                    ))
                    .map(|d| {
                        if comment.saved.is_some() {
                            d.child(
                                action("Modifier", false).on_click(
                                    cx.listener(move |this, _, window, cx| this.edit_comment(id, window, cx)),
                                ),
                            )
                        } else {
                            d.child(
                                action("Enregistrer", true)
                                    .on_click(cx.listener(move |this, _, _, cx| this.save_comment(id, cx))),
                            )
                        }
                    })
                    .child(
                        action("Supprimer", false)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_comment(id, cx))),
                    ),
            )
            .into_any_element()
    }

    fn toggle_layout(&mut self, cx: &mut Context<Self>) {
        self.side_by_side = !self.side_by_side;
        let mode = if self.side_by_side { DiffMode::Split } else { DiffMode::Unified };
        self.state.update(cx, |state, cx| state.set_mode(mode, cx));
        cx.notify();
    }
}

/// A unified patch carrying the whole file as context: the viewer folds the unchanged stretches
/// itself and can unfold them, which it can't do with lines a patch leaves out.
fn whole_file_patch(path: &str, before: &str, after: &str, created: bool, deleted: bool) -> String {
    let context = before.lines().count().max(after.lines().count()) + 1;
    let old = if created { "/dev/null".to_string() } else { format!("a/{path}") };
    let new = if deleted { "/dev/null".to_string() } else { format!("b/{path}") };
    similar::TextDiff::from_lines(before, after).unified_diff().context_radius(context).header(&old, &new).to_string()
}

impl Render for DiffView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let side_by_side = self.side_by_side;
        let resolution = self.resolution.clone();
        let path = self.path.clone();

        div()
            .id("diff")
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
                    .h(px(40.))
                    .pl_4()
                    .pr_3()
                    .border_b_1()
                    .border_color(theme::line())
                    .text_size(px(12.5))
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
                                .text_color(theme::on_accent())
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
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_layout(cx))),
                    ),
            )
            .child(match &self.notice {
                Some(notice) => div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(theme::muted())
                    .child(notice.clone())
                    .into_any_element(),
                None => {
                    let diff = Diff::new(&self.state)
                        .header_visible(false)
                        .hunk_separator(DiffHunkSeparator::LineInfo)
                        .hover_highlight(DiffHoverHighlight::Line);
                    let diff = if self.commentable {
                        let weak = cx.weak_entity();
                        let annotations: Vec<DiffAnnotation> = self
                            .comments
                            .iter()
                            .map(|c| {
                                let at =
                                    DiffLinePosition::new(c.range.path().clone(), c.range.end_side(), c.range.end());
                                DiffAnnotation::line(SharedString::from(format!("comment-{}", c.id)), at)
                            })
                            .collect();
                        let (add, show) = (weak.clone(), weak);
                        diff.annotations(annotations)
                            .on_add_annotation(move |range, window, cx| {
                                let range = range.clone();
                                let _ = add.update(cx, |this, cx| this.add_comment(range, window, cx));
                            })
                            .render_annotation(move |annotation, _, cx| {
                                let id = annotation
                                    .id()
                                    .to_string()
                                    .rsplit('-')
                                    .next()
                                    .and_then(|n| n.parse::<usize>().ok())
                                    .unwrap_or(usize::MAX);
                                show.update(cx, |this, cx| this.render_comment(id, cx))
                                    .unwrap_or_else(|_| div().into_any_element())
                            })
                    } else {
                        diff
                    };
                    diff.flex_1().min_h_0().into_any_element()
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::whole_file_patch;
    use gpui_kit::component::diff::DiffFile;

    #[test]
    fn keeps_the_whole_file_as_context() {
        let before = (1..=40).map(|i| format!("line {i}\n")).collect::<String>();
        let after = before.replace("line 20\n", "line twenty\n") + "line 41";
        let files = DiffFile::parse(&whole_file_patch("src/a.rs", &before, &after, false, false)).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].additions(), files[0].deletions()), (2, 1));
        assert_eq!(files[0].language().as_ref(), "rust");
        // Every line of the new side is in the patch, not just the hunk around the change.
        assert_eq!(
            files[0].source_lines().filter(|(p, _)| p.side() == gpui_kit::component::diff::DiffSide::Modified).count(),
            41
        );
    }

    #[test]
    fn marks_created_files() {
        let files = DiffFile::parse(&whole_file_patch("new.txt", "", "a\nb\n", true, false)).unwrap();
        assert_eq!((files[0].additions(), files[0].deletions()), (2, 0));
    }
}
