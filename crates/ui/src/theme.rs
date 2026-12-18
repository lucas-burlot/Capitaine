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
    /// Under the mouse, in lists and bars.
    panel_2: u32,
    /// Cards and popovers, a step above the background.
    surface: u32,
    /// Raised items: the user's messages, chips, segmented controls.
    raised: u32,
    line: u32,
    /// Borders of cards that stand out (popovers, the composer).
    line_strong: u32,
    /// Borders of outlined buttons.
    control: u32,
    /// Behind code, diffs and commands.
    code_bg: u32,
    fg: u32,
    muted: u32,
    faint: u32,
    accent: u32,
    accent_hover: u32,
    accent_active: u32,
    /// Text on a filled accent.
    on_accent: u32,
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
        description: "Nuit marine, accent laiton",
        dark: true,
        bg: 0x0a0e16,
        panel: 0x0c111a,
        panel_2: 0x18202e,
        surface: 0x0f141e,
        raised: 0x161d2b,
        line: 0x1e2636,
        line_strong: 0x2a3447,
        control: 0x3a465c,
        code_bg: 0x070a11,
        fg: 0xe8ecf4,
        muted: 0xa6b0c4,
        faint: 0x7c879d,
        accent: 0xe7bd76,
        accent_hover: 0xedc98c,
        accent_active: 0xcfa55d,
        on_accent: 0x1b1407,
        waiting: 0xff9668,
        working: 0x78b6ff,
        done: 0x7fd4a3,
        danger: 0xf58694,
        danger_text: 0xf9aab4,
        warning: 0xe9c47e,
        added_text: 0xb4ead0,
        removed_text: 0xf9bcc4,
        selection: 0x2a3a57,
        scrollbar_thumb: 0x232d40,
        ansi: [
            0x161d2b, 0xf58694, 0x7fd4a3, 0xe7bd76, 0x78b6ff, 0xc9a0f5, 0x6fd0d6, 0xc9d1e0, //
            0x5d6880, 0xff9aa6, 0x9be3bb, 0xf0cd90, 0x97c7ff, 0xd8b6f8, 0x8adde2, 0xf2f5fa,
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
        surface: 0x0e1726,
        raised: 0x1a2740,
        line: 0x22304a,
        line_strong: 0x2c3c5a,
        control: 0x3a4c6c,
        code_bg: 0x08101c,
        fg: 0xd5deec,
        muted: 0x93a1b8,
        faint: 0x74829a,
        accent: 0x5ccfe6,
        accent_hover: 0x7dd9ec,
        accent_active: 0x45b8cf,
        on_accent: 0x062029,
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
        surface: 0x141414,
        raised: 0x222222,
        line: 0x2b2b2b,
        line_strong: 0x363636,
        control: 0x454545,
        code_bg: 0x0c0c0c,
        fg: 0xe0e0e0,
        muted: 0xa0a0a0,
        faint: 0x7f7f7f,
        accent: 0xb4a7f5,
        accent_hover: 0xc7bdf8,
        accent_active: 0x9d8ef0,
        on_accent: 0x1a1433,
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
        surface: 0xffffff,
        raised: 0xefece6,
        line: 0xdcd8cf,
        line_strong: 0xcdc8bd,
        control: 0xbdb7aa,
        code_bg: 0xf6f4ef,
        fg: 0x24262b,
        muted: 0x5c6069,
        faint: 0x7b7f88,
        accent: 0x93641a,
        accent_hover: 0x7f5616,
        accent_active: 0x6e4a12,
        on_accent: 0xffffff,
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
/// Cards and popovers.
pub fn surface() -> Hsla {
    hex(current().surface)
}
/// The user's messages, chips, the selected segment of a switch.
pub fn raised() -> Hsla {
    hex(current().raised)
}
pub fn line() -> Hsla {
    hex(current().line)
}
/// Borders that stand out: popovers, the composer, dialogs.
pub fn line_strong() -> Hsla {
    hex(current().line_strong)
}
/// Borders of outlined buttons.
pub fn control() -> Hsla {
    hex(current().control)
}
/// Behind code, diffs and commands.
pub fn code_bg() -> Hsla {
    hex(current().code_bg)
}
/// Text and icons on a filled accent.
pub fn on_accent() -> Hsla {
    hex(current().on_accent)
}

/// `color` laid over the background at `amount` (0 to 1), opaque: tinted cards and their borders.
pub fn tint(color: Hsla, amount: f32) -> Hsla {
    let (a, b) = (Rgba::from(bg()), Rgba::from(color));
    let t = amount.clamp(0., 1.);
    Rgba { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: 1. }.into()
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

// Not Geist Mono: its contextual alternates join hyphens across spaces (`-- --`), wrong for commands.
const MONO_FONTS: [&str; 7] =
    ["JetBrains Mono", "Cascadia Code", "SF Mono", "Menlo", "Consolas", "DejaVu Sans Mono", "Ubuntu Mono"];
const UI_FONTS: [&str; 7] = ["Geist", "Inter", "SF Pro Text", "Segoe UI", "Ubuntu Sans", "Ubuntu", "Cantarell"];

/// Geist (SIL Open Font License, assets/fonts/OFL.txt), bundled so the interface looks the same
/// everywhere.
const BUNDLED_FONTS: [&[u8]; 3] = [
    include_bytes!("../../../assets/fonts/Geist-Regular.ttf"),
    include_bytes!("../../../assets/fonts/Geist-Medium.ttf"),
    include_bytes!("../../../assets/fonts/Geist-SemiBold.ttf"),
];

fn first_installed(window: &Window, candidates: &[&str]) -> Option<SharedString> {
    let installed = window.text_system().all_font_names();
    candidates.iter().find(|c| installed.iter().any(|f| f == *c)).map(|c| SharedString::from(*c))
}

/// The interface and monospace families found at startup, None when none of the candidates is installed.
static FONTS: OnceLock<(Option<SharedString>, Option<SharedString>)> = OnceLock::new();

/// The interface family picked at startup (Geist when it loaded).
pub fn current_ui_family() -> SharedString {
    FONTS.get().and_then(|(ui, _)| ui.clone()).unwrap_or_else(|| "sans-serif".into())
}

/// The monospace family picked at startup (terminals, code, paths).
pub fn mono_family() -> SharedString {
    FONTS.get().and_then(|(_, mono)| mono.clone()).unwrap_or_else(|| "monospace".into())
}

pub fn mono_font(window: &Window) -> Font {
    font(first_installed(window, &MONO_FONTS).unwrap_or_else(|| "monospace".into()))
}

/// Picks the fonts and applies the theme in use (see [`select`]) to the component library.
pub fn install(window: &mut Window, cx: &mut App) {
    if FONTS.get().is_none() {
        let fonts = BUNDLED_FONTS.iter().map(|f| std::borrow::Cow::Borrowed(*f)).collect();
        if let Err(error) = window.text_system().add_fonts(fonts) {
            eprintln!("Polices Geist non chargées : {error:#}");
        }
    }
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
        theme.font_size = px(13.5);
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
        c.primary_foreground = on_accent();
        c.popover = surface();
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
        c.table = bg();
        c.table_even = panel();
        c.table_head = panel();
        c.table_head_foreground = muted();
        c.table_hover = panel_2();
        c.table_row_border = line();
        c.table_active = accent().opacity(0.12);
        c.table_active_border = accent();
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
