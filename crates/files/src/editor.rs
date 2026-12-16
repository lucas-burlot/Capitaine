//! An editor tab: one file, highlighted with Tree-sitter. It reloads when an agent changes the file
//! on disk (unless you have unsaved changes), and Markdown files get a preview side by side. Its
//! header says who last changed the cursor's line (git blame), and it can be opened at a line.
//! When a language server is installed for the file, it underlines the problems, explains what the
//! mouse rests on, and jumps to definitions (F12, Ctrl+click).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::component::input::{Editor, EditorState, InputEvent, Position, RopeExt};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::{FileContent, modified_at, read_text};
use git::blame::{self, FileBlame};
use store::ui_state::UiState;
use ui::{icons, theme};

pub enum EditorEvent {
    /// Saved, or the unsaved state changed: the tab title follows.
    DirtyChanged,
    Focused,
    /// A definition in another file: open it there (1-based line and column).
    OpenAt {
        path: PathBuf,
        line: u32,
        column: u32,
    },
}

/// The file's language server.
enum LspStatus {
    /// None for this language (or turned off).
    Off,
    Starting(&'static str),
    Ready(Arc<lsp::Document>),
    Unavailable(lsp::Unavailable),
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
    /// Where the cursor goes once the text is in (0-based line, column).
    pending_position: Option<(u32, u32)>,
    blame_on: bool,
    blame: Option<FileBlame>,
    /// HEAD and the file's time when `blame` was made: it's made again when one moves.
    blame_key: Option<(String, Option<SystemTime>)>,
    blame_running: bool,
    cursor_line: usize,
    lsp: LspStatus,
    /// The server's last diagnostics, columns in characters, in the order of the text.
    diagnostics: Vec<lsp_types::Diagnostic>,
    /// What the server says it's busy with.
    lsp_busy: Option<String>,
    _lsp_open: Task<()>,
    _lsp_listen: Task<()>,
    _lsp_sync: Task<()>,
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
const BLAME_POLL_TICKS: u32 = 5;
/// Typing pauses this long before the server gets the text.
const LSP_SYNC_DELAY: Duration = Duration::from_millis(250);

pub use ui::languages::language_for;

impl EditorView {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = language_for(&path);
        let state = cx.new(|cx| EditorState::new(window, cx).language(language).line_number(true).searchable(true));
        let subscription = cx.subscribe_in(&state, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                this.text_changed(cx);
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
        // The header follows the cursor's line.
        let cursor = cx.observe(&state, |this, state, cx| {
            let line = state.read(cx).cursor_position().line as usize;
            if line != this.cursor_line {
                this.cursor_line = line;
                if this.blame_on {
                    cx.notify();
                }
            }
        });
        let poll = cx.spawn(async move |this, cx| {
            let mut tick = 0u32;
            loop {
                cx.background_executor().timer(POLL).await;
                tick += 1;
                let Ok(path) = this.update(cx, |this, _| this.path.clone()) else { break };
                let modified = cx.background_executor().spawn(async move { modified_at(&path) }).await;
                if this.update(cx, |this, cx| this.on_disk_check(modified, cx)).is_err() {
                    break;
                }
                if this.update(cx, |this, cx| this.check_lsp(cx)).is_err() {
                    break;
                }
                // A commit or a branch switch changes the blame without touching the file.
                if tick.is_multiple_of(BLAME_POLL_TICKS) && this.update(cx, |this, cx| this.refresh_blame(cx)).is_err()
                {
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
            pending_position: None,
            blame_on: UiState::load().blame,
            blame: None,
            blame_key: None,
            blame_running: false,
            cursor_line: 0,
            lsp: LspStatus::Off,
            diagnostics: Vec::new(),
            lsp_busy: None,
            _lsp_open: Task::ready(()),
            _lsp_listen: Task::ready(()),
            _lsp_sync: Task::ready(()),
            _subscriptions: vec![subscription, cursor],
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

    /// Puts the cursor on a 1-based line (and column), now or once the file is loaded.
    pub fn go_to(&mut self, line: u32, column: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let position = (line.saturating_sub(1), column.unwrap_or(1).saturating_sub(1));
        if matches!(self.load, Load::Ready) && self.pending_text.is_none() {
            self.state.update(cx, |state, cx| {
                state.set_cursor_position(Position { line: position.0, character: position.1 }, window, cx)
            });
        } else {
            self.pending_position = Some(position);
        }
        cx.notify();
    }

    #[cfg(feature = "headless")]
    /// The cursor's 0-based line.
    pub fn cursor_line(&self, cx: &App) -> usize {
        self.state.read(cx).cursor_position().line as usize
    }

    #[cfg(feature = "headless")]
    /// What the header says about the cursor's line (who changed it, when).
    pub fn blame_label(&self) -> Option<String> {
        let commit = self.blame.as_ref()?.at(self.cursor_line)?;
        Some(commit.label(SystemTime::now()))
    }

    pub fn toggle_blame(&mut self, cx: &mut Context<Self>) {
        self.blame_on = !self.blame_on;
        let on = self.blame_on;
        UiState::update(|s| s.blame = on);
        if on {
            self.blame_key = None;
            self.refresh_blame(cx);
        }
        cx.notify();
    }

    /// Blames the file again when HEAD or the file moved since the last time.
    fn refresh_blame(&mut self, cx: &mut Context<Self>) {
        if !self.blame_on || self.blame_running || !matches!(self.load, Load::Ready) {
            return;
        }
        self.blame_running = true;
        let path = self.path.clone();
        let known = self.blame_key.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let dir = path.parent()?.to_string_lossy().into_owned();
                    let head = git::git(&dir, &["rev-parse", "HEAD"]).unwrap_or_default().trim().to_string();
                    let key = (head, modified_at(&path));
                    if known.as_ref() == Some(&key) {
                        return None;
                    }
                    Some((key, blame::blame(&path)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.blame_running = false;
                if let Some((key, blame)) = result {
                    this.blame_key = Some(key);
                    this.blame = blame;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Follows a rename made in the explorer.
    pub fn set_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.path = path;
        self.blame_key = None;
        self.refresh_blame(cx);
        // Another name may be another language, or another project.
        self.stop_lsp(cx);
        if matches!(self.load, Load::Ready) {
            let text = self.pending_text.clone().unwrap_or_else(|| self.state.read(cx).value().to_string());
            self.start_lsp(text, cx);
        }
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
                        if matches!(this.lsp, LspStatus::Off) {
                            this.start_lsp(content.clone(), cx);
                        }
                        this.saved = content.clone();
                        this.modified = modified;
                        this.pending_text = Some(content);
                        Load::Ready
                    }
                    FileContent::Binary => {
                        Load::Unavailable("Fichier binaire : il ne s’ouvre pas dans l’éditeur.".into())
                    }
                    FileContent::TooLarge(size) => {
                        Load::Unavailable(format!("Fichier trop volumineux pour l’éditeur ({} Mo).", size / 1_000_000))
                    }
                    FileContent::Missing => Load::Unavailable("Le fichier n’existe plus.".into()),
                };
                if this.dirty {
                    this.dirty = false;
                    cx.emit(EditorEvent::DirtyChanged);
                }
                this.changed_on_disk = false;
                this.refresh_blame(cx);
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
                self.refresh_blame(cx);
                if let LspStatus::Ready(document) = &self.lsp {
                    document.saved(&self.saved);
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

    /// Opens the file in its language's server, which starts if it isn't running yet.
    fn start_lsp(&mut self, text: String, cx: &mut Context<Self>) {
        // The tests and the screenshots run no language server, unless asked to.
        if cfg!(feature = "headless") && std::env::var_os("CAPITAINE_LSP").is_none() {
            return;
        }
        let language = language_for(&self.path);
        let Some(spec) = lsp::server_for(language) else { return };
        self.lsp = LspStatus::Starting(spec.name);
        let open = lsp::open(self.path.clone(), language, text, UiState::load().lsp_auto_install);
        self._lsp_open = cx.spawn(async move |this, cx| {
            let result = open.await;
            let _ = this.update(cx, |this, cx| this.lsp_opened(result, cx));
        });
        cx.notify();
    }

    fn lsp_opened(&mut self, result: Result<lsp::Document, lsp::Unavailable>, cx: &mut Context<Self>) {
        let document = match result {
            Ok(document) => Arc::new(document),
            Err(lsp::Unavailable::NoServer) => {
                self.lsp = LspStatus::Off;
                cx.notify();
                return;
            }
            Err(unavailable) => {
                self.lsp = LspStatus::Unavailable(unavailable);
                cx.notify();
                return;
            }
        };
        // Edits made while the server started (a text not yet in the editor isn't one).
        if self.pending_text.is_none() {
            document.sync(&self.state.read(cx).value());
        }
        let providers = Rc::new(crate::lsp::Providers(document.clone()));
        let view = cx.entity().downgrade();
        let (hover, definition) = (document.has_hover(), document.has_definition());
        self.state.update(cx, |state, cx| {
            let lsp = state.lsp_mut();
            if hover {
                lsp.hover_provider = Some(providers.clone());
            }
            if definition {
                lsp.definition_provider = Some(providers);
                // A definition in this file moves the cursor; in another one, opens it.
                lsp.show_document = Some(Rc::new(move |params, _, cx| {
                    let Some((path, line, column)) = crate::lsp::elsewhere(params) else { return false };
                    view.update(cx, |this, cx| {
                        if this.path == path {
                            return false;
                        }
                        cx.emit(EditorEvent::OpenAt { path, line, column });
                        true
                    })
                    .unwrap_or(false)
                }));
            }
            state.refresh(cx);
        });
        let diagnostics = document.diagnostics();
        self._lsp_listen = cx.spawn(async move |this, cx| {
            while let Ok(list) = diagnostics.recv().await {
                let applied = this.update(cx, |this, cx| {
                    this.diagnostics = list;
                    this.apply_diagnostics(cx);
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        });
        self.lsp_busy = document.busy();
        self.lsp = LspStatus::Ready(document);
        cx.notify();
    }

    /// Closes the file in its server and forgets what it said.
    fn stop_lsp(&mut self, cx: &mut Context<Self>) {
        self.lsp = LspStatus::Off;
        self.lsp_busy = None;
        self.diagnostics.clear();
        self._lsp_open = Task::ready(());
        self._lsp_listen = Task::ready(());
        self._lsp_sync = Task::ready(());
        self.state.update(cx, |state, cx| {
            let lsp = state.lsp_mut();
            lsp.hover_provider = None;
            lsp.definition_provider = None;
            lsp.show_document = None;
            state.refresh(cx);
        });
        self.apply_diagnostics(cx);
        cx.notify();
    }

    /// The editor drops its diagnostics at each edit: they stay until the server sends new ones,
    /// which it does once it has the text.
    fn text_changed(&mut self, cx: &mut Context<Self>) {
        let LspStatus::Ready(document) = &self.lsp else { return };
        let document = document.clone();
        if !self.diagnostics.is_empty() {
            self.apply_diagnostics(cx);
        }
        self._lsp_sync = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LSP_SYNC_DELAY).await;
            let Ok(text) = this.update(cx, |this, cx| this.state.read(cx).value()) else { return };
            cx.background_executor().spawn(async move { document.sync(&text) }).await;
        });
    }

    /// Underlines the server's diagnostics in the editor's text.
    fn apply_diagnostics(&mut self, cx: &mut Context<Self>) {
        let list = &self.diagnostics;
        self.state.update(cx, |state, cx| {
            let text = state.text().clone();
            let last = text.lines_len().saturating_sub(1) as u32;
            let Some(set) = state.diagnostics_mut() else { return };
            set.reset(&text);
            // Written for a text that may have lost lines since.
            for diagnostic in list.iter().filter(|d| d.range.start.line <= last) {
                let mut diagnostic = diagnostic.clone();
                if diagnostic.range.end.line > last {
                    diagnostic.range.end = Position::new(last, u32::MAX);
                }
                set.push(diagnostic);
            }
            cx.notify();
        });
    }

    /// Follows the server's state: busy (indexing…), or stopped.
    fn check_lsp(&mut self, cx: &mut Context<Self>) {
        // The installation was just turned on in the settings: this file gets its server now.
        if matches!(self.lsp, LspStatus::Unavailable(lsp::Unavailable::Missing { .. }))
            && self.pending_text.is_none()
            && lsp::server_for(language_for(&self.path)).is_some_and(|s| s.managed.is_some())
            && UiState::load().lsp_auto_install
        {
            let text = self.state.read(cx).value().to_string();
            self.start_lsp(text, cx);
            return;
        }
        if let LspStatus::Starting(server) = &self.lsp {
            // Starting turns into installing when the machine has no server.
            if lsp::installing(server) {
                cx.notify();
            }
            return;
        }
        let LspStatus::Ready(document) = &self.lsp else { return };
        if !document.alive() {
            let server = document.server();
            self.stop_lsp(cx);
            self.lsp = LspStatus::Unavailable(lsp::Unavailable::Failed {
                server,
                message: format!("{server} s’est arrêté. Rouvre le fichier pour le relancer."),
            });
            cx.notify();
            return;
        }
        let busy = document.busy();
        if busy != self.lsp_busy {
            self.lsp_busy = busy;
            cx.notify();
        }
    }

    /// Errors, then warnings, in the server's last diagnostics.
    fn problem_counts(&self) -> (usize, usize) {
        use lsp_types::DiagnosticSeverity as S;
        let count = |severity| self.diagnostics.iter().filter(|d| d.severity.unwrap_or(S::ERROR) == severity).count();
        (count(S::ERROR), count(S::WARNING))
    }

    /// Puts the cursor on the next error or warning after it, back to the first after the last.
    pub fn next_problem(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use lsp_types::DiagnosticSeverity as S;
        let problems: Vec<Position> = self
            .diagnostics
            .iter()
            .filter(|d| matches!(d.severity, None | Some(S::ERROR) | Some(S::WARNING)))
            .map(|d| d.range.start)
            .collect();
        let cursor = self.state.read(cx).cursor_position();
        let after = |p: &&Position| (p.line, p.character) > (cursor.line, cursor.character);
        let Some(next) = problems.iter().find(after).or(problems.first()).copied() else { return };
        self.go_to(next.line + 1, Some(next.character + 1), window, cx);
        self.focus(window, cx);
    }

    #[cfg(feature = "headless")]
    /// The language server's diagnostics, as the header counts them: errors, warnings.
    pub fn problems(&self) -> (usize, usize) {
        self.problem_counts()
    }

    /// The language server's corner of the header: its problems, or why there's none.
    fn lsp_badge(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tooltip = |text: String| {
            move |window: &mut Window, cx: &mut App| {
                gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
            }
        };
        let spec = lsp::server_for(language_for(&self.path));
        let install = spec.map(|s| s.install).unwrap_or_default();
        let installable = spec.is_some_and(|s| s.managed.is_some());
        let base = || div().id("lsp").flex().flex_shrink_0().items_center().gap_1().px_2().py(px(2.)).rounded_md();
        let badge = match &self.lsp {
            LspStatus::Off => return None,
            LspStatus::Starting(server) if lsp::installing(server) => base()
                .text_color(theme::faint())
                .tooltip(tooltip(format!(
                    "Ta machine n’a pas {server} : Capitaine l’installe dans son dossier, une fois pour tous tes projets.\n(Paramètres → Éditeur pour ne plus le faire.)"
                )))
                .child(icons::icon("loader-circle").size(px(12.)).text_color(theme::faint()))
                .child(format!("installation de {server}…")),
            LspStatus::Starting(server) => base()
                .text_color(theme::faint())
                .tooltip(tooltip(format!("Démarrage de {server}…")))
                .child(icons::icon("loader-circle").size(px(12.)).text_color(theme::faint()))
                .child(*server),
            LspStatus::Unavailable(lsp::Unavailable::Missing { server }) => base()
                .text_color(theme::faint())
                .tooltip(tooltip(format!(
                    "{server} n’est pas installé : sans lui, pas d’erreurs, de survol ni de définition dans ce fichier.\nPour l’installer : {install}{}",
                    if installable { "\nOu laisse Capitaine l’installer : Paramètres → Éditeur." } else { "" }
                )))
                .child(format!("{server} absent")),
            LspStatus::Unavailable(lsp::Unavailable::Failed { server, message }) => base()
                .text_color(theme::danger_text())
                .tooltip(tooltip(format!("{message}\nPour l’installer : {install}")))
                .child(icons::icon("circle-alert").size(px(12.)).text_color(theme::danger_text()))
                .child(*server),
            LspStatus::Unavailable(lsp::Unavailable::NoServer) => return None,
            LspStatus::Ready(document) => {
                let (errors, warnings) = self.problem_counts();
                let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n > 1 { many } else { one });
                let mut tip = format!(
                    "{}\n{}, {}",
                    document.server(),
                    plural(errors, "erreur", "erreurs"),
                    plural(warnings, "avertissement", "avertissements")
                );
                if let Some(busy) = &self.lsp_busy {
                    tip.push_str(&format!("\nEn cours : {busy}"));
                }
                tip.push_str(
                    "\n\nSouris sur un symbole : sa description\nF12 ou Ctrl+clic : sa définition\nF8 ou clic ici : problème suivant",
                );
                base()
                    .cursor_pointer()
                    .text_color(theme::muted())
                    .hover(|d| d.bg(theme::panel_2()))
                    .tooltip(tooltip(tip))
                    .when(self.lsp_busy.is_some(), |d| {
                        d.child(icons::icon("loader-circle").size(px(12.)).text_color(theme::faint()))
                    })
                    .when(errors > 0, |d| {
                        d.child(icons::icon("circle-x").size(px(12.)).text_color(theme::danger_text()))
                            .child(div().text_color(theme::danger_text()).child(errors.to_string()))
                    })
                    .when(warnings > 0, |d| {
                        d.child(icons::icon("triangle-alert").size(px(12.)).text_color(theme::waiting()))
                            .child(div().text_color(theme::waiting()).child(warnings.to_string()))
                    })
                    .when(errors == 0 && warnings == 0 && self.lsp_busy.is_none(), |d| {
                        d.child(icons::icon("circle-check").size(px(12.)).text_color(theme::faint()))
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.next_problem(window, cx)))
            }
        };
        Some(badge.into_any_element())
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
        if matches!(self.load, Load::Ready)
            && let Some((line, character)) = self.pending_position.take()
        {
            self.state.update(cx, |state, cx| state.set_cursor_position(Position { line, character }, window, cx));
        }
        // Unsaved lines no longer match the saved file's: no blame then.
        let blamed = (self.blame_on && !self.dirty)
            .then(|| self.blame.as_ref().and_then(|b| b.at(self.cursor_line)).cloned())
            .flatten();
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
                let editor =
                    div().flex_1().min_w_0().h_full().child(Editor::new(&self.state).appearance(false).h_full());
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
                                .child(
                                    TextView::markdown(
                                        SharedString::from(format!("preview-{}", self.path.display())),
                                        text,
                                    )
                                    .selectable(true),
                                ),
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
                    .child(ui::file_icons::file_icon(&self.name(), false, false).size(px(14.)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::mono_family())
                            .text_color(theme::muted())
                            .child(store::paths::tildify(&self.path.to_string_lossy())),
                    )
                    .when(self.dirty, |d| d.child(div().text_color(theme::accent()).child("● non enregistré")))
                    .child(div().flex_1())
                    .children(self.lsp_badge(cx))
                    .when_some(blamed, |d, commit| {
                        let tip = if commit.uncommitted() {
                            "Modification pas encore commitée".to_string()
                        } else {
                            format!(
                                "{}\n{}\n{}",
                                commit.author,
                                commit.summary,
                                &commit.hash[..8.min(commit.hash.len())]
                            )
                        };
                        d.child(
                            div()
                                .id("blame")
                                .min_w_0()
                                .max_w(px(420.))
                                .truncate()
                                .text_color(theme::faint())
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                                })
                                .child(commit.label(SystemTime::now())),
                        )
                    })
                    .child(
                        div()
                            .id("toggle-blame")
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py(px(2.))
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(if self.blame_on { theme::accent() } else { theme::muted() })
                            .hover(|d| d.bg(theme::panel_2()))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "Qui a modifié la ligne du curseur, et quand",
                                )
                                .build(window, cx)
                            })
                            .child(icons::icon("git-branch").size(px(12.)))
                            .child("Blame")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_blame(cx))),
                    )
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
                        .child(
                            div()
                                .id("take-disk")
                                .cursor_pointer()
                                .text_color(theme::accent())
                                .child("Prendre la version du disque")
                                .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                        )
                        .child(
                            div()
                                .id("keep-mine")
                                .cursor_pointer()
                                .text_color(theme::muted())
                                .child("Garder mes changements")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.changed_on_disk = false;
                                    this.modified = modified_at(&this.path);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    div()
                        .px_3()
                        .py_1()
                        .bg(theme::danger().opacity(0.08))
                        .text_size(px(12.))
                        .text_color(theme::danger_text())
                        .child(error),
                )
            })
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
