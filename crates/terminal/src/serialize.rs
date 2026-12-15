//! The screen and scrollback as escape sequences, to draw them again after a restart.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use std::fmt::Write as _;

#[derive(PartialEq, Clone, Copy)]
struct Pen {
    fg: Color,
    bg: Color,
    flags: Flags,
}

const STYLE_FLAGS: Flags = Flags::BOLD
    .union(Flags::DIM)
    .union(Flags::ITALIC)
    .union(Flags::UNDERLINE)
    .union(Flags::INVERSE)
    .union(Flags::STRIKEOUT);

fn color_sgr(out: &mut String, color: Color, foreground: bool) {
    let base = if foreground { 30 } else { 40 };
    match color {
        Color::Named(named) => {
            let index = named as usize;
            match index {
                0..=7 => write!(out, ";{}", base + index),
                8..=15 => write!(out, ";{}", base + 60 + index - 8),
                _ => write!(out, ";{}", base + 9),
            }
            .ok();
        }
        Color::Indexed(index) => {
            write!(out, ";{};5;{index}", base + 8).ok();
        }
        Color::Spec(rgb) => {
            write!(out, ";{};2;{};{};{}", base + 8, rgb.r, rgb.g, rgb.b).ok();
        }
    }
}

fn pen_sgr(out: &mut String, pen: Pen) {
    out.push_str("\x1b[0");
    for (flag, code) in [
        (Flags::BOLD, 1),
        (Flags::DIM, 2),
        (Flags::ITALIC, 3),
        (Flags::UNDERLINE, 4),
        (Flags::INVERSE, 7),
        (Flags::STRIKEOUT, 9),
    ] {
        if pen.flags.contains(flag) {
            write!(out, ";{code}").ok();
        }
    }
    if pen.fg != Color::Named(NamedColor::Foreground) {
        color_sgr(out, pen.fg, true);
    }
    if pen.bg != Color::Named(NamedColor::Background) {
        color_sgr(out, pen.bg, false);
    }
    out.push('m');
}

fn is_blank(cell: &Cell) -> bool {
    (cell.c == ' ' || cell.c == '\0')
        && cell.bg == Color::Named(NamedColor::Background)
        && !cell.flags.intersects(Flags::INVERSE | Flags::UNDERLINE)
}

/// The last `max_lines` lines (scrollback then screen). None while a full-screen program (vim,
/// less…) has the alternate screen: what it shows belongs to a program that won't be running.
pub fn serialize<T>(term: &Term<T>, max_lines: usize) -> Option<String> {
    if term.mode().contains(alacritty_terminal::term::TermMode::ALT_SCREEN) {
        return None;
    }
    let grid = term.grid();
    let top = -(grid.history_size() as i32);
    let mut bottom = grid.screen_lines() as i32 - 1;
    let cols = grid.columns();
    // Blank lines under the prompt aren't worth keeping.
    while bottom > top && (0..cols).all(|c| is_blank(&grid[Line(bottom)][Column(c)])) {
        bottom -= 1;
    }
    let first = (bottom - max_lines as i32 + 1).max(top);

    let default_pen = Pen {
        fg: Color::Named(NamedColor::Foreground),
        bg: Color::Named(NamedColor::Background),
        flags: Flags::empty(),
    };
    let mut out = String::new();
    let mut pen = default_pen;
    for line in first..=bottom {
        let row = &grid[Line(line)];
        let mut end = cols;
        while end > 0 && is_blank(&row[Column(end - 1)]) {
            end -= 1;
        }
        for col in 0..end {
            let cell = &row[Column(col)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let next = Pen { fg: cell.fg, bg: cell.bg, flags: cell.flags & STYLE_FLAGS };
            if next != pen {
                pen_sgr(&mut out, next);
                pen = next;
            }
            out.push(if cell.c == '\0' { ' ' } else { cell.c });
            if let Some(extra) = cell.zerowidth() {
                out.extend(extra);
            }
        }
        let wrapped = cols > 0 && row[Column(cols - 1)].flags.contains(Flags::WRAPLINE) && end == cols;
        if line != bottom && !wrapped {
            if pen != default_pen {
                out.push_str("\x1b[0m");
                pen = default_pen;
            }
            out.push_str("\r\n");
        }
    }
    out.push_str("\x1b[0m");
    Some(out)
}

/// The last `max_lines` lines (scrollback then screen) as plain text, wrapped lines joined: what
/// the terminal shows, to hand Claude. A full-screen program's screen is read too.
pub fn plain_text<T>(term: &Term<T>, max_lines: usize) -> String {
    let grid = term.grid();
    let top = -(grid.history_size() as i32);
    let mut bottom = grid.screen_lines() as i32 - 1;
    let cols = grid.columns();
    while bottom > top && (0..cols).all(|c| is_blank(&grid[Line(bottom)][Column(c)])) {
        bottom -= 1;
    }
    let first = (bottom - max_lines as i32 + 1).max(top);
    let mut out = String::new();
    for line in first..=bottom {
        let row = &grid[Line(line)];
        let mut text = String::new();
        for col in 0..cols {
            let cell = &row[Column(col)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            text.push(if cell.c == '\0' { ' ' } else { cell.c });
            if let Some(extra) = cell.zerowidth() {
                text.extend(extra);
            }
        }
        let wrapped = cols > 0 && row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);
        if wrapped {
            out.push_str(&text);
        } else {
            out.push_str(text.trim_end());
            out.push('\n');
        }
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;

    #[test]
    fn round_trips_colored_text() {
        let mut term = Term::new(Config::default(), &TermSize::new(20, 5), VoidListener);
        let mut processor: Processor = Processor::new();
        processor.advance(&mut term, b"plain\r\n\x1b[1;31mred\x1b[0m end\r\n");
        let text = serialize(&term, 100).unwrap();
        assert_eq!(text, "plain\r\n\x1b[0;1;31mred\x1b[0m end\x1b[0m");

        let mut copy = Term::new(Config::default(), &TermSize::new(20, 5), VoidListener);
        processor.advance(&mut copy, text.as_bytes());
        assert_eq!(serialize(&copy, 100).unwrap(), text);
    }

    #[test]
    fn reads_plain_text() {
        let mut term = Term::new(Config::default(), &TermSize::new(10, 5), VoidListener);
        let mut processor: Processor = Processor::new();
        processor.advance(&mut term, b"$ ls\r\n\x1b[34msrc\x1b[0m   Cargo.toml\r\n$ ");
        assert_eq!(plain_text(&term, 100), "$ ls\nsrc   Cargo.toml\n$");
        assert_eq!(plain_text(&term, 1), "$");
    }
}
