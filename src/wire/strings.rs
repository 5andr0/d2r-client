//! Installed game text by classic string id.
//!
//! Installed `data/local/lng/strings/*.json` rows provide `id`, `Key` and language fields.
//! Resolve 0x5A and 0x26 text by numeric id. Examples include 0xE37 (`sysmsg1`), 0xE39
//! (`sysmsg3`), 0xFBA (`Party3`) and 0x2AFC (`SOJSold`). Object kill name 0xC98 is absent
//! from `ui.json`. `LANGUAGE` selects English for now.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The installed string files searched, in order.
/// + `shrines.json` (`ShrMsg0`.. `ShrMsg22`, ids 3683.. 3705, the shrine hover messages).
pub const STRING_FILES: [&str; 6] = [
    "data/local/lng/strings/ui.json",
    "data/local/lng/strings/mercenaries.json",
    "data/local/lng/strings/npcs.json",
    "data/local/lng/strings/objects.json",
    "data/local/lng/strings/monsters.json",
    "data/local/lng/strings/shrines.json",
];
/// The game text language (English for now).
pub const LANGUAGE: &str = "enUS";

static REPORT: OnceLock<Vec<String>> = OnceLock::new();

/// Classic string id -> text, and string key -> text, of the installed tables.
#[derive(Clone, Debug, Default)]
pub struct ClassicStrings {
    by_id: HashMap<u16, String>,
    by_key: HashMap<String, String>,
}

impl ClassicStrings {
    /// Adds one installed table (`[{"id", "Key", "<lang>"}, ...]`); an id already read stays (file order).
    pub fn add_table(&mut self, json: &[u8], language: &str) -> Result<usize, String> {
        let text = String::from_utf8_lossy(json);
        let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
        let rows = v.as_array().ok_or("strings table is not an array")?;
        let mut added = 0;
        for row in rows {
            let Some(text) = row.get(language).and_then(|t| t.as_str()) else { continue };
            if let Some(id) = row.get("id").and_then(|i| i.as_u64()).and_then(|i| u16::try_from(i).ok()) {
                if !self.by_id.contains_key(&id) {
                    self.by_id.insert(id, text.to_owned());
                    added += 1;
                }
            }
            if let Some(key) = row.get("Key").and_then(|k| k.as_str()) {
                self.by_key.entry(key.to_owned()).or_insert_with(|| text.to_owned());
            }
        }
        Ok(added)
    }

    pub fn get(&self, id: u16) -> Option<&str> {
        self.by_id.get(&id).map(String::as_str)
    }

    pub fn key(&self, key: &str) -> Option<&str> {
        self.by_key.get(key).map(String::as_str)
    }

    /// Resolves `key` through the process-wide `localization.resolve` hook when mods are active.
    #[inline]
    pub fn resolve_key(&self, key: &str) -> Option<String> {
        crate::mods::resolve_localized(key, LANGUAGE, self.key(key))
    }

    /// Resolves `key` through an explicit [`d2r_mod::HookRegistry`]'s `localization.resolve` hooks.
    pub fn resolve_key_with(&self, hooks: &d2r_mod::HookRegistry, key: &str) -> Option<String> {
        crate::mods::resolve_localized_with(hooks, key, LANGUAGE, self.key(key))
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// The installed tables, read once from the active game files. Empty while no game files are active (not cached,
    /// so a later `gamefiles::init` still loads them).
    pub fn installed() -> &'static ClassicStrings {
        static STRINGS: OnceLock<ClassicStrings> = OnceLock::new();
        static EMPTY: OnceLock<ClassicStrings> = OnceLock::new();
        let Some(files) = d2r_assets::gamefiles::active() else {
            return EMPTY.get_or_init(ClassicStrings::default);
        };
        STRINGS.get_or_init(|| {
            let mut strings = ClassicStrings::default();
            let mut report = vec![format!("mirror {}", files.mirror().display())];
            for file in STRING_FILES {
                match files.read(file).map_err(|e| e.to_string()).and_then(|b| strings.add_table(&b, LANGUAGE)) {
                    Ok(n) => report.push(format!("{file}: {n} ids")),
                    Err(e) => {
                        eprintln!("clientwire: strings {file} not read: {e}");
                        report.push(format!("{file}: not read: {e}"));
                    }
                }
            }
            let _ = REPORT.set(report);
            strings
        })
    }

    /// How [`ClassicStrings::installed`] read each table (the mirror, then one line per file); empty before the first
    /// read with active game files. For test diagnostics.
    pub fn installed_report() -> &'static [String] {
        REPORT.get().map_or(&[], Vec::as_slice)
    }

    /// Whether the installed read took `file` (one of [`STRING_FILES`]).
    pub fn installed_read(file: &str) -> bool {
        Self::installed_report().iter().any(|l| l.strip_prefix(file).is_some_and(|r| r.starts_with(": ") && !r.starts_with(": not read")))
    }
}

/// Fill `%s`, `%d`, `%i` and `%u` in order with `args`. Leave unmatched specifiers visible.
pub fn format(template: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = args.iter();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.peek() {
                Some('s' | 'd' | 'i' | 'u') => {
                    let spec = chars.next().unwrap();
                    match next.next() {
                        Some(arg) => out.push_str(arg),
                        None => {
                            out.push('%');
                            out.push(spec);
                        }
                    }
                    continue;
                }
                Some('%') => {
                    chars.next();
                    out.push('%');
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
pub(crate) fn table(rows: &[(u16, &str, &str)]) -> ClassicStrings {
    let json = serde_json::Value::Array(
        rows.iter().map(|(id, key, text)| serde_json::json!({ "id": id, "Key": key, "enUS": text })).collect(),
    );
    let mut s = ClassicStrings::default();
    s.add_table(json.to_string().as_bytes(), LANGUAGE).unwrap();
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_fills_in_order_and_keeps_missing_specifiers() {
        assert_eq!(format("%s joined our world.", &["Cap"]), "Cap joined our world.");
        assert_eq!(format("%s(%s) left", &["A", "B"]), "A(B) left");
        assert_eq!(format("%d Stones", &["3"]), "3 Stones");
        assert_eq!(format("%s and %s", &["A"]), "A and %s");
        assert_eq!(format("100%% sure", &[]), "100% sure");
    }

    #[test]
    fn tables_are_read_by_id_and_key() {
        let s = table(&[(3639, "sysmsg1", " dropped due to timeout."), (3641, "sysmsg3", "%s joined")]);
        assert_eq!(s.get(0xE37), Some(" dropped due to timeout."));
        assert_eq!(s.key("sysmsg3"), Some("%s joined"));
        assert_eq!(s.get(1), None);
    }
}
