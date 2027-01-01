//! Settings of the mod and its configurable hotkeys.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Codex,
    Claude,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Codex => "Codex (ChatGPT)",
            Self::Claude => "Claude Code",
        }
    }
}

/// Who writes down what is said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speech {
    /// Codex, word by word while the key is held.
    CodexLive,
    /// Codex, from the whole recording.
    Codex,
    /// whisper.cpp on this computer.
    Whisper,
}

impl Speech {
    pub const ALL: [(Self, &'static str); 3] = [(Self::CodexLive, "codex-live"), (Self::Codex, "codex"), (Self::Whisper, "whisper")];
}

/// The program that runs Whisper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Processor,
    Nvidia,
    /// A whisper-server of the player's own, for other graphics cards and systems.
    Own,
}

impl Engine {
    pub const ALL: [(Self, &'static str); 3] = [(Self::Processor, "processor"), (Self::Nvidia, "nvidia"), (Self::Own, "own")];
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Opens and closes the editor.
    pub open: Hotkey,
    /// Held to talk to the assistant.
    pub talk: Hotkey,
    /// A right click on an item that has no use of its own opens it in the editor.
    pub right_click: bool,
    pub provider: Provider,
    /// Empty: the default of the command line program.
    pub codex_model: String,
    pub claude_model: String,
    /// The Codex model that hears voice commands.
    pub voice_model: String,
    pub speech: Speech,
    pub engine: Engine,
    /// The file name of a downloaded model, or the full path of another one.
    pub whisper_model: String,
    /// The whisper-server of [`Engine::Own`].
    pub whisper_path: String,
    /// The spoken language for Whisper as a two-letter code. Empty: recognized by itself.
    pub language: String,
    /// Shows the words for a check before they are sent.
    pub check_words: bool,
    /// Replaces misheard names by installed ones.
    pub fix_names: bool,
    /// Passes an API key from the environment on. Off: the subscription login is used.
    pub api_key: bool,
    /// Empty: found on PATH.
    pub codex_path: String,
    pub claude_path: String,
    pub numbers: bool,
    pub meter: bool,
    /// The MCP server also listens for programs outside the game, at a fixed port.
    pub external_port: u16,
}

impl Default for Settings {
    fn default() -> Self {
        let key = |key| Hotkey { ctrl: true, shift: true, alt: false, key };
        Self {
            open: key(0x45),
            talk: key(0x54),
            right_click: true,
            provider: Provider::Codex,
            codex_model: String::new(),
            claude_model: String::new(),
            voice_model: "gpt-6.3-astra".into(),
            speech: if cfg!(windows) { Speech::CodexLive } else { Speech::Codex },
            engine: if cfg!(windows) { Engine::Processor } else { Engine::Own },
            whisper_model: String::new(),
            whisper_path: String::new(),
            language: "en".into(),
            check_words: false,
            fix_names: true,
            api_key: false,
            codex_path: String::new(),
            claude_path: String::new(),
            numbers: true,
            meter: true,
            external_port: 0,
        }
    }
}

/// `<config root>/theorycrafter`, the home of settings, builds and exported logs.
pub fn directory() -> Option<PathBuf> {
    Some(d2r_assets::app_paths::config_root()?.join("theorycrafter"))
}

/// Writes a file next to its target first, so that a stop in between leaves the old file.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let text = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(text)?;
    }
    let staged = path.with_extension("new");
    std::fs::write(&staged, bytes).map_err(text)?;
    std::fs::rename(&staged, path).map_err(text)
}

impl Settings {
    pub fn load() -> Self {
        let read = || serde_json::from_slice(&std::fs::read(directory()?.join("settings.json")).ok()?).ok();
        read().map_or_else(Self::default, |v: Value| Self::from_json(&v))
    }

