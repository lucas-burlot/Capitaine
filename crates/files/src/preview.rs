//! What a file tab shows besides text: an image, the pages of a PDF, a CSV file as a table, the
//! drawing an SVG makes. Images and PDF take the editor's place; CSV and SVG keep their text, with
//! the preview a click away.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc;

use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{icons, theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Drawn in the editor's place.
    Image(ImageFormat),
    Pdf,
    /// Text, with its drawing beside it.
    Svg,
    /// Text, shown as a table.
    Table,
}

impl Kind {
    /// Whether the file's text goes into the editor.
    pub fn is_text(self) -> bool {
        matches!(self, Kind::Svg | Kind::Table)
    }
}

/// What the file's extension says it is, when the tab can show it as more than text.
pub fn kind_of(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => Kind::Image(ImageFormat::Png),
        "jpg" | "jpeg" => Kind::Image(ImageFormat::Jpeg),
        "gif" => Kind::Image(ImageFormat::Gif),
        "webp" => Kind::Image(ImageFormat::Webp),
        "bmp" => Kind::Image(ImageFormat::Bmp),
        "tif" | "tiff" => Kind::Image(ImageFormat::Tiff),
        "ico" => Kind::Image(ImageFormat::Ico),
        "pbm" | "pgm" | "ppm" | "pnm" => Kind::Image(ImageFormat::Pnm),
        "pdf" => Kind::Pdf,
        "svg" => Kind::Svg,
        "csv" | "tsv" | "tab" => Kind::Table,
        _ => return None,
    })
}

/// Above this, an image or a PDF isn't read.
pub const MAX_PREVIEW_BYTES: u64 = 200 * 1024 * 1024;

/// Reads a file for a preview, unless it's gone or too large.
pub fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|_| "Le fichier n’existe plus.".to_string())?;
    if meta.len() > MAX_PREVIEW_BYTES {
        return Err(format!("Fichier trop volumineux pour l’aperçu ({} Mo).", meta.len() / 1_000_000));
    }
    std::fs::read(path).map_err(|error| format!("Lecture impossible : {error}"))
}

/// "245 ko", "3,4 Mo".
pub fn human_size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} o"),
        1_000..1_000_000 => format!("{} ko", bytes / 1_000),
        _ => format!("{:.1} Mo", bytes as f64 / 1_000_000.).replace('.', ","),
    }
}

// ---- Images ---------------------------------------------------------------------------------------

/// A decoded image, and the size of the file it came from.
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

/// Decodes an image file's bytes (an animated GIF keeps its frames).
pub fn decode_image(bytes: Vec<u8>, format: ImageFormat, svg: SvgRenderer) -> Result<Picture, String> {
    let size = bytes.len() as u64;
    let image =
        Image::from_bytes(format, bytes).to_image_data(svg).map_err(|error| format!("Image illisible : {error}"))?;
    let pixels = image.size(0);
    Ok(Picture { width: pixels.width.0.max(0) as u32, height: pixels.height.0.max(0) as u32, image, bytes: size })
}

/// The longest side an SVG is drawn at, so that a small icon stays sharp shown large.
const SVG_PIXELS: f32 = 1600.;

fn illegible_svg(error: impl std::fmt::Display) -> String {
    format!("SVG illisible : {error}")
}

/// Draws an SVG's text, and says the drawing's own size.
pub fn draw_svg(text: &str, svg: &SvgRenderer) -> Result<(Arc<RenderImage>, Size<f32>), String> {
    // GPUI draws an SVG twice its size, for smooth edges.
    let first = svg.render_single_frame(text.as_bytes(), 1.0).map_err(illegible_svg)?;
    let pixels = first.size(0);
    let natural = Size {
        width: (pixels.width.0.max(1) as f32 / SMOOTH_SVG_SCALE_FACTOR).max(1.),
        height: (pixels.height.0.max(1) as f32 / SMOOTH_SVG_SCALE_FACTOR).max(1.),
    };
    let longest = pixels.width.0.max(pixels.height.0).max(1) as f32;
    if longest >= SVG_PIXELS {
        return Ok((first, natural));
    }
    let sharp = svg.render_single_frame(text.as_bytes(), (SVG_PIXELS / longest).min(64.)).map_err(illegible_svg)?;
    Ok((sharp, natural))
}

