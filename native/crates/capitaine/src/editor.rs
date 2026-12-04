//! An editor tab: one file, highlighted with Tree-sitter. It reloads when an agent changes the file
//! on disk (unless you have unsaved changes), and Markdown files get a preview side by side.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::files::{FileContent, modified_at, read_text};
use crate::{icons, theme};

pub enum EditorEvent {
    /// Saved, or the unsaved state changed: the tab title follows.
    DirtyChanged,
    Focused,
}

enum Load {
    Loading,
    Ready,
    /// Can't be edited here (binary, too large, gone).
    Unavailable(String),
}

pub struct EditorView {
    pub path: PathBuf,
    state: Entity<EditorState>,
    load: Load,
    /// The text as last read or saved, to tell unsaved changes.
    saved: String,
    pub dirty: bool,
    modified: Option<SystemTime>,
    /// The file changed on disk while you had unsaved changes.
    changed_on_disk: bool,
    preview: bool,
    error: Option<String>,
    focus: FocusHandle,
    /// The value set by a load, whose Change event isn't an edit.
    loading_value: bool,
    /// Text read from disk, put into the editor at the next render.
    pending_text: Option<String>,
    _subscriptions: Vec<Subscription>,
    _poll: Task<()>,
}

impl EventEmitter<EditorEvent> for EditorView {}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

const POLL: Duration = Duration::from_secs(1);

/// Tree-sitter grammar for a file name (gpui-component's names).
pub fn language_for(path: &std::path::Path) -> &'static str {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    match name.as_str() {
        "makefile" | "gnumakefile" => return "make",
        "cmakelists.txt" => return "cmake",
        "dockerfile" => return "bash",
        _ if name.starts_with(".env") => return "bash",
        _ => {}
    }
    match name.rsplit('.').next().unwrap_or_default() {
        "rs" => "rust",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "json" | "jsonc" | "json5" => "json",
        "toml" => "toml",
        "md" | "markdown" | "mdx" => "markdown",
        "py" | "pyi" => "python",
        "go" => "go",
        "rb" | "rake" | "gemspec" => "ruby",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "cs" => "csharp",
        "css" | "scss" | "less" => "css",
        "html" | "htm" | "xhtml" | "vue" => "html",
        "svelte" => "svelte",
        "astro" => "astro",
        "sh" | "bash" | "zsh" | "fish" => "bash",
        "yml" | "yaml" => "yaml",
        "sql" => "sql",
        "php" => "php",
        "lua" => "lua",
        "swift" => "swift",
        "zig" => "zig",
        "scala" => "scala",
        "ex" | "exs" => "elixir",
        "graphql" | "gql" => "graphql",
        "proto" => "proto",
        "diff" | "patch" => "diff",
        "erb" => "erb",
        "ejs" => "ejs",
        _ => "text",
    }
}