    pub fn save(&self) -> Result<(), String> {
        let path = directory().ok_or("no settings directory")?.join("settings.json");
        write_file(&path, serde_json::to_string_pretty(&self.to_json()).map_err(|e| e.to_string())?.as_bytes())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "open": self.open.text(),
            "talk": self.talk.text(),
            "right_click": self.right_click,
            "provider": self.provider.name(),
            "codex_model": self.codex_model,
            "claude_model": self.claude_model,
            "voice_model": self.voice_model,
            "speech": Speech::ALL.iter().find(|s| s.0 == self.speech).map(|s| s.1),
            "whisper_engine": Engine::ALL.iter().find(|e| e.0 == self.engine).map(|e| e.1),
            "whisper_model": self.whisper_model,
            "whisper_path": self.whisper_path,
            "language": self.language,
            "check_words": self.check_words,
            "fix_names": self.fix_names,
            "api_key": self.api_key,
            "codex_path": self.codex_path,
            "claude_path": self.claude_path,
            "numbers": self.numbers,
            "meter": self.meter,
            "external_port": self.external_port,
        })
    }

    /// Missing and unreadable values keep their default.
    pub fn from_json(v: &Value) -> Self {
        let d = Self::default();
        let text = |key: &str, default: &str| v.get(key).and_then(Value::as_str).map_or(default.to_string(), |s| s.trim().to_string());
        let on = |key: &str, default| v.get(key).and_then(Value::as_bool).unwrap_or(default);
        let hotkey = |key: &str, default| v.get(key).and_then(Value::as_str).and_then(Hotkey::parse).unwrap_or(default);
        Self {
            open: hotkey("open", d.open),
            talk: hotkey("talk", d.talk),
            right_click: on("right_click", d.right_click),
            provider: if text("provider", "") == "claude" { Provider::Claude } else { Provider::Codex },
            codex_model: text("codex_model", ""),
            claude_model: text("claude_model", ""),
            voice_model: Some(text("voice_model", &d.voice_model)).filter(|m| !m.is_empty()).unwrap_or(d.voice_model),
            speech: Speech::ALL.iter().find(|s| s.1 == text("speech", "")).map_or(d.speech, |s| s.0),
            engine: Engine::ALL.iter().find(|e| e.1 == text("whisper_engine", "")).map_or(d.engine, |e| e.0),
            whisper_model: text("whisper_model", ""),
            whisper_path: text("whisper_path", ""),
            language: Some(text("language", &d.language)).filter(|l| l.len() <= 3 && l.bytes().all(|b| b.is_ascii_lowercase())).unwrap_or(d.language),
            check_words: on("check_words", d.check_words),
            fix_names: on("fix_names", d.fix_names),
            api_key: on("api_key", d.api_key),
            codex_path: text("codex_path", ""),
            claude_path: text("claude_path", ""),
            numbers: on("numbers", d.numbers),
            meter: on("meter", d.meter),
            external_port: v.get("external_port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).unwrap_or(0),
        }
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
        assert_eq!(Hotkey::parse("control + shift + e"), Some(Settings::default().open));
        assert_eq!(Hotkey::parse("Ctrl+"), None);
        assert_eq!(Hotkey::parse("Nothing"), None);
        let open = Settings::default().open;
        assert!(open.matches(0x45, true, true, false));
        assert!(!open.matches(0x45, true, false, false));
        assert!(!open.matches(0x45, true, true, true));
    }

    #[test]
    fn settings_read_back_and_keep_defaults_for_bad_values() {
        let changed = Settings { speech: Speech::Whisper, engine: Engine::Nvidia, language: String::new(), check_words: true, provider: Provider::Claude, numbers: false, external_port: 7411, talk: Hotkey::parse("F9").unwrap(), ..Settings::default() };
        assert_eq!(Settings::from_json(&changed.to_json()), changed);
        assert_eq!(Settings::from_json(&json!({ "open": 5, "talk": "??", "external_port": 99999, "voice_model": "", "speech": "x", "language": "--help" })), Settings::default());
    }
}