/// An image drawn as large as it is, smaller if the pane is (never larger: it would blur).
pub fn fitted(image: Arc<RenderImage>, width: f32, height: f32) -> Img {
    img(image).size_full().max_w(px(width)).max_h(px(height)).object_fit(ObjectFit::Contain)
}

// ---- CSV ------------------------------------------------------------------------------------------

/// The separator of a CSV file: a tab for `.tsv`, otherwise the most frequent of `,` `;` tab `|` on
/// the first line (`;` is what a French spreadsheet writes).
pub fn delimiter(path: &Path, text: &str) -> char {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if ext == "tsv" || ext == "tab" {
        return '\t';
    }
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
    let mut quoted = false;
    let mut counts = [(',', 0usize), (';', 0), ('\t', 0), ('|', 0)];
    for c in line.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && let Some(count) = counts.iter_mut().find(|(d, _)| *d == c) {
            count.1 += 1;
        }
    }
    // The first one wins a tie: `,` when there's none at all.
    counts.iter().fold((',', 0), |best, &(d, n)| if n > best.1 { (d, n) } else { best }).0
}

/// The rows of a CSV text (RFC 4180): fields in double quotes may hold the separator, line breaks
/// and doubled quotes. Blank lines are skipped.
pub fn parse_csv(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let end_row = |row: &mut Vec<String>, field: &mut String, rows: &mut Vec<Vec<String>>| {
        row.push(std::mem::take(field));
        if !(row.len() == 1 && row[0].is_empty()) {
            rows.push(std::mem::take(row));
        }
        row.clear();
    };
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => end_row(&mut row, &mut field, &mut rows),
            c if c == delimiter => row.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        end_row(&mut row, &mut field, &mut rows);
    }
    rows
}

