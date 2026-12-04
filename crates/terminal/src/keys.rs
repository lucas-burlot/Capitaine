//! Keystrokes to the bytes a terminal program expects (xterm conventions).

use alacritty_terminal::term::TermMode;
use gpui_kit::Keystroke;

/// xterm's modifier parameter: 1 + shift(1) + alt(2) + ctrl(4).
fn modifier_param(k: &Keystroke) -> u8 {
    1 + u8::from(k.modifiers.shift) + 2 * u8::from(k.modifiers.alt) + 4 * u8::from(k.modifiers.control)
}

/// The bytes for keys that aren't plain text. None: let the text input handle it (or ignore it).
pub fn to_esc(k: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = &k.modifiers;
    let modified = m.shift || m.alt || m.control;
    let param = modifier_param(k);
    let app_cursor = mode.contains(TermMode::APP_CURSOR);

    let cursor = |letter: char| -> Vec<u8> {
        if modified {
            format!("\x1b[1;{param}{letter}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    };
    let tilde = |code: u8| -> Vec<u8> {
        if modified { format!("\x1b[{code};{param}~").into_bytes() } else { format!("\x1b[{code}~").into_bytes() }
    };

    let bytes = match k.key.as_str() {
        "enter" => {
            if m.alt {
                b"\x1b\r".to_vec()
            } else if m.shift {
                // Claude Code reads shift-enter as a new line in its prompt.
                b"\x1b\r".to_vec()
            } else {
                b"\r".to_vec()
            }
        }
        "backspace" => {
            if m.control {
                vec![0x08]
            } else if m.alt {
                b"\x1b\x7f".to_vec()
            } else {
                vec![0x7f]
            }
        }
        "tab" => {
            if m.shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        "escape" => b"\x1b".to_vec(),
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" | "f2" | "f3" | "f4" => {
            let letter = ['P', 'Q', 'R', 'S'][(k.key.as_bytes()[1] - b'1') as usize];
            if modified {
                format!("\x1b[1;{param}{letter}").into_bytes()
            } else {
                format!("\x1bO{letter}").into_bytes()
            }
        }
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => vec![0],
        key if m.control && !m.platform && key.chars().count() == 1 => {
            let c = key.chars().next()?.to_ascii_lowercase();
            let code = match c {
                'a'..='z' => c as u8 - b'a' + 1,
                '@' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '-' | '7' => 0x1f,
                '?' | '8' => 0x7f,
                _ => return None,
            };
            if m.alt { vec![0x1b, code] } else { vec![code] }
        }
        // Alt as Meta: ESC then the character, as readline and Claude Code expect.
        _ if m.alt && !m.control && !m.platform => {
            let text = k.key_char.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| k.key.clone());
            if text.chars().count() != 1 {
                return None;
            }
            let mut bytes = vec![0x1b];
            bytes.extend(text.as_bytes());
            bytes
        }
        _ => return None,
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(text: &'static str) -> Keystroke {
        Keystroke::parse(text).unwrap()
    }

    #[test]
    fn encodes_special_keys() {
        let none = TermMode::empty();
        assert_eq!(to_esc(&ks("enter"), none), Some(b"\r".to_vec()));
        assert_eq!(to_esc(&ks("ctrl-c"), none), Some(vec![3]));
        assert_eq!(to_esc(&ks("up"), none), Some(b"\x1b[A".to_vec()));
        assert_eq!(to_esc(&ks("up"), TermMode::APP_CURSOR), Some(b"\x1bOA".to_vec()));
        assert_eq!(to_esc(&ks("ctrl-left"), none), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(to_esc(&ks("shift-tab"), none), Some(b"\x1b[Z".to_vec()));
        assert_eq!(to_esc(&ks("a"), none), None);
    }
}
