//! Hotkeys that mods let the player change.

/// A key with its modifiers. The key is a Windows virtual-key code, the numbering of the client's key bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: u16,
}

const NAMED: [(u16, &str); 30] = [
    (0x08, "Backspace"), (0x09, "Tab"), (0x0D, "Enter"), (0x20, "Space"), (0x21, "PageUp"), (0x22, "PageDown"),
    (0x23, "End"), (0x24, "Home"), (0x25, "Left"), (0x26, "Up"), (0x27, "Right"), (0x28, "Down"), (0x2D, "Insert"),
    (0x2E, "Delete"), (0x6A, "Num*"), (0x6B, "Num+"), (0x6D, "Num-"), (0x6E, "Num."), (0x6F, "Num/"), (0xBA, ";"),
    (0xBB, "="), (0xBC, ","), (0xBD, "-"), (0xBE, "."), (0xBF, "/"), (0xC0, "`"), (0xDB, "["), (0xDC, "\\"), (0xDD, "]"),
    (0xDE, "'"),
];

fn key_name(key: u16) -> Option<String> {
    match key {
        0x30..=0x39 | 0x41..=0x5A => Some(char::from(key as u8).to_string()),
        0x60..=0x69 => Some(format!("Num{}", key - 0x60)),
        0x70..=0x87 => Some(format!("F{}", key - 0x6F)),
        _ => NAMED.iter().find(|n| n.0 == key).map(|n| n.1.to_string()),
    }
}

impl Hotkey {
    /// Shift, Ctrl, Alt and the Windows keys only modify another key.
    pub fn is_modifier(key: u16) -> bool {
        matches!(key, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
    }

    pub fn text(self) -> String {
        let mut out = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")] {
            if on {
                out += name;
            }
        }
        out + &key_name(self.key).unwrap_or_else(|| format!("Key{}", self.key))
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut hotkey = Self { ctrl: false, shift: false, alt: false, key: 0 };
        let mut rest = text.trim();
        // The key itself can be a plus sign, so only known modifiers are cut off.
        loop {
            let Some((head, tail)) = rest.split_once('+').filter(|(h, t)| !h.is_empty() && !t.is_empty()) else { break };
            match head.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => hotkey.ctrl = true,
                "shift" => hotkey.shift = true,
                "alt" => hotkey.alt = true,
                _ => break,
            }
            rest = tail.trim();
        }
        hotkey.key = (1..=0xFE).find(|k| key_name(*k).is_some_and(|n| n.eq_ignore_ascii_case(rest)))
            .or_else(|| rest.strip_prefix("Key")?.parse().ok())?;
        (!Self::is_modifier(hotkey.key)).then_some(hotkey)
    }

    pub fn matches(self, key: u16, ctrl: bool, shift: bool, alt: bool) -> bool {
        self == Self { ctrl, shift, alt, key }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_read_back_from_their_text() {
        for text in ["Ctrl+Shift+E", "F8", "Alt+Num+", "Shift+=", "Ctrl+;", "Key226"] {
            assert_eq!(Hotkey::parse(text).unwrap().text(), text);
        }
        let open = Hotkey::parse("control + shift + e").unwrap();
        assert_eq!(Hotkey::parse("Ctrl+"), None);
        assert_eq!(Hotkey::parse("Nothing"), None);
        assert!(open.matches(0x45, true, true, false));
        assert!(!open.matches(0x45, true, false, false));
        assert!(!open.matches(0x45, true, true, true));
    }
}