impl EditorView {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = language_for(&path);
        let state = cx.new(|cx| EditorState::new(window, cx).language(language).line_number(true).searchable(true));
        let subscription = cx.subscribe_in(&state, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                if this.loading_value {
                    return;
                }
                let dirty = this.state.read(cx).value().as_ref() != this.saved;
                if dirty != this.dirty {
                    this.dirty = dirty;
                    cx.emit(EditorEvent::DirtyChanged);
                }
                cx.notify();
            }
            InputEvent::Focus => cx.emit(EditorEvent::Focused),
            _ => {}
        });
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let Ok(path) = this.update(cx, |this, _| this.path.clone()) else { break };
                let modified = cx.background_executor().spawn(async move { modified_at(&path) }).await;
                if this.update(cx, |this, cx| this.on_disk_check(modified, cx)).is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            path,
            state,
            load: Load::Loading,
            saved: String::new(),
            dirty: false,
            modified: None,
            changed_on_disk: false,
            preview: false,
            error: None,
            focus: cx.focus_handle(),
            loading_value: false,
            pending_text: None,
            _subscriptions: vec![subscription],
            _poll: poll,
        };
        this.reload(cx);
        this
    }

    pub fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn is_markdown(&self) -> bool {
        language_for(&self.path) == "markdown"
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.state.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Follows a rename made in the explorer.
    pub fn set_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.path = path;
        cx.emit(EditorEvent::DirtyChanged);
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        cx.spawn(async move |this, cx| {
            let content = cx.background_executor().spawn(async move { read_text(&path) }).await;
            let _ = this.update(cx, |this, cx| {
                this.load = match content {
                    FileContent::Text { content, modified } => {
                        this.saved = content.clone();
                        this.modified = modified;
                        this.pending_text = Some(content);
                        Load::Ready
                    }
                    FileContent::Binary => Load::Unavailable("Fichier binaire : il ne s’ouvre pas dans l’éditeur.".into()),
                    FileContent::TooLarge(size) => Load::Unavailable(format!("Fichier trop volumineux pour l’éditeur ({} Mo).", size / 1_000_000)),
                    FileContent::Missing => Load::Unavailable("Le fichier n’existe plus.".into()),
                };
                if this.dirty {
                    this.dirty = false;
                    cx.emit(EditorEvent::DirtyChanged);
                }
                this.changed_on_disk = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn on_disk_check(&mut self, modified: Option<SystemTime>, cx: &mut Context<Self>) {
        if modified.is_none() || modified == self.modified || !matches!(self.load, Load::Ready) {
            return;
        }
        // An agent wrote the file: take its version, unless you were editing it too.
        if self.dirty {
            if !self.changed_on_disk {
                self.changed_on_disk = true;
                cx.notify();
            }
        } else {
            self.reload(cx);
        }
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let text = self.state.read(cx).value().to_string();
        match std::fs::write(&self.path, &text) {
            Ok(()) => {
                self.saved = text;
                self.modified = modified_at(&self.path);
                self.changed_on_disk = false;
                self.error = None;
                if self.dirty {
                    self.dirty = false;
                    cx.emit(EditorEvent::DirtyChanged);
                }
            }
            Err(error) => self.error = Some(format!("Enregistrement impossible : {error}")),
        }
        cx.notify();
    }

    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.is_markdown() {
            self.preview = !self.preview;
            cx.notify();
        }
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A loaded text goes into the editor here, where the window is at hand.
        if let Some(text) = self.pending_text.take() {
            self.loading_value = true;
            self.state.update(cx, |state, cx| state.set_value(text, window, cx));
            self.loading_value = false;
        }
        let save_key = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
        let body = match &self.load {
            Load::Loading => div().flex_1().into_any_element(),
            Load::Unavailable(reason) => {
                let path = self.path.clone();
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .text_size(px(13.))
                    .text_color(theme::muted())
                    .child(reason.clone())
                    .child(
                        div()
                            .id("open-external")
                            .px_3()
                            .py_1p5()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(theme::panel_2())
                            .text_color(theme::fg())
                            .hover(|d| d.bg(theme::line()))
                            .child("Ouvrir avec l’application par défaut")
                            .on_click(move |_, _, cx| cx.open_url(&format!("file://{}", path.display()))),
                    )
                    .into_any_element()
            }
            Load::Ready => {
                let editor = div().flex_1().min_w_0().h_full().child(Editor::new(&self.state).appearance(false).h_full());
                if self.preview {
                    let text = self.state.read(cx).value().to_string();
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(editor)
                        .child(div().w(px(1.)).h_full().bg(theme::line()))
                        .child(
                            div()
                                .id("markdown-preview")
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .overflow_y_scroll()
                                .px_6()
                                .py_4()
                                .text_size(px(14.))
                                .child(TextView::markdown(SharedString::from(format!("preview-{}", self.path.display())), text).selectable(true)),
                        )
                        .into_any_element()
                } else {
                    div().flex().flex_1().min_h_0().child(editor).into_any_element()
                }
            }
        };
        div()
            .id("editor")
            .key_context("FileEditor")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let k = &event.keystroke;
                let primary = if save_key == "cmd" { k.modifiers.platform } else { k.modifiers.control };
                if primary && !k.modifiers.alt && k.key == "s" {
                    this.save(cx);
                    cx.stop_propagation();
                }
            }))
            .child(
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
                    .child(crate::files::icons::file_icon(&self.name(), false, false).size(px(14.)))
                    .child(div().min_w_0().truncate().font_family(theme::mono_family()).text_color(theme::muted()).child(crate::paths::tildify(&self.path.to_string_lossy())))
                    .when(self.dirty, |d| d.child(div().text_color(theme::accent()).child("● non enregistré")))
                    .child(div().flex_1())
                    .when(self.is_markdown(), |d| {
                        d.child(
                            div()
                                .id("toggle-preview")
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .py(px(2.))
                                .rounded_md()
                                .cursor_pointer()
                                .text_color(if self.preview { theme::accent() } else { theme::muted() })
                                .hover(|d| d.bg(theme::panel_2()))
                                .child(icons::icon("eye").size(px(12.)))
                                .child("Aperçu")
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx))),
                        )
                    }),
            )
            .when(self.changed_on_disk, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_1p5()
                        .bg(theme::waiting().opacity(0.08))
                        .border_b_1()
                        .border_color(theme::waiting().opacity(0.3))
                        .text_size(px(12.))
                        .child(div().flex_1().child("Le fichier a changé sur le disque pendant que tu le modifiais."))
                        .child(div().id("take-disk").cursor_pointer().text_color(theme::accent()).child("Prendre la version du disque").on_click(cx.listener(|this, _, _, cx| this.reload(cx))))
                        .child(div().id("keep-mine").cursor_pointer().text_color(theme::muted()).child("Garder mes changements").on_click(cx.listener(|this, _, _, cx| {
                            this.changed_on_disk = false;
                            this.modified = modified_at(&this.path);
                            cx.notify();
                        }))),
                )
            })
            .when_some(self.error.clone(), |d, error| d.child(div().px_3().py_1().bg(theme::danger().opacity(0.08)).text_size(px(12.)).text_color(theme::hex(0xfca5a5)).child(error)))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::language_for;
    use std::path::Path;

    #[test]
    fn picks_grammars() {
        assert_eq!(language_for(Path::new("src/main.rs")), "rust");
        assert_eq!(language_for(Path::new("App.tsx")), "tsx");
        assert_eq!(language_for(Path::new("Makefile")), "make");
        assert_eq!(language_for(Path::new(".env.local")), "bash");
        assert_eq!(language_for(Path::new("notes")), "text");
    }
}
