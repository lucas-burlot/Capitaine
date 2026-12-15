//! Positions and file URIs. The editor counts columns in characters; a server counts them in
//! UTF-16 code units unless it agreed to characters (UTF-32) at the handshake.

use std::path::{Path, PathBuf};

use lsp_types::{Position, Range};

/// How the server counts columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encoding {
    Utf16,
    /// Characters, like the editor: nothing to convert.
    Utf32,
}

/// The lines of a text, to convert columns between characters and UTF-16.
pub(crate) struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Self {
        let starts = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
        Self { text, starts }
    }

    fn line(&self, row: u32) -> Option<&'a str> {
        let start = *self.starts.get(row as usize)?;
        let end = self.starts.get(row as usize + 1).map(|e| e - 1).unwrap_or(self.text.len());
        Some(&self.text[start..end])
    }

    /// The editor's position (column in characters), as the server counts it.
    pub fn to_server(&self, position: Position, encoding: Encoding) -> Position {
        if encoding == Encoding::Utf32 {
            return position;
        }
        let Some(line) = self.line(position.line) else { return position };
        let units: usize = line.chars().take(position.character as usize).map(char::len_utf16).sum();
        Position::new(position.line, units as u32)
    }

    /// The server's position, with its column in characters.
    pub fn from_server(&self, position: Position, encoding: Encoding) -> Position {
        if encoding == Encoding::Utf32 {
            return position;
        }
        let Some(line) = self.line(position.line) else { return position };
        let (mut units, mut chars) = (0u32, 0u32);
        for c in line.chars() {
            if units >= position.character {
                break;
            }
            units += c.len_utf16() as u32;
            chars += 1;
        }
        Position::new(position.line, chars)
    }

    pub fn range_from_server(&self, range: Range, encoding: Encoding) -> Range {
        Range::new(self.from_server(range.start, encoding), self.from_server(range.end, encoding))
    }
}

/// `file://` URI of a path, percent-encoded.
pub fn path_to_uri(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let mut uri = String::from(if path.starts_with('/') { "file://" } else { "file:///" });
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~:".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

/// The path of a `file://` URI; None for any other scheme.
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // A host part (`file://localhost/…`) is allowed but means this machine.
    let rest = &rest[rest.find('/')?..];
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            decoded.push((high * 16 + low) as u8);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    let path = String::from_utf8_lossy(&decoded).into_owned();
    // Windows: `/C:/dir` is `C:/dir`.
    if cfg!(windows) && path.as_bytes().get(2) == Some(&b':') {
        return Some(PathBuf::from(&path[1..]));
    }
    Some(PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_columns_around_wide_characters() {
        // "é" is one UTF-16 unit, "😀" two.
        let text = "fn a() {}\nlet s = \"😀é\"; x\n";
        let lines = Lines::new(text);
        let x = Position::new(1, 14);
        let server = lines.to_server(x, Encoding::Utf16);
        assert_eq!(server, Position::new(1, 15));
        assert_eq!(lines.from_server(server, Encoding::Utf16), x);
        assert_eq!(lines.to_server(x, Encoding::Utf32), x);
        // Past the end of a line or of the text: left as it is.
        assert_eq!(lines.from_server(Position::new(0, 99), Encoding::Utf16), Position::new(0, 9));
        assert_eq!(lines.to_server(Position::new(9, 3), Encoding::Utf16), Position::new(9, 3));
    }

    #[test]
    fn round_trips_paths_through_uris() {
        let path = Path::new("/home/me/mon projet/src/été#1.rs");
        let uri = path_to_uri(path);
        assert_eq!(uri, "file:///home/me/mon%20projet/src/%C3%A9t%C3%A9%231.rs");
        assert_eq!(uri_to_path(&uri).as_deref(), Some(path));
        assert_eq!(uri_to_path("file://localhost/tmp/a.rs").as_deref(), Some(Path::new("/tmp/a.rs")));
        assert_eq!(uri_to_path("https://doc.rust-lang.org"), None);
    }
}
