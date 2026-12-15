//! A terminal on screen: paints the alacritty grid with GPUI, turns keys into bytes for the shell.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point as AlacPoint};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, Rgb};
use gpui_kit::*;

use super::links::{self, Link};
use super::{GridSize, StartOptions, TerminalEvent, TerminalSession, keys};
use agents::status::AgentMessage;
use ui::theme;

pub enum TerminalViewEvent {
    TitleChanged(Option<String>),
    Agent(AgentMessage),
    /// New output arrived (for the unread dot).
    Output,
    /// The foreground process changed (back at the shell: the agent is gone).
    ProcessChanged {
        name: String,
        is_shell: bool,
    },
    Exited(i32),
    Focused,
}

pub struct TerminalView {
    session: Option<Arc<TerminalSession>>,
    focus: FocusHandle,
    exit_code: Option<i32>,
    start_error: Option<String>,
    selecting: bool,
    font: Font,
    font_size: Pixels,
    /// Last screen saved while no full-screen program was running.
    snapshot: Option<String>,
    foreground: Option<String>,
    /// Where the grid was last painted, to map mouse positions to cells.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The link under the mouse, underlined; a click opens it.
    hovered_link: Option<Link>,
    _tasks: Vec<Task<()>>,
}

const FONT_SIZE: f32 = 13.0;
const LINE_HEIGHT: f32 = 1.2;
const PADDING_X: f32 = 12.0;
const PADDING_Y: f32 = 6.0;
const SAVED_SCROLLBACK_LINES: usize = 2000;
const PROCESS_POLL: Duration = Duration::from_millis(1500);

impl EventEmitter<TerminalViewEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalView {
    pub fn new(options: StartOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let font = theme::mono_font(window);
        let mut view = Self {
            session: None,
            focus: focus.clone(),
            exit_code: None,
            start_error: None,
            selecting: false,
            font,
            font_size: px(FONT_SIZE),
            snapshot: options.restored_screen.clone(),
            foreground: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
            hovered_link: None,
            _tasks: Vec::new(),
        };
        cx.on_focus(&focus, window, |_, _, cx| cx.emit(TerminalViewEvent::Focused)).detach();
        match TerminalSession::start(options) {
            Ok(session) => view.attach(session, cx),
            Err(error) => view.start_error = Some(format!("Impossible de lancer le shell : {error:#}")),
        }
        view
    }

