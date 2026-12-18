//! An editor tab: one file, highlighted with Tree-sitter. It reloads when an agent changes the file
//! on disk (unless you have unsaved changes), and Markdown files get a preview side by side. Its
//! header says who last changed the cursor's line (git blame), and it can be opened at a line.
//! When a language server is installed for the file, it underlines the problems, explains what the
//! mouse rests on, and jumps to definitions (F12, Ctrl+click). Images and PDF are shown instead of
//! their bytes, a CSV file as a table, an SVG drawing beside its text (see [`crate::preview`]).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::component::input::{Editor, EditorState, InputEvent, Position, RopeExt};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{Sizable, Size as ComponentSize};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::preview::{self, CsvTable, ImageView, Kind, OnZoom, PdfEvent, PdfPages, Zoom, ZoomView};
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
    /// The text is in the editor.
    Ready,
    /// An image, shown instead of the editor.
    Image(ImageView),
    /// The pages of a PDF, shown instead of the editor.
    Pdf(PdfPages),
    /// Can't be shown here (binary, too large, gone).
    Unavailable(String),
}

pub struct EditorView {
    pub path: PathBuf,
    /// What it is besides text, if anything (an image, a PDF, a CSV file, an SVG drawing).
    kind: Option<Kind>,
    state: Entity<EditorState>,
    load: Load,
    /// The text as last read or saved, to tell unsaved changes.
    saved: String,
    pub dirty: bool,
    modified: Option<SystemTime>,
    /// The file changed on disk while you had unsaved changes.
    changed_on_disk: bool,
    /// The preview is shown: beside the text (Markdown, SVG), or in its place (CSV).
    preview: bool,
    /// An SVG's last good drawing, and its own size.
    svg: Option<(Arc<RenderImage>, gpui_kit::Size<f32>)>,
    /// Why the text, as it is now, draws nothing.
    svg_error: Option<String>,
    /// The text changed since the preview was made.
    preview_stale: bool,
    table: Option<Entity<TableState<CsvTable>>>,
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
    _svg_draw: Task<()>,
    /// Reads an image or a PDF, and hears the PDF's pages as they're drawn.
    _preview_load: Task<()>,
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
/// Typing pauses this long before an SVG is drawn again.
const SVG_DRAW_DELAY: Duration = Duration::from_millis(300);

pub use ui::languages::language_for;

impl EditorView {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = language_for(&path);
        let state = cx.new(|cx| EditorState::new(window, cx).language(language).line_number(true).searchable(true));
        let subscription = cx.subscribe_in(&state, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                this.text_changed(cx);
                this.preview_stale = true;
                this.refresh_svg(cx);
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
        // The GPU forgets the images the tab drew when it closes.
        let release = cx.on_release(|this: &mut Self, cx| this.release_images(cx));
        let kind = preview::kind_of(&path);
        let mut this = Self {
            path,
            kind,
            state,
            load: Load::Loading,
            saved: String::new(),
            dirty: false,
            modified: None,
            changed_on_disk: false,
            preview: matches!(kind, Some(Kind::Svg | Kind::Table)),
            svg: None,
            svg_error: None,
            preview_stale: true,
            table: None,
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
            _svg_draw: Task::ready(()),
            _preview_load: Task::ready(()),
            _subscriptions: vec![subscription, cursor, release],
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

    /// Whether the text has a preview to show (Markdown, CSV, SVG).
    pub fn has_preview(&self) -> bool {
        self.is_markdown() || self.kind.is_some_and(Kind::is_text)
    }

    #[cfg(feature = "headless")]
    /// What the tab shows: `texte`, `aperçu`, `image 2×1`, `pdf 1 page(s), 1 dessinée(s)`,
    /// `tableau 3×2`, `svg 24×24`, or why it shows nothing.
    pub fn shown(&self, cx: &App) -> String {
        match &self.load {
            Load::Loading => "chargement".into(),
            Load::Unavailable(reason) => reason.clone(),
            Load::Image(v) => format!("image {}×{}", v.picture.width, v.picture.height),
            Load::Pdf(p) => format!("pdf {} page(s), {} dessinée(s)", p.page_count(), p.drawn()),
            Load::Ready if !self.preview => "texte".into(),
            Load::Ready => match self.kind {
                Some(Kind::Table) => match &self.table {
                    Some(table) => {
                        let (columns, rows) = table.read(cx).delegate().size();
                        format!("tableau {columns}×{rows}")
                    }
                    None => "tableau".into(),
                },
                Some(Kind::Svg) => match (&self.svg, &self.svg_error) {
                    (_, Some(error)) => error.clone(),
                    (Some((_, size)), None) => format!("svg {}×{}", size.width, size.height),
                    (None, None) => "svg".into(),
                },
                _ => "aperçu".into(),
            },
        }
    }

    /// The text: in the editor, or about to go in.
    fn current_text(&self, cx: &App) -> String {
        self.pending_text.clone().unwrap_or_else(|| self.state.read(cx).value().to_string())
    }

    /// Takes what the tab drew out of the GPU's memory.
    fn release_images(&mut self, cx: &mut App) {
        match &mut self.load {
            Load::Image(view) => cx.drop_image(view.picture.image.clone(), None),
            Load::Pdf(pages) => pages.release(cx),
            _ => {}
        }
        if let Some((image, _)) = self.svg.take() {
            cx.drop_image(image, None);
        }
    }

    /// Shows something else, and forgets the images of what was shown.
    fn set_load(&mut self, load: Load, cx: &mut App) {
        match &mut self.load {
            Load::Image(view) => cx.drop_image(view.picture.image.clone(), None),
            Load::Pdf(pages) => pages.release(cx),
            _ => {}
        }
        self.load = load;
    }

    /// Reads and decodes an image file; the one shown stays until the new one is ready.
    fn load_image(&mut self, format: ImageFormat, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let svg = cx.svg_renderer();
        self._preview_load = cx.spawn(async move |this, cx| {
            let (modified, picture) = cx
                .background_executor()
                .spawn(async move {
                    let modified = modified_at(&path);
                    (modified, preview::read_bytes(&path).and_then(|bytes| preview::decode_image(bytes, format, svg)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.modified = modified;
                let load = match picture {
                    Ok(picture) => {
                        let mut view = ImageView::new(picture);
                        if let Load::Image(previous) = &this.load {
                            view.keep_place(previous);
                        }
                        Load::Image(view)
                    }
                    Err(reason) => Load::Unavailable(reason),
                };
                this.set_load(load, cx);
                cx.notify();
            });
        });
    }

    /// Opens a PDF, and hears its pages as they're drawn. Reopened (the file changed), it stays
    /// where you were in it.
    fn load_pdf(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        self._preview_load = cx.spawn(async move |this, cx| {
            let (modified, bytes) =
                cx.background_executor().spawn(async move { (modified_at(&path), preview::read_bytes(&path)) }).await;
            let bytes = match bytes {
                Ok(bytes) => bytes,
                Err(reason) => {
                    let _ = this.update(cx, |this, cx| {
                        this.modified = modified;
                        this.set_load(Load::Unavailable(reason), cx);
                        cx.notify();
                    });
                    return;
                }
            };
            let (renderer, events) = preview::open_pdf(bytes);
            let mut renderer = Some(renderer);
            if this.update(cx, |this, _| this.modified = modified).is_err() {
                return;
            }
            while let Ok(event) = events.recv().await {
                let heard = this.update(cx, |this, cx| {
                    match event {
                        PdfEvent::Opened(sizes) => {
                            if let Some(renderer) = renderer.take() {
                                let mut pages = PdfPages::new(renderer, sizes);
                                if let Load::Pdf(previous) = &this.load {
                                    pages.keep_place(previous);
                                }
                                this.set_load(Load::Pdf(pages), cx);
                            }
                        }
                        PdfEvent::Failed(reason) => this.set_load(Load::Unavailable(reason), cx),
                        PdfEvent::Page { index, width, image } => match &mut this.load {
                            Load::Pdf(pages) => pages.received(index, width, image, cx),
                            _ => {
                                if let Some(image) = image {
                                    cx.drop_image(image, None);
                                }
                            }
                        },
                    }
                    cx.notify();
                });
                if heard.is_err() {
                    break;
                }
            }
        });
    }

    /// Draws the SVG again from its text, once typing pauses.
    fn refresh_svg(&mut self, cx: &mut Context<Self>) {
        if self.kind != Some(Kind::Svg) || !self.preview || !self.preview_stale || !matches!(self.load, Load::Ready) {
            return;
        }
        self.preview_stale = false;
        let text = self.current_text(cx);
        let svg = cx.svg_renderer();
        let first = self.svg.is_none() && self.svg_error.is_none();
        self._svg_draw = cx.spawn(async move |this, cx| {
            if !first {
                cx.background_executor().timer(SVG_DRAW_DELAY).await;
            }
            let drawn = cx.background_executor().spawn(async move { preview::draw_svg(&text, &svg) }).await;
            let _ = this.update(cx, |this, cx| {
                match drawn {
                    Ok(drawing) => {
                        if let Some((old, _)) = this.svg.replace(drawing) {
                            cx.drop_image(old, None);
                        }
                        this.svg_error = None;
                    }
                    // While you type, the last good drawing stays.
                    Err(error) => this.svg_error = Some(error),
                }
                cx.notify();
            });
        });
    }

    /// The CSV file as a table, read again if the text changed.
    fn table_element(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.preview_stale || self.table.is_none() {
            self.preview_stale = false;
            let text = self.current_text(cx);
            let delegate = CsvTable::new(preview::parse_csv(&text, preview::delimiter(&self.path, &text)));
            match &self.table {
                Some(table) => table.update(cx, |table, cx| {
                    *table.delegate_mut() = delegate;
                    table.refresh(cx);
                }),
                None => {
                    self.table = Some(cx.new(|cx| TableState::new(delegate, window, cx).col_movable(false)));
                }
            }
        }
        let Some(table) = &self.table else { return div().into_any_element() };
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .text_size(px(12.5))
            .child(DataTable::new(table).stripe(true).bordered(false).with_size(ComponentSize::Small))
            .into_any_element()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        // An image or a PDF: the tab itself, for its zoom keys.
        if matches!(self.load, Load::Image(_) | Load::Pdf(_)) {
            window.focus(&self.focus, cx);
            return;
        }
        let handle = self.state.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Puts the cursor on a 1-based line (and column), now or once the file is loaded.
    pub fn go_to(&mut self, line: u32, column: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        // A line is in the text, not in the table.
        if self.kind == Some(Kind::Table) {
            self.preview = false;
        }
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
        let kind = preview::kind_of(&path);
        self.path = path;
        if kind != self.kind {
            let was_text = self.kind.is_none_or(Kind::is_text);
            self.kind = kind;
            self.preview = matches!(kind, Some(Kind::Svg | Kind::Table));
            self.preview_stale = true;
            self.table = None;
            // Another extension may be another way to show it: read it again.
            if was_text != kind.is_none_or(Kind::is_text) {
                self.reload(cx);
            }
        }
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
        match self.kind {
            Some(Kind::Image(format)) => return self.load_image(format, cx),
            Some(Kind::Pdf) => return self.load_pdf(cx),
            _ => {}
        }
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
                        this.preview_stale = true;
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
                this.refresh_svg(cx);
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
        let watched = match self.load {
            Load::Ready | Load::Image(_) | Load::Pdf(_) => true,
            // An image caught half written reads again once it's whole.
            Load::Unavailable(_) => self.kind.is_some_and(|k| !k.is_text()) && self.modified.is_some(),
            Load::Loading => false,
        };
        if modified.is_none() || modified == self.modified || !watched {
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
        // An image, a PDF, a binary file: the editor holds none of it, and would write it empty.
        if !matches!(self.load, Load::Ready) {
            return;
        }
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
        if self.has_preview() {
            self.preview = !self.preview;
            self.refresh_svg(cx);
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

impl EditorView {
    /// The zoom of an image or of a PDF.
    fn zoom_view(&mut self) -> Option<&mut ZoomView> {
        match &mut self.load {
            Load::Image(view) => Some(&mut view.view),
            Load::Pdf(pages) => Some(&mut pages.view),
            _ => None,
        }
    }

    /// Zooms in or out a step (the + and − buttons, Ctrl+= and Ctrl+-).
    pub fn zoom_step(&mut self, larger: bool, cx: &mut Context<Self>) {
        if let Some(view) = self.zoom_view() {
            view.step(larger, None);
            cx.notify();
        }
    }

    /// Fitted to the tab (`None`, Ctrl+0), or this scale (1: real size).
    pub fn set_zoom(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        if let Some(view) = self.zoom_view() {
            view.set(zoom, None);
            cx.notify();
        }
    }

    #[cfg(feature = "headless")]
    /// The zoom shown, in percent, and whether it fits the tab.
    pub fn zoom(&mut self) -> Option<(u32, bool)> {
        self.zoom_view().map(|v| (v.percent(), v.fits()))
    }

    /// What Ctrl + the wheel and a pinch call: zooms by a factor, around a point of the window.
    fn on_zoom(&self, cx: &mut Context<Self>) -> OnZoom {
        let this = cx.entity().downgrade();
        Rc::new(move |factor, around, _, cx| {
            let _ = this.update(cx, |this, cx| {
                if let Some(view) = this.zoom_view() {
                    view.scale_by(factor, Some(around));
                    cx.notify();
                }
            });
        })
    }

    /// The header's − 87 % + Ajuster.
    fn zoom_controls(&self, view: &ZoomView, cx: &mut Context<Self>) -> AnyElement {
        let tooltip = |text: &'static str| {
            move |window: &mut Window, cx: &mut App| gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
        };
        let small_button = |id: &'static str, icon: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .p(px(3.))
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(theme::panel_2()))
                .child(icons::icon(icon).size(px(12.)))
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.))
            .child(
                small_button("zoom-out", "minus")
                    .tooltip(tooltip("Dézoomer (Ctrl −, Ctrl + molette)"))
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_step(false, cx))),
            )
            .child(
                div()
                    .id("zoom-percent")
                    .min_w(px(44.))
                    .flex()
                    .justify_center()
                    .px_1()
                    .py(px(2.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(theme::muted())
                    .hover(|d| d.bg(theme::panel_2()))
                    .tooltip(tooltip("Taille réelle (100 %)"))
                    .child(format!("{} %", view.percent()))
                    .on_click(cx.listener(|this, _, _, cx| this.set_zoom(Zoom::Scale(1.), cx))),
            )
            .child(
                small_button("zoom-in", "plus")
                    .tooltip(tooltip("Zoomer (Ctrl =, Ctrl + molette)"))
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_step(true, cx))),
            )
            .child(
                header_button("zoom-fit", "shrink", "Ajuster", view.fits())
                    .tooltip(tooltip("Faire tenir dans l’onglet (Ctrl 0)"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_zoom(Zoom::Fit, cx))),
            )
            .into_any_element()
    }

    /// The header's word on an image (its size), a PDF (the page on screen) or a table.
    fn preview_info(&self) -> Option<AnyElement> {
        let info = match &self.load {
            Load::Image(v) => {
                let p = &v.picture;
                format!("{} × {} px · {}", p.width, p.height, preview::human_size(p.bytes))
            }
            Load::Pdf(p) => format!("Page {} / {}", p.current_page(), p.page_count()),
            _ => return None,
        };
        Some(div().flex_shrink_0().text_color(theme::faint()).child(info).into_any_element())
    }
}

/// A button of the tab's header: an icon and a word, in the accent color while it's on.
fn header_button(id: &'static str, icon: &str, label: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(2.))
        .rounded_md()
        .cursor_pointer()
        .text_color(if on { theme::accent() } else { theme::muted() })
        .hover(|d| d.bg(theme::panel_2()))
        .child(icons::icon(icon).size(px(12.)))
        .child(label)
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
        let text = matches!(self.load, Load::Ready);
        // The table has no cursor line to blame.
        let table_shown = self.preview && self.kind == Some(Kind::Table);
        let blamed = (text && !table_shown && self.blame_on && !self.dirty)
            .then(|| self.blame.as_ref().and_then(|b| b.at(self.cursor_line)).cloned())
            .flatten();
        let save_key = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
        // What needs the tab itself to draw: the PDF's pages, the table.
        let on_zoom = self.on_zoom(cx);
        let drawn = match &mut self.load {
            Load::Pdf(pages) => Some(pages.element(on_zoom, window, cx)),
            Load::Image(view) => Some(view.element(on_zoom)),
            Load::Ready if self.preview && self.kind == Some(Kind::Table) => Some(self.table_element(window, cx)),
            _ => None,
        };
        let body = match &self.load {
            _ if drawn.is_some() => div().flex().flex_1().min_h_0().children(drawn).into_any_element(),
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
            // Drawn above.
            Load::Pdf(_) | Load::Image(_) => div().flex_1().into_any_element(),
            Load::Ready => {
                let editor =
                    div().flex_1().min_w_0().h_full().child(Editor::new(&self.state).appearance(false).h_full());
                if self.preview && self.kind == Some(Kind::Svg) {
                    let drawing = match &self.svg {
                        // The drawing as large as it is, larger when it's small: it's a vector.
                        Some((image, size)) => {
                            let zoom = (480. / size.width.max(size.height)).max(1.);
                            preview::fitted(image.clone(), size.width * zoom, size.height * zoom).into_any_element()
                        }
                        None if self.svg_error.is_some() => div().into_any_element(),
                        None => preview::drawing().into_any_element(),
                    };
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(editor)
                        .child(div().w(px(1.)).h_full().bg(theme::line()))
                        .child(
                            div()
                                .id("svg-preview")
                                .relative()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .items_center()
                                .justify_center()
                                .p_6()
                                .bg(theme::panel())
                                .child(drawing)
                                .when_some(self.svg_error.clone(), |d, error| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .bottom_0()
                                            .left_0()
                                            .right_0()
                                            .px_3()
                                            .py_1()
                                            .bg(theme::danger().opacity(0.08))
                                            .text_size(px(12.))
                                            .text_color(theme::danger_text())
                                            .child(error),
                                    )
                                }),
                        )
                        .into_any_element()
                } else if self.preview {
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
                // The zoom of an image or a PDF: Ctrl + = (or +), Ctrl + −, Ctrl + 0.
                if primary && !k.modifiers.alt && this.zoom_view().is_some() {
                    match k.key.as_str() {
                        "=" | "+" => this.zoom_step(true, cx),
                        "-" => this.zoom_step(false, cx),
                        "0" => this.set_zoom(Zoom::Fit, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }
            }))
            // A click in an image or a PDF gives it the keyboard (its zoom keys).
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if matches!(this.load, Load::Image(_) | Load::Pdf(_)) {
                        window.focus(&this.focus, cx);
                    }
                }),
            )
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
                    .children(self.preview_info())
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
                    .when(text && !table_shown, |d| {
                        d.child(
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
                    })
                    .children(match &self.load {
                        Load::Image(view) => Some(self.zoom_controls(&view.view, cx)),
                        Load::Pdf(pages) => Some(self.zoom_controls(&pages.view, cx)),
                        _ => None,
                    })
                    .when(matches!(self.load, Load::Image(_) | Load::Pdf(_)), |d| {
                        let path = self.path.clone();
                        d.child(
                            header_button("open-external-header", "external-link", "Ouvrir", false)
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new("Ouvrir avec l’application par défaut")
                                        .build(window, cx)
                                })
                                .on_click(move |_, _, cx| cx.open_url(&format!("file://{}", path.display()))),
                        )
                    })
                    .when(text && self.has_preview(), |d| {
                        let (icon, label) =
                            if self.kind == Some(Kind::Table) { ("table", "Tableau") } else { ("eye", "Aperçu") };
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
                                .child(icons::icon(icon).size(px(12.)))
                                .child(label)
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