/// A cell read as a number: `12`, `-3.5`, `1 234,5` (French), `42 %`.
fn number(cell: &str) -> Option<f64> {
    let cell: String = cell.chars().filter(|c| !c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{202f}')).collect();
    let cell = cell.strip_suffix('%').unwrap_or(&cell);
    if cell.is_empty() {
        return None;
    }
    let cell = if cell.contains(',') && !cell.contains('.') { cell.replace(',', ".") } else { cell.to_string() };
    cell.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Numbers in their order, before text in natural order (`file2` before `file10`).
fn compare_cells(a: &str, b: &str) -> Ordering {
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => crate::natural_cmp(a, b),
    }
}

/// How many rows the column widths and kinds are guessed from.
const SAMPLE_ROWS: usize = 500;
const CHAR_WIDTH: f32 = 7.2;
const CELL_PADDING: f32 = 24.;

fn width_for(chars: usize, max: f32) -> Pixels {
    px((chars as f32 * CHAR_WIDTH + CELL_PADDING).clamp(56., max))
}

fn cell_of(row: &[SharedString], i: usize) -> &str {
    row.get(i).map(|c| c.as_ref()).unwrap_or("")
}

/// A CSV file as the table component reads it: its first row is the header, and a first column
/// numbers the rows, as in the file.
pub struct CsvTable {
    header: Vec<SharedString>,
    rows: Vec<Vec<SharedString>>,
    /// The rows in the order shown (sorted, or as in the file).
    order: Vec<usize>,
    widths: Vec<Pixels>,
    /// Columns of numbers, aligned right.
    numeric: Vec<bool>,
}

impl CsvTable {
    pub fn new(mut rows: Vec<Vec<String>>) -> Self {
        let header = if rows.is_empty() { Vec::new() } else { rows.remove(0) };
        let columns = rows.iter().map(Vec::len).chain([header.len()]).max().unwrap_or(0);
        let header: Vec<SharedString> = (0..columns)
            .map(|i| match header.get(i).map(|h| h.trim()).filter(|h| !h.is_empty()) {
                Some(name) => SharedString::from(name.to_string()),
                None => SharedString::from(format!("Colonne {}", i + 1)),
            })
            .collect();
        let rows: Vec<Vec<SharedString>> =
            rows.into_iter().map(|row| row.into_iter().map(SharedString::from).collect()).collect();
        let sample = &rows[..rows.len().min(SAMPLE_ROWS)];
        let widths = (0..columns)
            .map(|i| {
                let longest = sample.iter().map(|r| cell_of(r, i).chars().count()).max().unwrap_or(0);
                width_for(longest.max(header[i].chars().count() + 2), 360.)
            })
            .collect();
        let numeric = (0..columns)
            .map(|i| {
                let filled: Vec<&str> = sample.iter().map(|r| cell_of(r, i).trim()).filter(|c| !c.is_empty()).collect();
                !filled.is_empty() && filled.iter().filter(|c| number(c).is_some()).count() * 10 >= filled.len() * 9
            })
            .collect();
        Self { order: (0..rows.len()).collect(), header, rows, widths, numeric }
    }

    /// Columns (without the row numbers), rows (without the header).
    pub fn size(&self) -> (usize, usize) {
        (self.header.len(), self.rows.len())
    }

    fn cell(&self, row: usize, column: usize) -> SharedString {
        self.rows.get(row).and_then(|r| r.get(column)).cloned().unwrap_or_default()
    }
}

impl TableDelegate for CsvTable {
    fn columns_count(&self, _: &App) -> usize {
        self.header.len() + 1
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        if col_ix == 0 {
            let digits = self.rows.len().max(1).to_string().len();
            return Column::new("#", "").width(width_for(digits, 120.)).fixed_left().resizable(false).text_right();
        }
        let i = col_ix - 1;
        let column = Column::new(SharedString::from(format!("c{i}")), self.header[i].clone())
            .width(self.widths[i])
            .min_width(px(40.))
            .max_width(px(1200.))
            .sortable();
        if self.numeric[i] { column.text_right() } else { column }
    }

    fn perform_sort(&mut self, col_ix: usize, sort: ColumnSort, _: &mut Window, _: &mut Context<TableState<Self>>) {
        let Some(column) = col_ix.checked_sub(1) else { return };
        let mut order: Vec<usize> = (0..self.rows.len()).collect();
        if sort != ColumnSort::Default {
            order.sort_by(|&a, &b| compare_cells(cell_of(&self.rows[a], column), cell_of(&self.rows[b], column)));
            if sort == ColumnSort::Descending {
                order.reverse();
            }
        }
        self.order = order;
    }

    fn fit_column(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> Option<Pixels> {
        let column = col_ix.checked_sub(1)?;
        let longest = self.rows.iter().map(|r| r.get(column).map(|c| c.chars().count()).unwrap_or(0)).max();
        Some(width_for(longest.unwrap_or(0).max(self.header[column].chars().count() + 2), 1200.))
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let row = self.order.get(row_ix).copied().unwrap_or(row_ix);
        if col_ix == 0 {
            return div().w_full().truncate().text_color(theme::faint()).child((row + 1).to_string());
        }
        // A line break in a field would make the row taller than the others.
        let text = self.cell(row, col_ix - 1);
        let text = if text.contains('\n') { SharedString::from(text.replace(['\r', '\n'], " ")) } else { text };
        div().w_full().truncate().text_color(theme::fg()).child(text)
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let row = self.order.get(row_ix).copied().unwrap_or(row_ix);
        Some(if col_ix == 0 { (row + 1).to_string().into() } else { self.cell(row, col_ix - 1) })
    }
}

// ---- PDF ------------------------------------------------------------------------------------------

/// What the thread drawing a PDF says.
pub enum PdfEvent {
    /// The document is open: its pages' sizes, in points.
    Opened(Vec<(f32, f32)>),
    Failed(String),
    /// A page drawn this many pixels wide (`None`: it couldn't be).
    Page {
        index: usize,
        width: u32,
        image: Option<Arc<RenderImage>>,
    },
}

/// The pages of a PDF are drawn on a thread of their own, which ends when this is dropped.
pub struct PdfRenderer {
    requests: mpsc::Sender<(usize, u32)>,
}

/// Opens a PDF on its own thread. Pages are drawn as they're asked for, the last asked first: the
/// ones on screen when you scroll fast.
pub fn open_pdf(bytes: Vec<u8>) -> (PdfRenderer, async_channel::Receiver<PdfEvent>) {
    let (requests, asked) = mpsc::channel::<(usize, u32)>();
    let (events, received) = async_channel::unbounded();
    let spawned = std::thread::Builder::new().name("pdf".into()).spawn(move || {
        use hayro::hayro_interpret::InterpreterSettings;
        use hayro::hayro_syntax::{LoadPdfError, Pdf};
        let pdf = match Pdf::new(bytes) {
            Ok(pdf) => pdf,
            Err(error) => {
                let reason = match error {
                    LoadPdfError::Decryption(_) => "PDF protégé par un mot de passe : il ne s’affiche pas ici.",
                    LoadPdfError::Invalid => "PDF illisible.",
                };
                let _ = events.send_blocking(PdfEvent::Failed(reason.into()));
                return;
            }
        };
        let pages = pdf.pages();
        if pages.is_empty() {
            let _ = events.send_blocking(PdfEvent::Failed("Ce PDF n’a aucune page.".into()));
            return;
        }
        if events.send_blocking(PdfEvent::Opened(pages.iter().map(|p| p.render_dimensions()).collect())).is_err() {
            return;
        }
        let cache = hayro::RenderCache::new();
        let settings = InterpreterSettings::default();
        let mut queue: Vec<(usize, u32)> = Vec::new();
        loop {
            if queue.is_empty() {
                match asked.recv() {
                    Ok(request) => queue.push(request),
                    Err(_) => return,
                }
            }
            queue.extend(asked.try_iter());
            let Some((index, width)) = queue.pop() else { continue };
            // A page asked again at another width (a zoom) is drawn at the last one only.
            queue.retain(|(i, _)| *i != index);
            // A page hayro can't draw mustn't take the others with it.
            let image = pages.get(index).and_then(|page| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw_page(page, width, &cache, &settings)))
                    .ok()
                    .flatten()
            });
            if events.send_blocking(PdfEvent::Page { index, width, image }).is_err() {
                return;
            }
        }
    });
    if let Err(error) = spawned {
        let _ = received.close();
        log::warn!("PDF : thread non lancé : {error}");
    }
    (PdfRenderer { requests }, received)
}

