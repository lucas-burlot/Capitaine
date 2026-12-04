//! Fuzzy file search over project-relative paths: the query's characters must appear in order
//! (`fexp` finds `FileExplorer.tsx`). Matches in the file name beat matches spread over folders,
//! and word starts, runs of consecutive characters and short paths rank higher.

use std::ops::Range;

#[derive(Clone)]
pub struct FileMatch {
    /// Project-relative, `/`-separated.
    pub path: String,
    pub score: f64,
    /// Indexes, in characters, of the matched characters of `path`, for highlighting.
    pub positions: Vec<usize>,
}

impl FileMatch {
    /// Where the file name starts in `path`, in characters.
    pub fn name_start(&self) -> usize {
        self.path.chars().collect::<Vec<_>>().iter().rposition(|c| *c == '/').map_or(0, |i| i + 1)
    }
}

/// The best `limit` matches of `query` among `paths`, best first.
pub fn search_files(query: &str, paths: &[String], limit: usize) -> Vec<FileMatch> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).map(lower).collect();
    if q.is_empty() {
        return Vec::new();
    }
    let mut matches: Vec<FileMatch> = paths.iter().filter_map(|path| match_path(&q, path)).collect();
    matches.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.path.chars().count().cmp(&b.path.chars().count()))
            .then_with(|| a.path.cmp(&b.path))
    });
    matches.truncate(limit);
    matches
}

/// One character lowercased, keeping one character per character so positions stay aligned.
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn match_path(q: &[char], path: &str) -> Option<FileMatch> {
    let chars: Vec<char> = path.chars().collect();
    let lowered: Vec<char> = chars.iter().copied().map(lower).collect();
    let name_start = lowered.iter().rposition(|c| *c == '/').map_or(0, |i| i + 1);
    // The file name alone first: that's almost always what is being typed.
    let in_name = tightest_match(q, &lowered, name_start);
    let positions = in_name.clone().or_else(|| tightest_match(q, &lowered, 0))?;
    let mut score = score_positions(&chars, &positions, name_start);
    let name = &lowered[name_start..];
    if in_name.is_some() {
        score += 100.;
        if contains(name, q) {
            score += 50.;
        }
        if name.starts_with(q) {
            score += 30.;
        }
        let stem = name.iter().rposition(|c| *c == '.').filter(|dot| *dot > 0).map(|dot| &name[..dot]);
        if name == q || stem == Some(q) {
            score += 100.;
        }
    } else if contains(&lowered, q) {
        score += 40.;
    }
    Some(FileMatch { path: path.to_string(), score: score - chars.len() as f64 * 0.05, positions })
}

fn contains(text: &[char], q: &[char]) -> bool {
    text.windows(q.len()).any(|w| w == q)
}

/// Positions of `q` in `text` from `from`, as compact as a forward then backward scan finds them.
fn tightest_match(q: &[char], text: &[char], from: usize) -> Option<Vec<usize>> {
    let mut i = from;
    for c in q {
        i += text.get(i..)?.iter().position(|t| t == c)? + 1;
    }
    // Walk back from where the last character matched to find the latest possible start.
    let mut end = i; // exclusive
    let mut start = i;
    for c in q.iter().rev() {
        start = text[..end].iter().rposition(|t| t == c)?;
        end = start;
    }
    let mut positions = Vec::with_capacity(q.len());
    let mut j = start;
    for c in q {
        j += text[j..].iter().position(|t| t == c)?;
        positions.push(j);
        j += 1;
    }
    Some(positions)
}

fn score_positions(path: &[char], positions: &[usize], name_start: usize) -> f64 {
    let mut score = 0.;
    for (k, &p) in positions.iter().enumerate() {
        score += 1.;
        if k > 0 && p == positions[k - 1] + 1 {
            score += 5.;
        }
        let before = if p > 0 { path[p - 1] } else { '/' };
        if "/-_. ".contains(before) {
            score += 8.;
        } else if path[p].is_uppercase() && !before.is_uppercase() {
            score += 6.;
        }
        if p == name_start {
            score += 10.;
        }
    }
    // Characters scattered far apart are a weak match.
    let spread = positions.last().zip(positions.first()).map_or(0, |(last, first)| last - first);
    score - spread as f64 * 0.3
}

/// Byte ranges, in the `char_len` characters of `text` that start at character `offset` of the
/// matched path, of the matched characters: consecutive ones merged.
pub fn marked_ranges(text: &str, offset: usize, positions: &[usize]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (i, (byte, c)) in text.char_indices().enumerate() {
        if !positions.contains(&(offset + i)) {
            continue;
        }
        let end = byte + c.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == byte => last.end = end,
            _ => ranges.push(byte..end),
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| p.to_string()).collect()
    }

    fn found(query: &str, list: &[&str]) -> Vec<String> {
        search_files(query, &paths(list), 10).into_iter().map(|m| m.path).collect()
    }

    #[test]
    fn finds_initials_in_order() {
        let m = search_files("fexp", &paths(&["src/files/FileExplorer.tsx", "src/main.rs"]), 10);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].path, "src/files/FileExplorer.tsx");
        // F and e of "File", x and p of "Explorer": all in the file name.
        assert_eq!(m[0].positions, vec![10, 13, 15, 16]);
    }

    #[test]
    fn the_file_name_beats_the_folders() {
        assert_eq!(
            found("lib", &["crates/libgit/src/main.rs", "crates/files/src/lib.rs"])[0],
            "crates/files/src/lib.rs"
        );
    }

    #[test]
    fn an_exact_name_comes_first() {
        let order = found("view", &["crates/chat/src/view/composer.rs", "src/preview.rs", "crates/git/src/view.rs"]);
        assert_eq!(order[0], "crates/git/src/view.rs");
    }

    #[test]
    fn ignores_case_and_spaces() {
        assert_eq!(found("READ me", &["docs/README.md"]), vec!["docs/README.md"]);
        assert!(found("xyz", &["docs/README.md"]).is_empty());
        assert!(found("  ", &["docs/README.md"]).is_empty());
    }

    #[test]
    fn handles_accents() {
        let m = search_files("été", &paths(&["notes/Été.md"]), 10);
        assert_eq!(m[0].positions, vec![6, 7, 8]);
        assert_eq!(marked_ranges("Été.md", 6, &m[0].positions), vec![0..5]);
    }

    #[test]
    fn marks_runs_of_matched_characters() {
        assert_eq!(marked_ranges("abcdef", 10, &[10, 11, 14]), vec![0..2, 4..5]);
        assert!(marked_ranges("abc", 0, &[7]).is_empty());
    }
}
