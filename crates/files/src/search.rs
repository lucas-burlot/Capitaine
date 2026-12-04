//! "Retrouver un fichier" (Ctrl+Shift+P / Cmd+P): a few letters of its name, Enter to open it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::fuzzy_score;
use ui::file_icons::file_icon;
use ui::theme;

pub enum SearchEvent {
    Open(PathBuf),
    Dismiss,
}

pub struct FileSearch {
    root: String,
    input: Entity<InputState>,
    files: Vec<String>,
    loaded_at: Option<Instant>,
    selected: usize,
    _subscription: Subscription,
}

impl EventEmitter<SearchEvent> for FileSearch {}

// Agents add and remove files all the time: the list is read again when older than this.
const MAX_AGE: Duration = Duration::from_secs(5);
const SHOWN: usize = 50;

impl FileSearch {
    pub fn new(root: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Retrouver un fichier par son nom…"));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                this.selected = 0;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.open_selected(cx),
            _ => {}
        });
        let mut this =
            Self { root, input, files: Vec::new(), loaded_at: None, selected: 0, _subscription: subscription };
        this.load(cx);
        this
    }

    /// Opened again: back to an empty query, the list read again if it's stale.
    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.set_value("", window, cx));
        self.selected = 0;
        if self.loaded_at.is_none_or(|t| t.elapsed() > MAX_AGE) {
            self.load(cx);
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let files = cx.background_executor().spawn(async move { super::project_files(&root) }).await;
            let _ = this.update(cx, |this, cx| {
                this.files = files;
                this.loaded_at = Some(Instant::now());
                cx.notify();
            });
        })
        .detach();
    }

    fn matches(&self, cx: &App) -> Vec<String> {
        let query = self.input.read(cx).value().trim().to_lowercase().replace(' ', "");
        let mut scored: Vec<(usize, &String)> =
            self.files.iter().filter_map(|f| fuzzy_score(&f.to_lowercase(), &query).map(|s| (s, f))).collect();
        scored.sort_by_key(|(s, f)| (*s, f.len()));
        scored.into_iter().take(SHOWN).map(|(_, f)| f.clone()).collect()
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.matches(cx).get(self.selected) {
            cx.emit(SearchEvent::Open(PathBuf::from(&self.root).join(path)));
        }
    }
}

impl Render for FileSearch {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let matches = self.matches(cx);
        let count = matches.len();
        let selected = self.selected.min(count.saturating_sub(1));
        div()
            .id("file-search")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .pt(px(80.))
            .bg(black().opacity(0.35))
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(SearchEvent::Dismiss)))
            .capture_key_down(cx.listener(
                move |this, event: &KeyDownEvent, _, cx| match event.keystroke.key.as_str() {
                    "up" => {
                        this.selected = this.selected.saturating_sub(1);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "down" => {
                        this.selected = (this.selected + 1).min(count.saturating_sub(1));
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "escape" => {
                        cx.stop_propagation();
                        cx.emit(SearchEvent::Dismiss);
                    }
                    _ => {}
                },
            ))
            .child(
                div()
                    .w(px(560.))
                    .max_h(px(460.))
                    .flex()
                    .flex_col()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::panel())
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().p_2().border_b_1().border_color(theme::line()).child(Input::new(&self.input)))
                    .child(
                        div()
                            .id("file-search-results")
                            .flex_1()
                            .overflow_y_scroll()
                            .py_1()
                            .when(count == 0, |d| {
                                d.child(div().px_3().py_2().text_size(px(12.)).text_color(theme::faint()).child(
                                    if self.loaded_at.is_none() {
                                        "Lecture des fichiers…"
                                    } else {
                                        "Aucun fichier ne correspond."
                                    },
                                ))
                            })
                            .children(matches.into_iter().enumerate().map(|(i, path)| {
                                let (name, dir) = match path.rfind('/') {
                                    Some(at) => (path[at + 1..].to_string(), path[..at].to_string()),
                                    None => (path.clone(), String::new()),
                                };
                                let full = PathBuf::from(&self.root).join(&path);
                                div()
                                    .id(SharedString::from(format!("found-{path}")))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .py_1()
                                    .cursor_pointer()
                                    .text_size(px(13.))
                                    .when(i == selected, |d| d.bg(theme::panel_2()))
                                    .hover(|d| d.bg(theme::panel_2()))
                                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(SearchEvent::Open(full.clone()))))
                                    .child(file_icon(&name, false, false))
                                    .child(div().flex_shrink_0().child(name))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(theme::faint())
                                            .child(dir),
                                    )
                            })),
                    ),
            )
    }
}