    fn attach(&mut self, session: Arc<TerminalSession>, cx: &mut Context<Self>) {
        let events = session.events.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let alive = this.update(cx, |this, cx| this.handle_event(event, cx)).is_ok();
                if !alive {
                    break;
                }
            }
        }));
        let weak_session = Arc::downgrade(&session);
        self._tasks.push(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROCESS_POLL).await;
                let Some(session) = weak_session.upgrade() else { break };
                let name = cx.background_executor().spawn(async move { session.foreground_process() }).await;
                let Some(name) = name else { continue };
                if this.update(cx, |this, cx| this.process_changed(name, cx)).is_err() {
                    break;
                }
            }
        }));
        self.session = Some(session);
    }

    fn handle_event(&mut self, event: TerminalEvent, cx: &mut Context<Self>) {
        match event {
            TerminalEvent::Wakeup => {
                if let Some(session) = &self.session {
                    session.take_wakeup();
                }
                cx.emit(TerminalViewEvent::Output);
                cx.notify();
            }
            TerminalEvent::Title(title) => cx.emit(TerminalViewEvent::TitleChanged(Some(title))),
            TerminalEvent::ResetTitle => cx.emit(TerminalViewEvent::TitleChanged(None)),
            TerminalEvent::Clipboard(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            TerminalEvent::Agent(message) => cx.emit(TerminalViewEvent::Agent(message)),
            TerminalEvent::Bell => {}
            TerminalEvent::Exit(code) => {
                self.exit_code = Some(code);
                cx.emit(TerminalViewEvent::Exited(code));
                cx.notify();
            }
        }
    }

    fn process_changed(&mut self, name: String, cx: &mut Context<Self>) {
        if self.foreground.as_deref() == Some(name.as_str()) {
            return;
        }
        self.foreground = Some(name.clone());
        let is_shell = self.session.as_ref().is_some_and(|s| s.shell_name == name);
        cx.emit(TerminalViewEvent::ProcessChanged { name, is_shell });
    }

    pub fn session(&self) -> Option<&Arc<TerminalSession>> {
        self.session.as_ref().filter(|_| self.exit_code.is_none())
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    /// The screen and scrollback to save, as escape sequences.
    pub fn snapshot(&mut self) -> String {
        if let Some(session) = &self.session
            && let Some(text) = super::serialize::serialize(&*session.term.lock(), SAVED_SCROLLBACK_LINES)
        {
            self.snapshot = Some(text);
        }
        self.snapshot.clone().unwrap_or_default()
    }

    /// Its last `max_lines` lines as plain text (an `@terminal` mention in a chat).
    pub fn text(&self, max_lines: usize) -> Option<String> {
        let session = self.session.as_ref()?;
        Some(super::serialize::plain_text(&*session.term.lock(), max_lines))
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// Text for the shell, as if typed (bracketed when the program asked for it).
    pub fn paste(&mut self, text: &str) {
        let Some(session) = self.session() else { return };
        let bracketed = session.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if bracketed {
            let clean = text.replace('\x1b', "");
            session.write(format!("\x1b[200~{clean}\x1b[201~").as_bytes());
        } else {
            session.write(text.as_bytes());
        }
        self.scroll_to_bottom();
    }

    fn write(&mut self, bytes: &[u8]) {
        if let Some(session) = self.session() {
            session.write(bytes);
        }
        self.scroll_to_bottom();
    }

    fn scroll_to_bottom(&self) {
        if let Some(session) = &self.session {
            let mut term = session.term.lock();
            if term.grid().display_offset() != 0 {
                term.scroll_display(Scroll::Bottom);
            }
            term.selection = None;
        }
    }

    fn cell_size(&self, window: &mut Window) -> Size<Pixels> {
        let run = TextRun {
            len: 1,
            font: self.font.clone(),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line("M".into(), self.font_size, &[run], None);
        let width = if shaped.width > px(0.) { shaped.width } else { self.font_size * 0.6 };
        size(width, (self.font_size * LINE_HEIGHT).round())
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let m = &k.modifiers;
        // Copy / paste: Ctrl-Shift-C/V (Cmd-C/V on macOS goes through the app menu actions).
        if m.control && m.shift && !m.alt && (k.key == "c" || k.key == "v") {
            if k.key == "c" {
                self.copy(cx);
            } else if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.paste(&text);
            }
            cx.stop_propagation();
            return;
        }
        if m.shift && !m.control && (k.key == "pageup" || k.key == "pagedown") {
            if let Some(session) = &self.session {
                session.term.lock().scroll_display(if k.key == "pageup" { Scroll::PageUp } else { Scroll::PageDown });
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let Some(session) = self.session() else { return };
        let mode = *session.term.lock().mode();
        if let Some(bytes) = keys::to_esc(k, mode) {
            self.write(&bytes);
            cx.stop_propagation();
            cx.notify();
        }
        let _ = window;
    }

    pub fn copy(&self, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        if let Some(text) = session.term.lock().selection_to_string().filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn link_under(&self, position: Point<Pixels>, window: &mut Window) -> Option<Link> {
        let (point, _) = self.grid_point(position, self.bounds.get(), window)?;
        let session = self.session.as_ref()?;
        links::link_at(&*session.term.lock(), point)
    }

    fn set_hovered_link(&mut self, link: Option<Link>, cx: &mut Context<Self>) {
        if self.hovered_link != link {
            self.hovered_link = link;
            cx.notify();
        }
    }

    fn grid_point(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) -> Option<(AlacPoint, Direction)> {
        let session = self.session.as_ref()?;
        let cell = self.cell_size(window);
        let x = (position.x - bounds.origin.x - px(PADDING_X)).max(px(0.));
        let y = (position.y - bounds.origin.y - px(PADDING_Y)).max(px(0.));
        let term = session.term.lock();
        let col = ((x / cell.width) as usize).min(term.columns().saturating_sub(1));
        let row = ((y / cell.height) as usize).min(term.screen_lines().saturating_sub(1));
        let side = if (x / cell.width).fract() < 0.5 { Direction::Left } else { Direction::Right };
        let offset = term.grid().display_offset();
        Some((AlacPoint::new(Line(row as i32 - offset as i32), Column(col)), side))
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let session = self.session.clone();
        let font = self.font.clone();
        let font_size = self.font_size;
        let cell = self.cell_size(window);
        let focus = self.focus.clone();
        let focused = self.focus.is_focused(window);
        let error = self.start_error.clone();
        let painted_bounds = self.bounds.clone();
        let link_cells = self.hovered_link.as_ref().map(|l| l.cells.clone()).unwrap_or_default();
        let scrollbar = self.session.clone().map(|session| {
            let handle = ScrollbackHandle { session, bounds: self.bounds.clone(), line: cell.height };
            ui::widgets::vertical_scrollbar("terminal-scrollbar", &handle)
        });

        div()
            .id("terminal")
            .relative()
            .track_focus(&self.focus)
            .key_context("Terminal")
            .size_full()
            .bg(theme::terminal_bg())
            .cursor(if self.hovered_link.is_some() { CursorStyle::PointingHand } else { CursorStyle::IBeam })
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &super::SendTab, _, cx| {
                this.write(b"\t");
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &super::SendBackTab, _, cx| {
                this.write(b"\x1b[Z");
                cx.notify();
            }))
            // Files dropped from the system: their paths, quoted, as if typed.
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(theme::accent().opacity(0.08)))
            // …and files dragged from the explorer.
            .drag_over::<ui::drag::DraggedPaths>(|style, _, _, _| style.bg(theme::accent().opacity(0.08)))
            .on_drop(cx.listener(|this, paths: &ui::drag::DraggedPaths, window, cx| {
                let paths: Vec<String> = paths.0.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                this.paste(&crate::shell::quote_paths(&paths));
                this.focus(window, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let paths: Vec<String> = paths.paths().iter().map(|p| p.to_string_lossy().into_owned()).collect();
                if !paths.is_empty() {
                    this.paste(&crate::shell::quote_paths(&paths));
                    this.focus(window, cx);
                }
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                this.hovered_link = None;
                let Some(session) = &this.session else { return };
                let delta = event.delta.pixel_delta(cell.height).y;
                let lines = (delta / cell.height).round() as i32;
                if lines == 0 {
                    return;
                }
                let mut term = session.term.lock();
                let mode = *term.mode();
                // Full-screen programs scroll themselves: send them arrows instead.
                if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
                    && !mode.intersects(TermMode::MOUSE_MODE)
                {
                    drop(term);
                    let key = if lines > 0 { "\x1b[A" } else { "\x1b[B" };
                    let app = if mode.contains(TermMode::APP_CURSOR) { key.replace('[', "O") } else { key.to_string() };
                    session.write(app.repeat(lines.unsigned_abs() as usize).as_bytes());
                } else {
                    term.scroll_display(Scroll::Delta(lines));
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.focus(window, cx);
                    let bounds = this.bounds.get();
                    let Some((point, side)) = this.grid_point(event.position, bounds, window) else { return };
                    if let Some(session) = &this.session {
                        let ty = match event.click_count {
                            2 => SelectionType::Semantic,
                            3 => SelectionType::Lines,
                            _ => SelectionType::Simple,
                        };
                        session.term.lock().selection = Some(Selection::new(ty, point, side));
                        this.selecting = true;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if event.pressed_button.is_none() {
                    let link = this.link_under(event.position, window);
                    this.set_hovered_link(link, cx);
                    return;
                }
                if !this.selecting || event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let bounds = this.bounds.get();
                let Some((point, side)) = this.grid_point(event.position, bounds, window) else { return };
                if let Some(session) = &this.session
                    && let Some(selection) = session.term.lock().selection.as_mut()
                {
                    selection.update(point, side);
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.selecting = false;
                    let mut clicked = false;
                    if let Some(session) = &this.session {
                        let mut term = session.term.lock();
                        if term.selection.as_ref().is_some_and(|s| s.is_empty()) {
                            term.selection = None;
                            clicked = true;
                        }
                    }
                    // A plain click on a link opens it.
                    if clicked
                        && event.click_count == 1
                        && let Some(link) = this.link_under(event.position, window)
                    {
                        cx.open_url(&link.url);
                    }
                    // Linux habit: the selection is also the primary clipboard.
                    #[cfg(target_os = "linux")]
                    if let Some(session) = &this.session
                        && let Some(text) = session.term.lock().selection_to_string().filter(|t| !t.is_empty())
                    {
                        cx.write_to_primary(ClipboardItem::new_string(text));
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _: &MouseDownEvent, _, _cx| {
                    #[cfg(target_os = "linux")]
                    if let Some(text) = _cx.read_from_primary().and_then(|c| c.text()) {
                        this.paste(&text);
                    }
                    let _ = this;
                }),
            )
            .child(
                canvas(
                    move |bounds, _window, _cx| {
                        painted_bounds.set(bounds);
                        if let Some(session) = &session {
                            let cols = ((bounds.size.width - px(PADDING_X * 2.)) / cell.width).floor().max(2.) as u16;
                            let rows = ((bounds.size.height - px(PADDING_Y * 2.)) / cell.height).floor().max(1.) as u16;
                            let size = GridSize { cols, rows };
                            if session.grid_size() != size {
                                session.resize(size);
                            }
                        }
                        session
                    },
                    move |bounds, session, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                        let Some(session) = session else {
                            if let Some(error) = error {
                                paint_text_line(
                                    &error,
                                    bounds.origin + point(px(PADDING_X), px(PADDING_Y)),
                                    &font,
                                    font_size,
                                    cell,
                                    theme::ansi(1),
                                    window,
                                    cx,
                                );
                            }
                            return;
                        };
                        paint_grid(&session, bounds, &font, font_size, cell, focused, window, cx);
                        paint_link(&session, &link_cells, bounds, cell, window);
                    },
                )
                .size_full(),
            )
            .children(scrollbar)
    }
}

/// The scrollback as the scrollbar sees it: the history above the screen is the content scrolled
/// past, and alacritty's display offset (lines up from the bottom) is where the view is.
#[derive(Clone)]
struct ScrollbackHandle {
    session: Arc<TerminalSession>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    line: Pixels,
}

impl ScrollbackHandle {
    /// Lines of history, and how far up from the bottom the view is.
    fn lines(&self) -> (usize, usize) {
        let term = self.session.term.lock();
        (term.grid().history_size(), term.grid().display_offset())
    }
}

impl gpui_kit::component::scroll::ScrollbarHandle for ScrollbackHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.bounds.get()
    }

    fn offset(&self) -> Point<Pixels> {
        let (history, offset) = self.lines();
        point(px(0.), -(self.line * history.saturating_sub(offset) as f32))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let (history, current) = self.lines();
        let top = ((-offset.y / self.line).round().max(0.) as usize).min(history);
        let target = history - top;
        if target != current {
            self.session.term.lock().scroll_display(Scroll::Delta(target as i32 - current as i32));
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let viewport = self.bounds.get().size;
        size(viewport.width, viewport.height + self.line * self.lines().0 as f32)
    }
}

/// The hovered link's underline.
fn paint_link(
    session: &TerminalSession,
    cells: &[(Line, std::ops::Range<usize>)],
    bounds: Bounds<Pixels>,
    cell: Size<Pixels>,
    window: &mut Window,
) {
    if cells.is_empty() {
        return;
    }
    let (offset, lines) = {
        let term = session.term.lock();
        (term.grid().display_offset() as i32, term.screen_lines() as i32)
    };
    let origin = bounds.origin + point(px(PADDING_X), px(PADDING_Y));
    for (line, cols) in cells {
        let row = line.0 + offset;
        if row < 0 || row >= lines {
            continue;
        }
        let y = origin.y + cell.height * (row + 1) as f32 - px(1.);
        let rect = Bounds::new(
            point(origin.x + cell.width * cols.start as f32, y),
            size(cell.width * cols.len() as f32, px(1.)),
        );
        window.paint_quad(fill(rect, theme::accent()));
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_text_line(
    text: &str,
    origin: Point<Pixels>,
    font: &Font,
    font_size: Pixels,
    cell: Size<Pixels>,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(text.to_string().into(), font_size, &[run], None);
    let _ = shaped.paint(origin, cell.height, TextAlign::Left, None, window, cx);
}

fn resolve(color: Color, colors: &Colors, bold: bool, dim: bool) -> Hsla {
    let rgb_to_hsla =
        |rgb: Rgb| -> Hsla { gpui_kit::rgb(((rgb.r as u32) << 16) | ((rgb.g as u32) << 8) | rgb.b as u32).into() };
    let mut hsla = match color {
        Color::Spec(rgb) => rgb_to_hsla(rgb),
        Color::Indexed(index) => {
            let index = if bold && index < 8 { index + 8 } else { index };
            match colors[index as usize] {
                Some(rgb) => rgb_to_hsla(rgb),
                None => theme::indexed(index),
            }
        }
        Color::Named(named) => {
            let named = if bold { named.to_bright() } else { named };
            match colors[named] {
                Some(rgb) => rgb_to_hsla(rgb),
                None => theme::named(named),
            }
        }
    };
    if dim {
        hsla.a *= 0.6;
    }
    hsla
}

/// A cell as painted: column, character (and the combining ones), colors, style flags.
type PaintedCell = (usize, char, Option<Vec<char>>, Hsla, Hsla, Flags);

#[allow(clippy::too_many_arguments)]
fn paint_grid(
    session: &TerminalSession,
    bounds: Bounds<Pixels>,
    font: &Font,
    font_size: Pixels,
    cell: Size<Pixels>,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let term = session.term.lock();
    let content = term.renderable_content();
    let colors = content.colors;
    let offset = content.display_offset;
    let selection = content.selection;
    let cursor = content.cursor;
    let show_cursor = content.mode.contains(TermMode::SHOW_CURSOR) && offset == 0;
    let origin = bounds.origin + point(px(PADDING_X), px(PADDING_Y));
    let default_bg = theme::terminal_bg();
    let lines = term.screen_lines();

    // One row at a time: backgrounds merged, text in runs of the same style.
    let mut rows: Vec<Vec<PaintedCell>> = vec![Vec::new(); lines];
    for indexed in content.display_iter {
        let Some(row) = usize::try_from(indexed.point.line.0 + offset as i32).ok().filter(|r| *r < lines) else {
            continue;
        };
        let c = indexed.cell;
        if c.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let bold = c.flags.contains(Flags::BOLD);
        let dim = c.flags.contains(Flags::DIM);
        let mut fg = resolve(c.fg, colors, bold, dim);
        let mut bg = resolve(c.bg, colors, false, false);
        if c.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if selection.is_some_and(|s| s.contains(indexed.point)) {
            bg = theme::terminal_selection();
        }
        if c.flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        rows[row].push((indexed.point.column.0, c.c, c.zerowidth().map(|z| z.to_vec()), fg, bg, c.flags));
    }

    for (row, cells) in rows.iter().enumerate() {
        let y = origin.y + cell.height * row as f32;
        // Backgrounds.
        let mut start: Option<(usize, Hsla)> = None;
        let flush_bg = |from: usize, to: usize, color: Hsla, window: &mut Window| {
            if color == default_bg {
                return;
            }
            let rect = Bounds::new(
                point(origin.x + cell.width * from as f32, y),
                size(cell.width * (to - from) as f32, cell.height),
            );
            window.paint_quad(fill(rect, color));
        };
        let mut last_col = 0;
        for (col, _, _, _, bg, flags) in cells {
            let width = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            match start {
                Some((_, color)) if color == *bg && last_col == *col => {}
                Some((from, color)) => {
                    flush_bg(from, last_col, color, window);
                    start = Some((*col, *bg));
                }
                None => start = Some((*col, *bg)),
            }
            last_col = col + width;
        }
        if let Some((from, color)) = start {
            flush_bg(from, last_col, color, window);
        }

        // Text: runs of cells with the same style, drawn from their first cell.
        let mut i = 0;
        while i < cells.len() {
            let (col, _, _, fg, _, flags) = &cells[i];
            let style = *flags
                & (Flags::BOLD
                    | Flags::ITALIC
                    | Flags::UNDERLINE
                    | Flags::STRIKEOUT
                    | Flags::DOUBLE_UNDERLINE
                    | Flags::UNDERCURL);
            let mut text = String::new();
            let mut j = i;
            let mut expected = *col;
            while j < cells.len() {
                let (c_col, c, extra, c_fg, _, c_flags) = &cells[j];
                let c_style = *c_flags
                    & (Flags::BOLD
                        | Flags::ITALIC
                        | Flags::UNDERLINE
                        | Flags::STRIKEOUT
                        | Flags::DOUBLE_UNDERLINE
                        | Flags::UNDERCURL);
                // Wide glyphs and gaps break the run so every cell stays on its column.
                if *c_col != expected || c_fg != fg || c_style != style || (j > i && c_flags.contains(Flags::WIDE_CHAR))
                {
                    break;
                }
                text.push(if *c == '\0' { ' ' } else { *c });
                if let Some(extra) = extra {
                    text.extend(extra);
                }
                expected = c_col + 1;
                j += 1;
                if c_flags.contains(Flags::WIDE_CHAR) {
                    break;
                }
            }
            if j == i {
                j = i + 1;
            }
            if !text.trim().is_empty() || style.intersects(Flags::UNDERLINE | Flags::STRIKEOUT) {
                let mut run_font = font.clone();
                if style.contains(Flags::BOLD) {
                    run_font.weight = FontWeight::BOLD;
                }
                if style.contains(Flags::ITALIC) {
                    run_font.style = FontStyle::Italic;
                }
                let underline =
                    style.intersects(Flags::UNDERLINE | Flags::DOUBLE_UNDERLINE | Flags::UNDERCURL).then(|| {
                        UnderlineStyle { thickness: px(1.), color: Some(*fg), wavy: style.contains(Flags::UNDERCURL) }
                    });
                let strikethrough = style
                    .contains(Flags::STRIKEOUT)
                    .then(|| StrikethroughStyle { thickness: px(1.), color: Some(*fg) });
                let run = TextRun {
                    len: text.len(),
                    font: run_font,
                    color: *fg,
                    background_color: None,
                    underline,
                    strikethrough,
                };
                let shaped = window.text_system().shape_line(text.into(), font_size, &[run], None);
                let x = origin.x + cell.width * *col as f32;
                let _ = shaped.paint(point(x, y), cell.height, TextAlign::Left, None, window, cx);
            }
            i = j;
        }
    }

    if show_cursor {
        let row = cursor.point.line.0 + offset as i32;
        if row >= 0 && (row as usize) < lines {
            let x = origin.x + cell.width * cursor.point.column.0 as f32;
            let y = origin.y + cell.height * row as f32;
            let color = theme::terminal_cursor();
            let rect = match (focused, cursor.shape) {
                (_, CursorShape::Hidden) => None,
                (false, _) => {
                    Some(outline(Bounds::new(point(x, y), size(cell.width, cell.height)), color, BorderStyle::Solid))
                }
                (true, CursorShape::Beam) => Some(fill(Bounds::new(point(x, y), size(px(2.), cell.height)), color)),
                (true, CursorShape::Underline) => {
                    Some(fill(Bounds::new(point(x, y + cell.height - px(2.)), size(cell.width, px(2.))), color))
                }
                (true, _) => Some(fill(Bounds::new(point(x, y), size(cell.width, cell.height)), color)),
            };
            if let Some(rect) = rect {
                window.paint_quad(rect);
            }
            // The character under a block cursor, in the background color, so it stays readable.
            if focused && matches!(cursor.shape, CursorShape::Block) {
                let grid = term.grid();
                let c = grid[cursor.point].c;
                if c != ' ' && c != '\0' {
                    paint_text_line(
                        &c.to_string(),
                        point(x, y),
                        font,
                        font_size,
                        cell,
                        theme::terminal_bg(),
                        window,
                        cx,
                    );
                }
            }
        }
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if !text.is_empty() {
            self.write(text.as_bytes());
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // Where the IME window should appear: at the cursor.
        let session = self.session.as_ref()?;
        let cell = self.cell_size(window);
        let term = session.term.lock();
        let cursor = term.grid().cursor.point;
        let origin = element_bounds.origin
            + point(
                px(PADDING_X) + cell.width * cursor.column.0 as f32,
                px(PADDING_Y) + cell.height * cursor.line.0 as f32,
            );
        Some(Bounds::new(origin, cell))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
