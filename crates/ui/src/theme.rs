//! Capitaine's themes: the palette of the interface and the terminals, switched while the app runs.

use alacritty_terminal::vte::ansi::NamedColor;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

/// One of the app's themes: the interface's colors and the terminals' 16 ANSI colors.
pub struct Palette {
    /// Kept in `ui.json`.
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub dark: bool,
    bg: u32,
    panel: u32,
    panel_2: u32,
    line: u32,
    fg: u32,
    muted: u32,
    faint: u32,
    accent: u32,
    accent_hover: u32,
    accent_active: u32,
    waiting: u32,
    working: u32,
    done: u32,
    danger: u32,
    danger_text: u32,
    warning: u32,
    added_text: u32,
    removed_text: u32,
    selection: u32,
    scrollbar_thumb: u32,
    ansi: [u32; 16],
}

impl Palette {
    /// A few of its colors, for a preview: background, panel, line, text, accent, then four ANSI colors.
    pub fn swatch(&self) -> [Hsla; 9] {
        [
            hex(self.bg),
            hex(self.panel),
            hex(self.line),
            hex(self.fg),
            hex(self.accent),
            hex(self.ansi[1]),
            hex(self.ansi[2]),
            hex(self.ansi[3]),
            hex(self.ansi[4]),
        ]
    }
}

pub const THEMES: [Palette; 4] = [
    Palette {
        id: "capitaine",
        name: "Capitaine",
        description: "Sombre, accent doré",
        dark: true,
        bg: 0x0e0f13,
        panel: 0x15171c,
        panel_2: 0x1b1e24,
        line: 0x262a32,
        fg: 0xd6d8df,
        muted: 0x9a9fab,
        faint: 0x7a808e,
        accent: 0xe2c08d,
        accent_hover: 0xe9cea4,
        accent_active: 0xd4ad74,
        waiting: 0xf08a5d,
        working: 0x61afef,
        done: 0x98c379,
        danger: 0xe06c75,
        danger_text: 0xfca5a5,
        warning: 0xe5c07b,
        added_text: 0xbfe3a8,
        removed_text: 0xf5b3b9,
        selection: 0x3a3f4f,
        scrollbar_thumb: 0x2a2e37,
        ansi: [
            0x1b1d23, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8ccd4, //
            0x5c6370, 0xf07f88, 0xa9d48a, 0xf0cf8e, 0x7cc0f5, 0xd58ee8, 0x6fcad6, 0xf2f3f5,
        ],
    },
    Palette {
        id: "abysses",
        name: "Abysses",
        description: "Bleu nuit, accent cyan",
        dark: true,
        bg: 0x0b1220,
        panel: 0x101a2b,
        panel_2: 0x16223a,
        line: 0x22304a,
        fg: 0xd5deec,
        muted: 0x93a1b8,
        faint: 0x74829a,
        accent: 0x5ccfe6,
        accent_hover: 0x7dd9ec,
        accent_active: 0x45b8cf,
        waiting: 0xf2a25c,
        working: 0x7aa2f7,
        done: 0x8bd5a0,
        danger: 0xf07178,
        danger_text: 0xffb3b8,
        warning: 0xf2cd7a,
        added_text: 0xb8e6c4,
        removed_text: 0xffbfc4,
        selection: 0x26395a,
        scrollbar_thumb: 0x22304a,
        ansi: [
            0x16223a, 0xf07178, 0x8bd5a0, 0xf2cd7a, 0x7aa2f7, 0xc099ff, 0x5ccfe6, 0xc8d3e5, //
            0x4b5a75, 0xff8a91, 0xa3e6b6, 0xffdc93, 0x95b8ff, 0xd2b3ff, 0x7fdcef, 0xeef3fa,
        ],
    },
    Palette {
        id: "graphite",
        name: "Graphite",
        description: "Gris neutre, accent lavande",
        dark: true,
        bg: 0x111111,
        panel: 0x171717,
        panel_2: 0x1f1f1f,
        line: 0x2b2b2b,
        fg: 0xe0e0e0,
        muted: 0xa0a0a0,
        faint: 0x7f7f7f,
        accent: 0xb4a7f5,
        accent_hover: 0xc7bdf8,
        accent_active: 0x9d8ef0,
        waiting: 0xf0905d,
        working: 0x6cb6ff,
        done: 0x8fcf8a,
        danger: 0xf2727f,
        danger_text: 0xfcb0b8,
        warning: 0xe8c46a,
        added_text: 0xc0e6bc,
        removed_text: 0xf9b9c0,
        selection: 0x3a3654,
        scrollbar_thumb: 0x2e2e2e,
        ansi: [
            0x1f1f1f, 0xf2727f, 0x8fcf8a, 0xe8c46a, 0x6cb6ff, 0xc49cf0, 0x62c6c6, 0xcfcfcf, //
            0x666666, 0xff8a96, 0xa6e0a1, 0xf5d68a, 0x8dc6ff, 0xd5b5f5, 0x80d8d8, 0xf5f5f5,
        ],
    },
    Palette {
        id: "clair",
        name: "Clair",
        description: "Papier chaud, accent ambre",
        dark: false,
        bg: 0xfbfaf7,
        panel: 0xf3f1ec,
        panel_2: 0xe9e6df,
        line: 0xdcd8cf,
        fg: 0x24262b,
        muted: 0x5c6069,
        faint: 0x7b7f88,
        accent: 0x93641a,
        accent_hover: 0x7f5616,
        accent_active: 0x6e4a12,
        waiting: 0xc2501c,
        working: 0x2f6fbf,
        done: 0x3b8236,
        danger: 0xc93c4a,
        danger_text: 0xb42a38,
        warning: 0x936600,
        added_text: 0x2f6d2b,
        removed_text: 0xa8283a,
        selection: 0xe6d9bf,
        scrollbar_thumb: 0xd3cfc5,
        ansi: [
            0x24262b, 0xc0392b, 0x3b8236, 0x936600, 0x2f6fbf, 0x8e44ad, 0x17807f, 0x8e939b, //
            0x6b7078, 0xd9534f, 0x4a9a45, 0xb07d10, 0x3f86d6, 0xa25ac4, 0x1f9a9a, 0xb4b9c0,
        ],
    },
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The theme in use.
pub fn current() -> &'static Palette {
    &THEMES[CURRENT.load(Ordering::Relaxed)]
}

