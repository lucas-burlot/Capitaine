//! Picks the `OSC 7501` sequences out of a terminal byte stream, across read boundaries.
//! The bytes themselves still go to the emulator, which ignores OSC numbers it doesn't know.

const PREFIX: &[u8] = b"\x1b]7501;";
const MAX_BODY: usize = 4096;

#[derive(Default)]
pub struct Osc7501Scanner {
    /// How much of `PREFIX` has been matched so far.
    matched: usize,
    /// Inside a sequence: its body so far.
    body: Option<Vec<u8>>,
    /// The previous byte was ESC, inside a body (start of the `ESC \` terminator).
    pending_esc: bool,
}

impl Osc7501Scanner {
    /// Feeds a chunk; returns the bodies of the sequences it completed.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut found = Vec::new();
        for &byte in bytes {
            if let Some(body) = &mut self.body {
                if self.pending_esc {
                    self.pending_esc = false;
                    if byte == b'\\' {
                        let done = self.body.take().unwrap_or_default();
                        found.extend(String::from_utf8(done).ok());
                        continue;
                    }
                    // A bare ESC aborts the sequence; it may start a new one.
                    self.body = None;
                    self.matched = 1;
                    self.advance_prefix(byte);
                    continue;
                }
                match byte {
                    0x07 => {
                        let done = self.body.take().unwrap_or_default();
                        found.extend(String::from_utf8(done).ok());
                    }
                    0x1b => self.pending_esc = true,
                    0x18 | 0x1a => self.body = None,
                    _ if body.len() >= MAX_BODY => self.body = None,
                    _ => body.push(byte),
                }
                continue;
            }
            self.advance_prefix(byte);
        }
        found
    }

    fn advance_prefix(&mut self, byte: u8) {
        if byte == PREFIX[self.matched] {
            self.matched += 1;
            if self.matched == PREFIX.len() {
                self.matched = 0;
                self.body = Some(Vec::new());
            }
        } else {
            self.matched = usize::from(byte == PREFIX[0]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_sequences_across_chunks() {
        let mut scanner = Osc7501Scanner::default();
        assert!(scanner.feed(b"hello \x1b]75").is_empty());
        assert!(scanner.feed(b"01;state=wor").is_empty());
        assert_eq!(scanner.feed(b"king\x07 rest"), ["state=working"]);
        assert_eq!(scanner.feed(b"\x1b]7501;?\x1b\\\x1b]0;title\x07\x1b]7501;state=done\x1b"), ["?"]);
        assert_eq!(scanner.feed(b"\\"), ["state=done"]);
    }

    #[test]
    fn ignores_other_oscs() {
        let mut scanner = Osc7501Scanner::default();
        assert!(scanner.feed(b"\x1b]7502;x\x07\x1b]750;y\x07").is_empty());
    }
}