/// The tallest a page is drawn, in pixels.
const MAX_PAGE_PIXELS: f32 = 16_384.;

fn draw_page<'a>(
    page: &'a hayro::hayro_syntax::page::Page<'a>,
    width: u32,
    cache: &hayro::RenderCache<'a>,
    settings: &hayro::hayro_interpret::InterpreterSettings,
) -> Option<Arc<RenderImage>> {
    let (w, h) = page.render_dimensions();
    let scale = (width as f32 / w.max(1.)).min(MAX_PAGE_PIXELS / h.max(1.));
    let pixmap = hayro::render(
        page,
        cache,
        settings,
        &hayro::RenderSettings::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    let (pw, ph) = (pixmap.width() as u32, pixmap.height() as u32);
    // On a white background every pixel is opaque: premultiplied or not, the same bytes. GPUI
    // wants them blue first.
    let mut data = pixmap.data_as_u8_slice().to_vec();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(pw, ph, data)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

// ---- Zoom -----------------------------------------------------------------------------------------

/// How large an image or the pages of a PDF are shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// As large as the tab allows (an image: never larger than it is).
    Fit,
    /// 1 is an image's pixel for a pixel of the window, a PDF's page at its size on paper.
    Scale(f32),
}

pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 8.;
const ZOOM_STEPS: [f32; 17] = [0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2., 3., 4., 6., 8.];

/// The next step of the + and − buttons from a scale (one between two steps goes to the nearer
/// one in that direction).
pub fn zoom_step(scale: f32, larger: bool) -> f32 {
    let next = if larger {
        ZOOM_STEPS.iter().copied().find(|s| *s > scale * 1.01)
    } else {
        ZOOM_STEPS.iter().rev().copied().find(|s| *s < scale * 0.99)
    };
    next.unwrap_or(if larger { MAX_ZOOM } else { MIN_ZOOM })
}

/// What a wheel turned with Ctrl (or ⌘) does to the scale: a notch is about 10 %.
pub fn wheel_factor(delta: ScrollDelta) -> f32 {
    let dy = f32::from(delta.pixel_delta(px(20.)).y);
    (dy * 0.005).clamp(-0.5, 0.5).exp()
}

/// Zooms by a factor around a point of the window (Ctrl + the wheel, a pinch).
pub type OnZoom = Rc<dyn Fn(f32, Point<Pixels>, &mut Window, &mut App)>;

/// A zoomed view of an image or of PDF pages: its scale, and the pane that scrolls it.
pub struct ZoomView {
    pub zoom: Zoom,
    scroll: ScrollHandle,
    /// The scale of the last frame (`Fit` included).
    shown: f32,
    /// A zoom keeps what's under this point of the pane (the pointer, or its middle) where it is:
    /// the point, and the scale before.
    anchor: Option<(Point<f32>, f32)>,
}

impl Default for ZoomView {
    fn default() -> Self {
        Self { zoom: Zoom::Fit, scroll: ScrollHandle::new(), shown: 1., anchor: None }
    }
}

impl ZoomView {
    /// The scale shown, in percent.
    pub fn percent(&self) -> u32 {
        (self.shown * 100.).round() as u32
    }

    pub fn fits(&self) -> bool {
        self.zoom == Zoom::Fit
    }

    /// Zooms, keeping what's under `around` (a point of the window; the middle of the pane if none)
    /// in its place.
    pub fn set(&mut self, zoom: Zoom, around: Option<Point<Pixels>>) {
        let zoom = match zoom {
            Zoom::Scale(scale) => Zoom::Scale(scale.clamp(MIN_ZOOM, MAX_ZOOM)),
            Zoom::Fit => Zoom::Fit,
        };
        if zoom == self.zoom {
            return;
        }
        let bounds = self.scroll.bounds();
        let point = match around {
            Some(at) => at - bounds.origin,
            None => point(bounds.size.width / 2., bounds.size.height / 2.),
        };
        // Zoomed twice before a frame: the first anchor's scale is still the one on screen.
        let before = self.anchor.map(|(_, scale)| scale).unwrap_or(self.shown);
        self.anchor = Some((point.map(f32::from), before));
        self.zoom = zoom;
    }

    pub fn step(&mut self, larger: bool, around: Option<Point<Pixels>>) {
        self.set(Zoom::Scale(zoom_step(self.shown, larger)), around);
    }

    pub fn scale_by(&mut self, factor: f32, around: Option<Point<Pixels>>) {
        self.set(Zoom::Scale(self.shown * factor), around);
    }

    /// The pane's size, as last drawn (before the first frame: a guess).
    fn pane(&self) -> (f32, f32) {
        let size = self.scroll.bounds().size;
        if size.width > px(0.) { (f32::from(size.width), f32::from(size.height)) } else { (900., 700.) }
    }

    /// The scale of this frame: scrolls so that the anchor stays put.
    fn settle(&mut self, scale: f32) {
        if let Some((at, before)) = self.anchor.take() {
            let ratio = scale / before.max(0.001);
            let offset = self.scroll.offset();
            let x = (-f32::from(offset.x) + at.x) * ratio - at.x;
            let y = (-f32::from(offset.y) + at.y) * ratio - at.y;
            self.scroll.set_offset(point(px(-x.max(0.)), px(-y.max(0.))));
        }
        self.shown = scale;
    }

    /// The pane that scrolls `content` (`width` × `height`, centered when smaller than the pane).
    /// Ctrl + the wheel, and a pinch, zoom through `on_zoom` (a factor, around a point).
    fn pane_element(
        &self,
        id: &'static str,
        width: f32,
        height: f32,
        content: impl IntoElement,
        on_zoom: OnZoom,
    ) -> AnyElement {
        let (pane_width, pane_height) = self.pane();
        let on_pinch = on_zoom.clone();
        div()
            .id(id)
            .size_full()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .bg(theme::panel())
            .child(
                div()
                    .flex()
                    .justify_center()
                    .items_start()
                    .w(px(width.max(pane_width)))
                    .h(px(height.max(pane_height)))
                    .on_scroll(move |event, window, cx| {
                        let zooming =
                            if cfg!(target_os = "macos") { event.modifiers.platform } else { event.modifiers.control };
                        if zooming {
                            on_zoom(wheel_factor(event.delta), event.position, window, cx);
                            cx.stop_propagation();
                        }
                    })
                    .on_pinch(move |event, window, cx| on_pinch(1. + event.delta, event.position, window, cx))
                    .child(content),
            )
            .into_any_element()
    }
}

/// The margin around an image or the pages of a PDF.
const MARGIN: f32 = 24.;

/// An image in its tab.
pub struct ImageView {
    pub picture: Picture,
    pub view: ZoomView,
}

impl ImageView {
    pub fn new(picture: Picture) -> Self {
        Self { picture, view: ZoomView::default() }
    }

    /// Stays as zoomed as the previous image of the same file.
    pub fn keep_place(&mut self, previous: &ImageView) {
        self.view.zoom = previous.view.zoom;
        self.view.scroll = previous.view.scroll.clone();
    }

    pub fn element(&mut self, on_zoom: OnZoom) -> AnyElement {
        let (pane_width, pane_height) = self.view.pane();
        let (width, height) = (self.picture.width.max(1) as f32, self.picture.height.max(1) as f32);
        let scale = match self.view.zoom {
            Zoom::Fit => ((pane_width - 2. * MARGIN) / width).min((pane_height - 2. * MARGIN) / height).clamp(0.01, 1.),
            Zoom::Scale(scale) => scale,
        };
        self.view.settle(scale);
        let (w, h) = (width * scale, height * scale);
        // Centered vertically too, while it fits.
        let top = ((pane_height - h) / 2.).max(MARGIN);
        let image =
            div().pt(px(top)).px(px(MARGIN)).pb(px(MARGIN)).child(img(self.picture.image.clone()).w(px(w)).h(px(h)));
        self.view.pane_element("image-view", w + 2. * MARGIN, h + top + MARGIN, image, on_zoom)
    }
}

const PAGE_GAP: f32 = 16.;
/// The widest a page is shown fitted, in pixels of the window.
const MAX_PAGE_WIDTH: f32 = 1000.;
/// Pixels of the window for a point of the page at 100 %: its size on paper (96 dpi).
const POINT: f32 = 96. / 72.;
/// Pages are drawn at widths rounded up to this, so that a small resize draws nothing again.
const WIDTH_STEP: f32 = 256.;
/// The largest a page is drawn: more zoomed, it's enlarged (and less sharp). The GPU takes 4096
/// pixels a side everywhere, and a page this large weighs 64 Mo.
const MAX_DRAWN_WIDTH: f32 = 4096.;
const MAX_DRAWN_PIXELS: f32 = 16_000_000.;
/// Pages kept drawn either side of those on screen.
const KEPT_PAGES: usize = 2;

/// The pages of an open PDF, drawn as they come on screen.
pub struct PdfPages {
    renderer: PdfRenderer,
    pages: Vec<(f32, f32)>,
    images: HashMap<usize, (u32, Arc<RenderImage>)>,
    /// Pages asked for, not yet drawn.
    asked: HashSet<(usize, u32)>,
    failed: HashSet<usize>,
    pub view: ZoomView,
    /// The page in the middle of the screen, 0-based.
    current: usize,
}

impl PdfPages {
    pub fn new(renderer: PdfRenderer, pages: Vec<(f32, f32)>) -> Self {
        Self {
            renderer,
            pages,
            images: HashMap::new(),
            asked: HashSet::new(),
            failed: HashSet::new(),
            view: ZoomView::default(),
            current: 0,
        }
    }

    /// Stays where the previous opening of the same file was, as zoomed.
    pub fn keep_place(&mut self, previous: &PdfPages) {
        self.view.zoom = previous.view.zoom;
        self.view.scroll = previous.view.scroll.clone();
        self.current = previous.current.min(self.pages.len().saturating_sub(1));
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The page on screen, 1-based.
    pub fn current_page(&self) -> usize {
        self.current + 1
    }

    /// How many pages are drawn, and ready to show.
    pub fn drawn(&self) -> usize {
        self.images.len()
    }

    /// A page the thread drew. It drops the requests for a page it was asked again, at another
    /// width: none of them is waited for any longer.
    pub fn received(&mut self, index: usize, width: u32, image: Option<Arc<RenderImage>>, cx: &mut App) {
        self.asked.retain(|(i, _)| *i != index);
        match image {
            Some(image) => {
                if let Some((_, old)) = self.images.insert(index, (width, image)) {
                    cx.drop_image(old, None);
                }
            }
            None => {
                self.failed.insert(index);
            }
        }
    }

    /// Takes the drawn pages out of the GPU's memory.
    pub fn release(&mut self, cx: &mut App) {
        for (_, (_, image)) in self.images.drain() {
            cx.drop_image(image, None);
        }
    }

    pub fn element(&mut self, on_zoom: OnZoom, window: &mut Window, cx: &mut App) -> AnyElement {
        let (pane_width, pane_height) = self.view.pane();
        let widest = self.pages.iter().map(|p| p.0).fold(1., f32::max);
        // The zoom counts in sizes on paper; `scale` is pixels of the window per point.
        let zoom = match self.view.zoom {
            Zoom::Fit => (pane_width - 2. * MARGIN).clamp(120., MAX_PAGE_WIDTH) / widest / POINT,
            Zoom::Scale(zoom) => zoom,
        };
        self.view.settle(zoom);
        let scale = zoom * POINT;
        let mut tops = Vec::with_capacity(self.pages.len());
        let mut y = MARGIN;
        for (_, h) in &self.pages {
            tops.push(y);
            y += h * scale + PAGE_GAP;
        }
        let content_height = y - PAGE_GAP + MARGIN;
        let top = -f32::from(self.view.scroll.offset().y);
        let bottom = top + pane_height;
        let page_bottom = |i: usize| tops[i] + self.pages[i].1 * scale;
        let first = (0..self.pages.len()).find(|&i| page_bottom(i) >= top).unwrap_or(0);
        let last = (first..self.pages.len()).take_while(|&i| tops[i] <= bottom).last().unwrap_or(first);
        let middle = top + pane_height / 3.;
        self.current = (first..=last).find(|&i| page_bottom(i) >= middle).unwrap_or(first);

        // Draws what comes on screen (and the next page), and forgets what's far.
        let device = window.scale_factor();
        for i in first..=(last + 1).min(self.pages.len() - 1) {
            let (w, h) = self.pages[i];
            let largest = MAX_DRAWN_WIDTH.min((MAX_DRAWN_PIXELS * w / h.max(1.)).sqrt());
            let wanted = w * scale * device;
            let width = ((wanted / WIDTH_STEP).ceil() * WIDTH_STEP).min(largest.floor()) as u32;
            let drawn = self.images.get(&i).map(|(w, _)| *w);
            if drawn != Some(width) && !self.failed.contains(&i) && self.asked.insert((i, width)) {
                let _ = self.renderer.requests.send((i, width));
            }
        }
        let kept = first.saturating_sub(KEPT_PAGES)..=last + KEPT_PAGES;
        let far: Vec<usize> = self.images.keys().copied().filter(|i| !kept.contains(i)).collect();
        for i in far {
            if let Some((_, image)) = self.images.remove(&i) {
                cx.drop_image(image, Some(window));
            }
        }

        let pages = self.pages.iter().enumerate().map(|(i, (w, h))| {
            div().flex_shrink_0().w(px(w * scale)).h(px(h * scale)).bg(white()).shadow_md().map(|page| {
                match self.images.get(&i) {
                    Some((_, image)) => page.child(img(image.clone()).size_full()),
                    None if self.failed.contains(&i) => page
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(theme::danger())
                        .child("Page illisible"),
                    None => page,
                }
            })
        });
        let column = div().flex().flex_col().items_center().gap(px(PAGE_GAP)).p(px(MARGIN)).children(pages);
        self.view.pane_element("pdf-pages", widest * scale + 2. * MARGIN, content_height, column, on_zoom)
    }
}

/// The message shown while a preview is drawn.
pub fn drawing() -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(12.))
        .text_color(theme::faint())
        .child(icons::icon("loader-circle").size(px(14.)).text_color(theme::faint()))
        .child("Aperçu en cours…")
}

