//! Links in Claude's answers: web links open in the browser; file paths in `code` and links to
//! files open in the editor, at the line they name (`src/a.rs:12`, `a.rs:12:5`, `a.rs#L3`).
//!
//! The Markdown is rewritten before it's drawn: an inline code span naming a file that exists
//! becomes a link to `capitaine-file:<absolute path>#L<line>:<column>`, which the click handler
//! hands to the workspace.

use std::path::{Component, Path, PathBuf};

pub const SCHEME: &str = "capitaine-file:";

/// A file and the (1-based) line and column a link points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTarget {
    pub path: PathBuf,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

fn looks_like_path(text: &str) -> bool {
    let t = text.trim();
    t.len() > 2
        && t.len() < 300
        && t.chars().all(|c| c.is_alphanumeric() || "_@.~/\\:+-#".contains(c))
        && t.contains(['.', '/', '\\'])
        && !t.chars().all(|c| c == '.')
}

/// Splits `a.rs:12:5` or `a.rs#L3` into the path and its position.
fn split_position(raw: &str) -> (&str, Option<u32>, Option<u32>) {
    if let Some((path, anchor)) = raw.rsplit_once("#L") {
        let line = anchor.split(['-', 'L']).next().and_then(|l| l.parse().ok());
        if line.is_some() {
            return (path, line, None);
        }
    }
    let mut parts = raw.rsplitn(3, ':');
    let last = parts.next();
    let middle = parts.next();
    let rest = parts.next();
    match (last.and_then(|l| l.parse::<u32>().ok()), middle, rest) {
        (Some(column), Some(m), Some(path)) if m.parse::<u32>().is_ok() => (path, m.parse().ok(), Some(column)),
        (Some(line), Some(_), _) => {
            let path = &raw[..raw.rfind(':').unwrap_or(raw.len())];
            (path, Some(line), None)
        }
        _ => (raw, None, None),
    }
}

/// Drops `.` and resolves `..`.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Where a path as Claude writes it points, from the chat's folder; None unless it's a file.
pub fn locate(raw: &str, cwd: &Path) -> Option<FileTarget> {
    let (path, line, column) = split_position(raw.trim());
    if path.is_empty() || path.starts_with('~') {
        return None;
    }
    let path = Path::new(path);
    let absolute = normalize(&if path.is_absolute() { path.to_path_buf() } else { cwd.join(path) });
    absolute.is_file().then_some(FileTarget { path: absolute, line, column })
}

/// What a click on `href` opens in the editor; None for web links and the rest.
pub fn file_target(href: &str, cwd: &Path) -> Option<FileTarget> {
    if let Some(rest) = href.strip_prefix(SCHEME) {
        return locate(&percent_decode(rest), cwd);
    }
    // `https:`, `mailto:`… but not `C:\…`.
    let scheme = href
        .split_once(':')
        .map(|(s, _)| s)
        .filter(|s| s.len() > 1 && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)));
    if scheme.is_some() || href.starts_with('#') {
        return None;
    }
    locate(&percent_decode(href), cwd)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(byte) =
                std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' | b'~' | b':' | b'\\' | b'@' | b'+' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn link_for(target: &FileTarget) -> String {
    let mut href = format!("{SCHEME}{}", percent_encode(&target.path.to_string_lossy()));
    if let Some(line) = target.line {
        href.push_str(&format!("#L{line}"));
        if let Some(column) = target.column {
            href.push_str(&format!(":{column}"));
        }
    }
    href
}

/// The Markdown with each inline code span naming a file turned into a link to it. Code blocks,
/// and spans already inside a link, are left alone.
pub fn link_file_paths(markdown: &str, cwd: &Path) -> String {
    if !markdown.contains('`') {
        return markdown.to_string();
    }
    let mut out = String::with_capacity(markdown.len());
    let mut fence: Option<String> = None;
    for line in markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let marker: String = trimmed.chars().take_while(|c| *c == '`' || *c == '~').collect();
        if marker.len() >= 3 && marker.chars().all(|c| c == marker.chars().next().unwrap()) {
            match &fence {
                None => fence = Some(marker),
                Some(open) if marker.starts_with(open.as_str()) && trimmed.trim_end() == marker => fence = None,
                _ => {}
            }
            out.push_str(line);
            continue;
        }
        if fence.is_some() || line.starts_with("    ") || line.starts_with('\t') {
            out.push_str(line);
            continue;
        }
        out.push_str(&link_line(line, cwd));
    }
    out
}

fn link_line(line: &str, cwd: &Path) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find('`') {
        let run = rest[start..].chars().take_while(|c| *c == '`').count();
        let after = &rest[start + run..];
        let delimiter = "`".repeat(run);
        let Some(end) = after.find(&delimiter) else {
            out.push_str(rest);
            return out;
        };
        let content = &after[..end];
        let span_end = start + run + end + run;
        let span = &rest[start..span_end];
        let in_link = out.ends_with('[') || rest[span_end..].starts_with("](");
        out.push_str(&rest[..start]);
        match (run == 1 && !in_link && looks_like_path(content)).then(|| locate(content, cwd)).flatten() {
            Some(target) => out.push_str(&format!("[{span}](<{}>)", link_for(&target))),
            None => out.push_str(span),
        }
        rest = &rest[span_end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("capitaine-links-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn a() {}").unwrap();
        std::fs::write(dir.join("my file.md"), "x").unwrap();
        dir
    }

    #[test]
    fn splits_positions() {
        assert_eq!(split_position("a.rs:12:5"), ("a.rs", Some(12), Some(5)));
        assert_eq!(split_position("a.rs:12"), ("a.rs", Some(12), None));
        assert_eq!(split_position("a.rs#L3-L9"), ("a.rs", Some(3), None));
        assert_eq!(split_position("a.rs"), ("a.rs", None, None));
    }

    #[test]
    fn links_existing_files_only() {
        let cwd = project();
        let text = "Voir `src/a.rs:4` et `src/missing.rs`, puis `cargo test`.\n```\n`src/a.rs`\n```\n";
        let linked = link_file_paths(text, &cwd);
        let href = format!("{SCHEME}{}/src/a.rs#L4", percent_encode(&cwd.to_string_lossy()));
        assert!(linked.contains(&format!("[`src/a.rs:4`](<{href}>)")), "{linked}");
        assert!(linked.contains("`src/missing.rs`,"));
        assert!(linked.contains("`cargo test`"));
        assert!(linked.ends_with("```\n`src/a.rs`\n```\n"));
        let target = file_target(&href, &cwd).unwrap();
        assert_eq!((target.path, target.line), (cwd.join("src/a.rs"), Some(4)));
    }

    #[test]
    fn resolves_relative_links() {
        let cwd = project();
        assert_eq!(file_target("src/a.rs#L2", &cwd).unwrap().line, Some(2));
        assert_eq!(file_target("my%20file.md", &cwd).unwrap().path, cwd.join("my file.md"));
        assert!(file_target("https://example.com/a.rs", &cwd).is_none());
        assert!(file_target("#section", &cwd).is_none());
    }
}
