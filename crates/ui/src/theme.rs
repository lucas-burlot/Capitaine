//! Capitaine's palette, for the interface and the terminals.

use alacritty_terminal::vte::ansi::NamedColor;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

pub fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

pub fn bg() -> Hsla {
    hex(0x0e0f13)
}
pub fn panel() -> Hsla {
    hex(0x15171c)
}
pub fn panel_2() -> Hsla {
    hex(0x1b1e24)
}
pub fn line() -> Hsla {
    hex(0x262a32)
}
pub fn fg() -> Hsla {
    hex(0xd6d8df)
}
pub fn muted() -> Hsla {
    hex(0x9a9fab)
}
pub fn faint() -> Hsla {
    hex(0x7a808e)
}
pub fn accent() -> Hsla {
    hex(0xe2c08d)
}
/// A filled accent button under the mouse.
pub fn accent_hover() -> Hsla {
    hex(0xe9cea4)
}
/// An agent waiting for you (a question, a permission).
pub fn waiting() -> Hsla {
    hex(0xf08a5d)
}
pub fn working() -> Hsla {
    hex(0x61afef)
}
pub fn done() -> Hsla {
    hex(0x98c379)
}
pub fn danger() -> Hsla {
    hex(0xe06c75)
}
/// Errors and destructive actions, as text on a dark background.
pub fn danger_text() -> Hsla {
    hex(0xfca5a5)
}

pub fn terminal_bg() -> Hsla {
    bg()
}
pub fn terminal_cursor() -> Hsla {
    accent()
}
pub fn terminal_selection() -> Hsla {
    hex(0x3a3f4f)
}

const ANSI: [u32; 16] = [
    0x1b1d23, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8ccd4, //
    0x5c6370, 0xf07f88, 0xa9d48a, 0xf0cf8e, 0x7cc0f5, 0xd58ee8, 0x6fcad6, 0xf2f3f5,
];

pub fn ansi(index: usize) -> Hsla {
    hex(ANSI[index % 16])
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

static MONO_FAMILY: std::sync::OnceLock<SharedString> = std::sync::OnceLock::new();

/// The monospace family picked at startup (terminals, code, paths).
pub fn mono_family() -> SharedString {
    MONO_FAMILY.get().cloned().unwrap_or_else(|| "monospace".into())
}

pub fn mono_font(window: &Window) -> Font {
    font(first_installed(window, &MONO_FONTS).unwrap_or_else(|| "monospace".into()))
}

/// Applies the palette to the component library's theme.
pub fn install(window: &mut Window, cx: &mut App) {
    Theme::change(ThemeMode::Dark, Some(window), cx);
    let ui_font = first_installed(window, &UI_FONTS);
    let mono = first_installed(window, &MONO_FONTS);
    let _ = MONO_FAMILY.set(mono.clone().unwrap_or_else(|| "monospace".into()));
    let theme = Theme::global_mut(cx);
    if let Some(ui_font) = ui_font {
        theme.font_family = ui_font;
    }
    if let Some(mono) = mono {
        theme.mono_font_family = mono;
    }
    theme.font_size = px(13.);
    theme.mono_font_size = px(13.);
    theme.radius = px(6.);
    let c = &mut theme.colors;
    c.background = bg();
    c.foreground = fg();
    c.border = line();
    c.muted = panel_2();
    c.muted_foreground = muted();
    c.accent = panel_2();
    c.accent_foreground = fg();
    c.primary = accent();
    c.primary_hover = hex(0xe9cea4);
    c.primary_active = hex(0xd4ad74);
    c.primary_foreground = bg();
    c.popover = panel_2();
    c.popover_foreground = fg();
    c.ring = accent();
    c.selection = hex(0x3a3f4f);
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
    c.scrollbar_thumb = hex(0x2a2e37);
    c.scrollbar_thumb_hover = hex(0x3a3f4f);
    c.danger = danger();
    c.success = done();
    c.window_border = line();
}