/// Makes `id` the theme in use (the first one when unknown); [`apply`] then repaints with it.
pub fn select(id: &str) {
    CURRENT.store(THEMES.iter().position(|t| t.id == id).unwrap_or(0), Ordering::Relaxed);
}

/// Switches to the theme `id`, every window repainted with it.
pub fn set(id: &str, cx: &mut App) {
    select(id);
    apply(cx);
}

pub fn bg() -> Hsla {
    hex(current().bg)
}
pub fn panel() -> Hsla {
    hex(current().panel)
}
pub fn panel_2() -> Hsla {
    hex(current().panel_2)
}
pub fn line() -> Hsla {
    hex(current().line)
}
pub fn fg() -> Hsla {
    hex(current().fg)
}
pub fn muted() -> Hsla {
    hex(current().muted)
}
pub fn faint() -> Hsla {
    hex(current().faint)
}
pub fn accent() -> Hsla {
    hex(current().accent)
}
/// A filled accent button under the mouse.
pub fn accent_hover() -> Hsla {
    hex(current().accent_hover)
}
/// An agent waiting for you (a question, a permission).
pub fn waiting() -> Hsla {
    hex(current().waiting)
}
pub fn working() -> Hsla {
    hex(current().working)
}
pub fn done() -> Hsla {
    hex(current().done)
}
pub fn danger() -> Hsla {
    hex(current().danger)
}
/// Errors and destructive actions, as text on the background.
pub fn danger_text() -> Hsla {
    hex(current().danger_text)
}
/// Warnings, and files modified in git.
pub fn warning() -> Hsla {
    hex(current().warning)
}
/// An added line of a diff, as text on its tinted background.
pub fn added_text() -> Hsla {
    hex(current().added_text)
}
/// A removed line of a diff, as text on its tinted background.
pub fn removed_text() -> Hsla {
    hex(current().removed_text)
}

pub fn terminal_bg() -> Hsla {
    bg()
}
pub fn terminal_cursor() -> Hsla {
    accent()
}
pub fn terminal_selection() -> Hsla {
    hex(current().selection)
}

pub fn ansi(index: usize) -> Hsla {
    hex(current().ansi[index % 16])
}

/// The 256-color palette: 16 theme colors, the 6×6×6 cube, then 24 grays.
pub fn indexed(index: u8) -> Hsla {
    match index {
        0..=15 => ansi(index as usize),
        16..=231 => {
            let i = index - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v as u32 };
            hex((level(i / 36) << 16) | (level((i / 6) % 6) << 8) | level(i % 6))
        }
        _ => {
            let v = 8 + 10 * (index as u32 - 232);
            hex((v << 16) | (v << 8) | v)
        }
    }
}

pub fn named(color: NamedColor) -> Hsla {
    let index = color as usize;
    match color {
        NamedColor::Foreground | NamedColor::BrightForeground => fg(),
        NamedColor::Background => bg(),
        NamedColor::Cursor => accent(),
        NamedColor::DimForeground => muted(),
        _ if index < 16 => ansi(index),
        // Dim black…white.
        _ => {
            let mut c = ansi(index.saturating_sub(NamedColor::DimBlack as usize));
            c.a = 0.7;
            c
        }
    }
}

