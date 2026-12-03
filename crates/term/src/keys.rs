//! Translate GPUI keystrokes to the bytes a PTY expects.

use alacritty_terminal::term::TermMode;
use gpui::Keystroke;
use telarterm_config::OptionAsAlt;

/// Returns bytes for keys that must bypass the IME (control chars, navigation, etc.).
/// Plain printable characters return `None` so they go through the input handler
/// (which supports dead keys/accents like ´ + e = é).
pub fn to_esc(ks: &Keystroke, mode: TermMode, option: OptionAsAlt) -> Option<Vec<u8>> {
    let m = &ks.modifiers;
    // Option producing a character (e.g. @ on Spanish layouts) types it, unless Option is Meta.
    // GPUI can't tell left/right Option apart, so "left"/"right" keeps printable ASCII symbols.
    let option_meta = m.alt
        && match option {
            OptionAsAlt::On => true,
            OptionAsAlt::Off => false,
            OptionAsAlt::OneSide => !ks
                .key_char
                .as_deref()
                .is_some_and(|c| c != ks.key && c.chars().all(|ch| ch.is_ascii_graphic())),
        };
    if m.platform {
        return None;
    }
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    // xterm modifier parameter: 1 + shift + 2*alt + 4*ctrl
    let modp = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;

    let csi = |final_byte: char| -> Vec<u8> {
        if modp > 1 {
            format!("\x1b[1;{modp}{final_byte}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{final_byte}").into_bytes()
        } else {
            format!("\x1b[{final_byte}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if modp > 1 {
            format!("\x1b[{n};{modp}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };

    let bytes = match ks.key.as_str() {
        "enter" => {
            if m.alt {
                b"\x1b\r".to_vec()
            } else if m.shift {
                b"\x1b[13;2u".to_vec()
            } else {
                b"\r".to_vec()
            }
        }
        "tab" => {
            if m.shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        "backspace" => {
            if m.alt {
                b"\x1b\x7f".to_vec()
            } else if m.control {
                b"\x08".to_vec()
            } else {
                b"\x7f".to_vec()
            }
        }
        "escape" => b"\x1b".to_vec(),
        "up" => csi('A'),
        "down" => csi('B'),
        "right" => {
            if m.alt && modp == 3 {
                b"\x1bf".to_vec()
            } else {
                csi('C')
            }
        }
        "left" => {
            if m.alt && modp == 3 {
                b"\x1bb".to_vec()
            } else {
                csi('D')
            }
        }
        "home" => csi('H'),
        "end" => csi('F'),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "delete" => tilde(3),
        "insert" => tilde(2),
        "f1" => b"\x1bOP".to_vec(),
        "f2" => b"\x1bOQ".to_vec(),
        "f3" => b"\x1bOR".to_vec(),
        "f4" => b"\x1bOS".to_vec(),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => vec![0],
        key if m.control => {
            let c = key.chars().next()?;
            if key.chars().count() != 1 {
                return None;
            }
            let b = match c.to_ascii_lowercase() {
                c @ 'a'..='z' => c as u8 - b'a' + 1,
                '@' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '-' | '7' => 0x1f,
                '/' => 0x1f,
                '8' | '?' => 0x7f,
                _ => return None,
            };
            if m.alt { vec![0x1b, b] } else { vec![b] }
        }
        // Option as Meta for ASCII keys (readline word movement, etc.).
        key if option_meta && key.len() == 1 && key.is_ascii() => {
            let k = if m.shift {
                key.to_ascii_uppercase()
            } else {
                key.to_string()
            };
            let mut v = vec![0x1b];
            v.extend_from_slice(k.as_bytes());
            v
        }
        _ => return None,
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn control_chars() {
        let e = TermMode::empty();
        let off = OptionAsAlt::Off;
        assert_eq!(to_esc(&ks("ctrl-c"), e, off), Some(vec![3]));
        assert_eq!(to_esc(&ks("enter"), e, off), Some(b"\r".to_vec()));
        assert_eq!(
            to_esc(&ks("up"), TermMode::APP_CURSOR, off),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(to_esc(&ks("up"), e, off), Some(b"\x1b[A".to_vec()));
        assert_eq!(to_esc(&ks("a"), e, off), None);
        assert_eq!(to_esc(&ks("cmd-c"), e, off), None);
    }

    #[test]
    fn option_as_alt() {
        let e = TermMode::empty();
        let mut at = ks("alt-2");
        at.key_char = Some("@".into());
        let mut b = ks("alt-b");
        b.key_char = Some("∫".into());
        assert_eq!(to_esc(&at, e, OptionAsAlt::OneSide), None, "types @");
        assert_eq!(to_esc(&b, e, OptionAsAlt::OneSide), Some(b"\x1bb".to_vec()));
        assert_eq!(to_esc(&b, e, OptionAsAlt::Off), None);
        assert_eq!(to_esc(&at, e, OptionAsAlt::On), Some(b"\x1b2".to_vec()));
    }
}