#[cfg(any(test, feature = "headless"))]
/// A PDF of one page, 200 × 100 points, with a black square: its offsets computed.
pub fn tiny_pdf() -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>",
        "<< /Length 21 >>\nstream\n0 0 0 rg 10 10 50 50 re f\nendstream",
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::{
        CsvTable, ImageFormat, Kind, MAX_ZOOM, MIN_ZOOM, Ordering, Path, PdfEvent, compare_cells, delimiter,
        human_size, kind_of, number, open_pdf, parse_csv, tiny_pdf, zoom_step,
    };

    #[test]
    fn kinds_from_extensions() {
        assert_eq!(kind_of(Path::new("a/logo.PNG")), Some(Kind::Image(ImageFormat::Png)));
        assert_eq!(kind_of(Path::new("photo.jpeg")), Some(Kind::Image(ImageFormat::Jpeg)));
        assert_eq!(kind_of(Path::new("doc.pdf")), Some(Kind::Pdf));
        assert_eq!(kind_of(Path::new("icon.svg")), Some(Kind::Svg));
        assert_eq!(kind_of(Path::new("data.tsv")), Some(Kind::Table));
        assert_eq!(kind_of(Path::new("main.rs")), None);
        assert_eq!(kind_of(Path::new("Makefile")), None);
    }

    #[test]
    fn guesses_the_separator() {
        assert_eq!(delimiter(Path::new("a.csv"), "nom;âge;ville\nA;3;B"), ';');
        assert_eq!(delimiter(Path::new("a.csv"), "a,b,c"), ',');
        assert_eq!(delimiter(Path::new("a.csv"), "\"x;y\",b,c"), ',');
        assert_eq!(delimiter(Path::new("a.tsv"), "a,b,c"), '\t');
        assert_eq!(delimiter(Path::new("a.csv"), "seul"), ',');
    }

    #[test]
    fn parses_quoted_fields() {
        let rows = parse_csv("\u{feff}a,b\r\n\"x, y\",\"il a dit \"\"oui\"\"\"\n\n\"deux\nlignes\",3\n", ',');
        assert_eq!(
            rows,
            vec![
                vec!["a".to_string(), "b".into()],
                vec!["x, y".into(), "il a dit \"oui\"".into()],
                vec!["deux\nlignes".into(), "3".into()],
            ]
        );
        assert_eq!(parse_csv("a;b;\n1;;3", ';'), vec![vec!["a", "b", ""], vec!["1", "", "3"]]);
        assert!(parse_csv("", ',').is_empty());
    }

    #[test]
    fn reads_numbers_the_french_way_too() {
        assert_eq!(number("12"), Some(12.));
        assert_eq!(number("-3.5"), Some(-3.5));
        assert_eq!(number("1 234,5"), Some(1234.5));
        assert_eq!(number("42 %"), Some(42.));
        assert_eq!(number("abc"), None);
        assert_eq!(number(""), None);
        assert_eq!(compare_cells("9", "10"), Ordering::Less);
        assert_eq!(compare_cells("file2", "file10"), Ordering::Less);
        assert_eq!(compare_cells("3", "abc"), Ordering::Less);
    }

    #[test]
    fn table_from_rows() {
        let table = CsvTable::new(parse_csv("nom,score\nAda,12\nBob,9,extra\n", ','));
        assert_eq!(table.size(), (3, 2));
        assert_eq!(table.header[2].as_ref(), "Colonne 3");
        assert_eq!(table.numeric, vec![false, true, false]);
        assert_eq!(table.cell(1, 2).as_ref(), "extra");
    }

    #[test]
    fn zoom_steps() {
        assert_eq!(zoom_step(1., true), 1.1);
        assert_eq!(zoom_step(1., false), 0.9);
        // Between two steps (a fitted page at 87 %): the nearer one in that direction.
        assert_eq!(zoom_step(0.87, true), 0.9);
        assert_eq!(zoom_step(0.87, false), 0.75);
        assert_eq!(zoom_step(MAX_ZOOM, true), MAX_ZOOM);
        assert_eq!(zoom_step(MIN_ZOOM, false), MIN_ZOOM);
    }

    #[test]
    fn sizes_for_humans() {
        assert_eq!(human_size(512), "512 o");
        assert_eq!(human_size(245_300), "245 ko");
        assert_eq!(human_size(3_400_000), "3,4 Mo");
    }

    #[test]
    fn draws_a_pdf_page() {
        let (renderer, events) = open_pdf(tiny_pdf());
        let Ok(PdfEvent::Opened(pages)) = events.recv_blocking() else { panic!("PDF non ouvert") };
        assert_eq!(pages, vec![(200., 100.)]);
        renderer.requests.send((0, 400)).unwrap();
        let Ok(PdfEvent::Page { index: 0, width: 400, image: Some(image) }) = events.recv_blocking() else {
            panic!("page non dessinée")
        };
        let size = image.size(0);
        assert_eq!((size.width.0, size.height.0), (400, 200));
        // Bottom left, inside the square: black. Top right: white.
        let bytes = image.as_bytes(0).unwrap();
        let at = |x: usize, y: usize| &bytes[(y * 400 + x) * 4..][..3];
        assert_eq!(at(60, 150), [0, 0, 0]);
        assert_eq!(at(380, 20), [255, 255, 255]);
    }

    #[test]
    fn refuses_what_isnt_a_pdf() {
        let (_renderer, events) = open_pdf(b"pas un pdf".to_vec());
        assert!(matches!(events.recv_blocking(), Ok(PdfEvent::Failed(_))));
    }
}