const MONO_FONTS: [&str; 7] =
    ["JetBrains Mono", "Cascadia Code", "SF Mono", "Menlo", "Consolas", "DejaVu Sans Mono", "Ubuntu Mono"];
const UI_FONTS: [&str; 6] = ["Inter", "SF Pro Text", "Segoe UI", "Ubuntu Sans", "Ubuntu", "Cantarell"];

fn first_installed(window: &Window, candidates: &[&str]) -> Option<SharedString> {
    let installed = window.text_system().all_font_names();
    candidates.iter().find(|c| installed.iter().any(|f| f == *c)).map(|c| SharedString::from(*c))
}

/// The interface and monospace families found at startup, None when none of the candidates is installed.
static FONTS: OnceLock<(Option<SharedString>, Option<SharedString>)> = OnceLock::new();

/// The monospace family picked at startup (terminals, code, paths).
pub fn mono_family() -> SharedString {
    FONTS.get().and_then(|(_, mono)| mono.clone()).unwrap_or_else(|| "monospace".into())
}

pub fn mono_font(window: &Window) -> Font {
    font(first_installed(window, &MONO_FONTS).unwrap_or_else(|| "monospace".into()))
}

/// Picks the fonts and applies the theme in use (see [`select`]) to the component library.
pub fn install(window: &mut Window, cx: &mut App) {
    FONTS.get_or_init(|| (first_installed(window, &UI_FONTS), first_installed(window, &MONO_FONTS)));
    apply(cx);
}

/// Applies the theme in use to the component library, and repaints every window.
pub fn apply(cx: &mut App) {
    let p = current();
    // Loads the library's own light or dark theme first: its syntax colors, among others.
    Theme::change(if p.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    let (ui_font, mono) = FONTS.get().cloned().unwrap_or_default();
    Theme::update(cx, |theme| {
        if let Some(ui_font) = ui_font {
            theme.font_family = ui_font;
        }
        if let Some(mono) = mono {
            theme.mono_font_family = mono;
        }
        theme.font_size = px(13.);
        theme.mono_font_size = px(13.);
        theme.radius = px(6.);
        // The code editor keeps the library's syntax colors, on the theme's background.
        let mut highlight = (*theme.highlight_theme).clone();
        highlight.style.editor_background = Some(bg());
        highlight.style.editor_active_line = Some(panel());
        highlight.style.editor_line_number = Some(faint());
        highlight.style.editor_active_line_number = Some(fg());
        theme.highlight_theme = std::sync::Arc::new(highlight);
        let c = &mut theme.colors;
        c.background = bg();
        c.foreground = fg();
        c.border = line();
        c.muted = panel_2();
        c.muted_foreground = muted();
        c.accent = panel_2();
        c.accent_foreground = fg();
        c.primary = accent();
        c.primary_hover = accent_hover();
        c.primary_active = hex(p.accent_active);
        c.primary_foreground = bg();
        c.popover = panel_2();
        c.popover_foreground = fg();
        c.ring = accent();
        c.selection = terminal_selection();
        c.sidebar = panel();
        c.sidebar_foreground = fg();
        c.sidebar_border = line();
        c.sidebar_accent = panel_2();
        c.sidebar_accent_foreground = fg();
        c.sidebar_primary = accent();
        c.sidebar_primary_foreground = bg();
        c.title_bar = panel();
        c.title_bar_border = line();
        c.tab_bar = panel();
        c.tab = panel();
        c.tab_active = bg();
        c.tab_foreground = muted();
        c.tab_active_foreground = fg();
        c.input = line();
        c.list = panel();
        c.list_hover = panel_2();
        c.list_active = panel_2();
        c.scrollbar = gpui_kit::transparent_black();
        c.scrollbar_thumb = hex(p.scrollbar_thumb);
        c.scrollbar_thumb_hover = terminal_selection();
        c.danger = danger();
        c.success = done();
        c.window_border = line();
    });
}

#[cfg(test)]
mod tests {
    use super::{THEMES, current, select};

    #[test]
    fn theme_ids_are_unique() {
        for (i, theme) in THEMES.iter().enumerate() {
            assert!(THEMES.iter().skip(i + 1).all(|t| t.id != theme.id), "{} en double", theme.id);
        }
    }

    #[test]
    fn unknown_theme_falls_back_to_the_first() {
        select("clair");
        assert_eq!(current().id, "clair");
        select("n'existe pas");
        assert_eq!(current().id, THEMES[0].id);
    }
}
