//! A diff tab: one side of a file against another (index → disk, HEAD → index, a stash, an AI
//! conflict resolution under review), side by side or unified, highlighted with Tree-sitter, the
//! changed words emphasised and the unchanged stretches folded (click to unfold).

use gpui_kit::component::diff::{Diff, DiffFile, DiffHoverHighlight, DiffHunkSeparator, DiffMode, DiffState};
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
                None => Diff::new(&self.state)
                    .header_visible(false)
                    .hunk_separator(DiffHunkSeparator::LineInfo)
                    .hover_highlight(DiffHoverHighlight::Line)
                    .flex_1()
                    .min_h_0()
                    .into_any_element(),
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
