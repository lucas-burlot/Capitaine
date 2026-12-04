//! Links in the terminal: web addresses printed by programs, and OSC 8 hyperlinks. Hovered, they
//! are underlined; clicked, they open in the browser. An address wrapped over several rows is one
//! link.

use std::ops::Range;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;

/// A link under the mouse: its address and the cells it covers, row by row (line, columns).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    pub cells: Vec<(Line, Range<usize>)>,
}

const SCHEMES: [&str; 3] = ["https://", "http://", "file://"];

/// Byte ranges of the web addresses in `text`.
pub fn find_urls(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while from < text.len() {
        let next = SCHEMES
            .iter()
            .filter_map(|s| text[from..].find(s).map(|at| (from + at, s.len())))
            .min_by_key(|(at, _)| *at);
        let Some((start, scheme_len)) = next else { break };
        let rest = &text[start..];
        let mut end = start
            + rest
                .find(|c: char| c.is_whitespace() || "\"'<>`{}|\\^".contains(c) || c.is_control())
                .unwrap_or(rest.len());
        // Punctuation closing a sentence isn't part of the address, nor an unbalanced bracket.
        loop {
            let url = &text[start..end];
            let Some(last) = url.chars().last() else { break };
            let unbalanced =
                |open: char, close: char| last == close && url.matches(close).count() > url.matches(open).count();
            if ".,;:!?".contains(last) || unbalanced('(', ')') || unbalanced('[', ']') {
                end -= last.len_utf8();
            } else {
                break;
            }
        }
        if end > start + scheme_len {
            found.push(start..end);
        }
        from = end.max(start + scheme_len);
    }
    found
}

/// The link at a cell: an OSC 8 hyperlink, or an address in the text of its (wrapped) line.
pub fn link_at<T>(term: &Term<T>, point: Point) -> Option<Link> {
    let grid = term.grid();
    let columns = term.columns();
    if point.line < term.topmost_line() || point.line > term.bottommost_line() || point.column.0 >= columns {
        return None;
    }
    let cell = &grid[point];
    if let Some(hyperlink) = cell.hyperlink() {
        let same =
            |col: usize| grid[Line(point.line.0)][Column(col)].hyperlink().is_some_and(|h| h.id() == hyperlink.id());
        let mut from = point.column.0;
        while from > 0 && same(from - 1) {
            from -= 1;
        }
        let mut to = point.column.0 + 1;
        while to < columns && same(to) {
            to += 1;
        }
        return Some(Link { url: hyperlink.uri().to_string(), cells: vec![(point.line, from..to)] });
    }

    // The whole logical line: rows joined while the one above wrapped into the next.
    let wraps = |line: Line| grid[line][Column(columns - 1)].flags.contains(Flags::WRAPLINE);
    let mut first = point.line;
    while first > term.topmost_line() && wraps(first - 1) {
        first -= 1;
    }
    let mut last = point.line;
    while last < term.bottommost_line() && wraps(last) {
        last += 1;
    }
    let mut text = String::new();
    // Where each byte of `text` comes from.
    let mut origin: Vec<(Line, usize)> = Vec::new();
    let mut line = first;
    loop {
        for col in 0..columns {
            let c = &grid[line][Column(col)];
            if c.flags.contains(Flags::WIDE_CHAR_SPACER) || c.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let ch = if c.c == '\0' { ' ' } else { c.c };
            for _ in 0..ch.len_utf8() {
                origin.push((line, col));
            }
            text.push(ch);
        }
        if line == last {
            break;
        }
        line += 1;
    }
    let at = origin.iter().position(|(l, c)| *l == point.line && *c == point.column.0)?;
    let range = find_urls(&text).into_iter().find(|r| r.contains(&at))?;
    let mut cells: Vec<(Line, Range<usize>)> = Vec::new();
    for (l, c) in &origin[range.clone()] {
        match cells.last_mut() {
            Some((row, cols)) if row == l => cols.end = c + 1,
            _ => cells.push((*l, *c..c + 1)),
        }
    }
    Some(Link { url: text[range].to_string(), cells })
}

#[cfg(test)]
mod tests {
    use super::{find_urls, link_at};
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::{Column, Line, Point};
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::term::{Config, Term};
    use alacritty_terminal::vte::ansi::Processor;

    fn term(cols: usize, text: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(cols, 5), VoidListener);
        let mut processor: Processor = Processor::new();
        processor.advance(&mut term, text.as_bytes());
        term
    }

    #[test]
    fn finds_links_on_the_grid() {
        // 20 columns: the address wraps onto the second row.
        let term = term(20, "voir https://example.com/une/page ici");
        let on_second_row = link_at(&term, Point::new(Line(1), Column(2))).expect("lien");
        assert_eq!(on_second_row.url, "https://example.com/une/page");
        assert_eq!(on_second_row.cells, vec![(Line(0), 5..20), (Line(1), 0..13)]);
        assert!(link_at(&term, Point::new(Line(0), Column(1))).is_none());
        // OSC 8: the link's text isn't an address.
        let term = term_with_osc8();
        let link = link_at(&term, Point::new(Line(0), Column(3))).expect("hyperlien");
        assert_eq!((link.url.as_str(), link.cells.clone()), ("https://capitaine.dev", vec![(Line(0), 0..8)]));
    }

    fn term_with_osc8() -> Term<VoidListener> {
        term(40, "\x1b]8;;https://capitaine.dev\x1b\\Docs ici\x1b]8;;\x1b\\ fin")
    }

    fn urls(text: &str) -> Vec<&str> {
        find_urls(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn finds_addresses() {
        assert_eq!(urls("Voir https://example.com/a?b=1."), vec!["https://example.com/a?b=1"]);
        assert_eq!(urls("(http://x.io/page) et http://y.io"), vec!["http://x.io/page", "http://y.io"]);
        assert_eq!(
            urls("https://fr.wikipedia.org/wiki/Rust_(langage)"),
            vec!["https://fr.wikipedia.org/wiki/Rust_(langage)"]
        );
        assert_eq!(urls("rien ici, https:// non plus"), Vec::<&str>::new());
        assert_eq!(urls("<https://a.b/c>"), vec!["https://a.b/c"]);
    }
}
