//! Settings of the editor.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::mods::files::{self, write_file};
use crate::mods::hotkey::Hotkey;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Opens and closes the editor.
    pub open: Hotkey,
    /// A right click on an item that has no use of its own opens it in the editor.
    pub right_click: bool,
    pub numbers: bool,
    pub meter: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { open: Hotkey { ctrl: true, shift: true, alt: false, key: 0x45 }, right_click: true, numbers: true, meter: true }
    }
}

/// The home of settings, builds and exported logs.
pub fn directory() -> Option<PathBuf> {
    files::directory(super::MOD_ID)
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
        json!({ "open": self.open.text(), "right_click": self.right_click, "numbers": self.numbers, "meter": self.meter })
    }

    /// Missing and unreadable values keep their default.
    pub fn from_json(v: &Value) -> Self {
        let d = Self::default();
        let on = |key: &str, default| v.get(key).and_then(Value::as_bool).unwrap_or(default);
        Self {
            open: v.get("open").and_then(Value::as_str).and_then(Hotkey::parse).unwrap_or(d.open),
            right_click: on("right_click", d.right_click),
            numbers: on("numbers", d.numbers),
            meter: on("meter", d.meter),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_back_and_keep_defaults_for_bad_values() {
        let changed = Settings { open: Hotkey::parse("F9").unwrap(), numbers: false, ..Settings::default() };
        assert_eq!(Settings::from_json(&changed.to_json()), changed);
        assert_eq!(Settings::from_json(&json!({ "open": 5, "meter": "x" })), Settings::default());
    }
}
