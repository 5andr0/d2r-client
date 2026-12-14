//! Per-character persisted skill hotkey bindings
//! (`F1..F8` / `Skill 1..16`) and active Left/Right hand skill selection.
//!
//! Stored as one JSON document per `(realm, account, character)` under:
//! - `<D2R_SETTINGS_DIR>/character_bindings/` when `D2R_SETTINGS_DIR` is set (tests / isolated runs), else
//! - `<settings_dir>/character_bindings/` (`~/.d2r-client/character_bindings/`,
//!   alongside `options.json` / `settings1300.json`).
//! Native TCP/IP keeps its documents in the `d2r` subdirectory. A same-named classic
//! character can share the TCP/IP account label but must keep its own hotkeys and hands.
//!
//! Writes are atomic (write temp file in same directory + sync + rename/replace).
//! On character join / character switch, saved bindings are validated against the server-confirmed
//! selectable skill list (and `leftskill` / `!passive` rules) before sending `0x51` (`BindHotkey`)
//! or `0x3C` (`SelectSkill`), so stale or invalid skills never stick and one character's hotkeys
//! never leak onto another character or newly created character.
//!
//! Rollback flag: `D2R_CHAR_BINDINGS=0` disables loading and saving.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

pub const ENV: &str = "D2R_CHAR_BINDINGS";
pub const VERSION: u32 = 1;
pub const HOTKEY_SLOTS: usize = 16;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static ACTIVE_SCOPE: OnceLock<Mutex<Option<(String, String)>>> = OnceLock::new();

pub fn enabled() -> bool {
    std::env::var(ENV).map_or(true, |v| v.trim() != "0")
}

/// Record the active `(realm, account)` scope from `d2r-client realm` before launching an attached game.
pub fn set_active_scope(realm: impl Into<String>, account: impl Into<String>) {
    let lock = ACTIVE_SCOPE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = Some((realm.into(), account.into()));
    }
}

/// Resolve `(realm, account)` from the active realm scope, else env vars (`D2R_REALM_HOST`, `D2R_ACCOUNT`),
/// else the provided D2GS host fallback.
pub fn resolve_scope(fallback_realm: Option<&str>) -> (String, String) {
    if let Some(lock) = ACTIVE_SCOPE.get()
        && let Ok(guard) = lock.lock()
        && let Some((realm, account)) = guard.as_ref()
    {
        return (realm.clone(), account.clone());
    }
    let realm = std::env::var("D2R_REALM_HOST")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| fallback_realm.map(str::to_string))
        .unwrap_or_else(|| "default".into());
    let account = std::env::var("D2R_ACCOUNT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "local".into());
    (realm, account)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CharacterKey {
    pub realm: String,
    pub account: String,
    pub character: String,
}

impl CharacterKey {
    pub fn new(realm: impl Into<String>, account: impl Into<String>, character: impl Into<String>) -> Option<Self> {
        let character = character.into().trim().to_string();
        if character.is_empty() {
            return None;
        }
        let realm = realm.into().trim().to_string();
        let account = account.into().trim().to_string();
        Some(Self {
            realm: if realm.is_empty() { "default".into() } else { realm },
            account: if account.is_empty() { "local".into() } else { account },
            character,
        })
    }

    /// Safe, collision-resistant filename (`<realm>__<account>__<char>_<fnv1a64>.json`).
    /// Never contains path separators, `..`, or bare Windows reserved device names.
    pub fn file_name(&self) -> String {
        let r = sanitize_segment(&self.realm, 24);
        let a = sanitize_segment(&self.account, 24);
        let c = sanitize_segment(&self.character, 24);
        let hash = fnv1a_64(&[
            self.realm.to_ascii_lowercase().as_bytes(),
            b"\x1f",
            self.account.to_ascii_lowercase().as_bytes(),
            b"\x1f",
            self.character.to_ascii_lowercase().as_bytes(),
        ]);
        format!("{r}__{a}__{c}_{hash:016x}.json")
    }
}

fn is_windows_reserved(s: &str) -> bool {
    matches!(
        s,
        "con" | "prn" | "aux" | "nul"
            | "com1" | "com2" | "com3" | "com4" | "com5" | "com6" | "com7" | "com8" | "com9"
            | "lpt1" | "lpt2" | "lpt3" | "lpt4" | "lpt5" | "lpt6" | "lpt7" | "lpt8" | "lpt9"
    )
}

fn sanitize_segment(raw: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_sep = false;
        } else if (lower == '-' || lower == '_') && !out.is_empty() && !prev_sep {
            out.push(lower);
            prev_sep = true;
        } else if !out.is_empty() && !prev_sep {
            out.push('_');
            prev_sep = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    while out.ends_with('_') || out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() || is_windows_reserved(&out) {
        format!("_{out}")
    } else {
        out
    }
}

fn fnv1a_64(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for part in parts {
        for &b in *part {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

/// Directory storing per-character skill bindings JSON files:
/// `D2R_SETTINGS_DIR/character_bindings` when overridden (tests / isolated runs),
/// else `<settings_dir>/character_bindings` (`~/.d2r-client/character_bindings`,
/// matching `settings1300.json` / `options.json`).
pub fn bindings_dir() -> Option<PathBuf> {
    d2r_ui::options::store::file::settings_dir().map(|d| bindings_dir_for(&d, crate::ruleset::d2r()))
}

fn bindings_dir_for(settings: &Path, native: bool) -> PathBuf {
    // Use the immutable startup choice. Session capabilities can disappear during teardown.
    let dir = settings.join("character_bindings");
    if native { dir.join("d2r") } else { dir }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedSide {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedHotkey {
    pub skill: u16,
    pub side: SavedSide,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedHandSkill {
    pub skill: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterBindings {
    pub version: u32,
    pub realm: String,
    pub account: String,
    pub character: String,
    pub hotkeys: [Option<SavedHotkey>; HOTKEY_SLOTS],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_skill: Option<SavedHandSkill>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_skill: Option<SavedHandSkill>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValidatedRestore {
    pub hotkeys: Vec<(u8, SavedHotkey)>,
    pub left_skill: Option<SavedHandSkill>,
    pub right_skill: Option<SavedHandSkill>,
    pub rejected_slots: usize,
}

impl CharacterBindings {
    pub fn new(key: &CharacterKey) -> Self {
        Self {
            version: VERSION,
            realm: key.realm.clone(),
            account: key.account.clone(),
            character: key.character.clone(),
            hotkeys: [None; HOTKEY_SLOTS],
            left_skill: None,
            right_skill: None,
        }
    }

    pub fn load(key: &CharacterKey) -> Option<Self> {
        if !enabled() {
            return None;
        }
        let dir = bindings_dir()?;
        Self::load_from_dir(&dir, key)
    }

    pub fn load_from_dir(dir: &Path, key: &CharacterKey) -> Option<Self> {
        let path = dir.join(key.file_name());
        let bytes = std::fs::read(&path).ok()?;
        let parsed: Self = serde_json::from_slice(&bytes).ok()?;
        if parsed.version != VERSION {
            return None;
        }
        if !parsed.character.eq_ignore_ascii_case(&key.character)
            || !parsed.realm.eq_ignore_ascii_case(&key.realm)
            || !parsed.account.eq_ignore_ascii_case(&key.account)
        {
            return None;
        }
        Some(parsed)
    }

    pub fn save(&self, key: &CharacterKey) -> std::io::Result<PathBuf> {
        let dir = bindings_dir().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no settings dir"))?;
        self.save_to_dir(&dir, key)
    }

    /// Atomic write: creates `<dir>`, writes pretty JSON to `<file>.tmp.<pid>.<seq>`,
    /// syncs to disk, then replaces the target file.
    pub fn save_to_dir(&self, dir: &Path, key: &CharacterKey) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let target = dir.join(key.file_name());
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!("{}.tmp.{}.{seq}", key.file_name(), std::process::id()));
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
        }
        match std::fs::rename(&tmp, &target) {
            Ok(()) => Ok(target),
            Err(first_err) => {
                // On Windows `std::fs::rename` fails if the destination already exists on some filesystems.
                if target.exists() {
                    let _ = std::fs::remove_file(&target);
                    match std::fs::rename(&tmp, &target) {
                        Ok(()) => return Ok(target),
                        Err(e) => {
                            let _ = std::fs::remove_file(&tmp);
                            return Err(e);
                        }
                    }
                }
                let _ = std::fs::remove_file(&tmp);
                Err(first_err)
            }
        }
    }

    /// Filter saved hotkeys and active hand skills against server-confirmed owned/selectable skills.
    pub fn validate_restore(
        &self,
        is_valid: impl Fn(u16, Option<u32>, SavedSide) -> bool,
    ) -> ValidatedRestore {
        let mut out = ValidatedRestore::default();
        for (slot, entry) in self.hotkeys.iter().enumerate() {
            if let Some(hk) = *entry {
                if is_valid(hk.skill, hk.source, hk.side) {
                    out.hotkeys.push((slot as u8, hk));
                } else {
                    out.rejected_slots += 1;
                }
            }
        }
        if let Some(left) = self.left_skill {
            if is_valid(left.skill, left.source, SavedSide::Left) {
                out.left_skill = Some(left);
            } else {
                out.rejected_slots += 1;
            }
        }
        if let Some(right) = self.right_skill {
            if is_valid(right.skill, right.source, SavedSide::Right) {
                out.right_skill = Some(right);
            } else {
                out.rejected_slots += 1;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_tcpip_bindings_do_not_restore_or_replace_a_classic_namesake() {
        let key = CharacterKey::new("TCP/IP", "", "Hero").unwrap();
        let root = std::env::temp_dir().join(format!("d2r-bindings-isolation-{}-{}", std::process::id(), TMP_SEQ.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&root).unwrap();
        let classic = bindings_dir_for(&root, false);
        let native = bindings_dir_for(&root, true);
        assert_eq!(classic, root.join("character_bindings"));
        let mut original = CharacterBindings::new(&key);
        original.hotkeys[0] = Some(SavedHotkey { skill: 47, side: SavedSide::Right, source: None });
        original.right_skill = Some(SavedHandSkill { skill: 54, source: None });
        let path = original.save_to_dir(&classic, &key).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(CharacterBindings::load_from_dir(&native, &key), None);

        // Both characters could use the same skills, so validating ownership alone cannot isolate them.
        let mut other = CharacterBindings::new(&key);
        other.hotkeys[0] = Some(SavedHotkey { skill: 54, side: SavedSide::Right, source: None });
        other.right_skill = Some(SavedHandSkill { skill: 47, source: None });
        other.save_to_dir(&native, &key).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(CharacterBindings::load_from_dir(&classic, &key), Some(original));
        assert_eq!(CharacterBindings::load_from_dir(&native, &key), Some(other));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn filename_sanitization_prevents_traversal_reserved_names_and_collisions() {
        let k1 = CharacterKey::new("192.0.2.43", "../Admin\\Root", "CON").unwrap();
        let f1 = k1.file_name();
        assert!(!f1.contains('/') && !f1.contains('\\') && !f1.contains(".."), "unsafe filename: {f1}");
        assert!(f1.ends_with(".json"));
        assert!(!f1.starts_with("con."), "reserved name must be escaped: {f1}");

        let k2 = CharacterKey::new("192.0.2.43", "foo/bar", "Hero").unwrap();
        let k3 = CharacterKey::new("192.0.2.43", "foo_bar", "Hero").unwrap();
        assert_ne!(k2.file_name(), k3.file_name(), "distinct keys must not collide after sanitization");

        // Case-insensitive match for the same realm/account/character maps to the same file.
        let k4 = CharacterKey::new("192.0.2.43", "MvfPackA43b", "PackASorcB").unwrap();
        let k5 = CharacterKey::new("192.0.2.43", "mvfpacka43b", "packasorcb").unwrap();
        assert_eq!(k4.file_name(), k5.file_name());
        assert!(CharacterKey::new("r", "a", "   ").is_none());
    }

    #[test]
    fn atomic_save_reload_isolation_and_server_validation() {
        let dir = std::env::temp_dir().join(format!("d2r-char-bindings-r51-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let sorc_key = CharacterKey::new("192.0.2.43", "mvfpacka43b", "PackASorcB").unwrap();
        let pal_key = CharacterKey::new("192.0.2.43", "mvfpacka43b", "MovePaladin").unwrap();
        let new_key = CharacterKey::new("192.0.2.43", "mvfpacka43b", "FreshNewHero").unwrap();

        let mut sorc = CharacterBindings::new(&sorc_key);
        sorc.hotkeys[0] = Some(SavedHotkey { skill: 47, side: SavedSide::Right, source: None }); // Fire Ball
        sorc.hotkeys[1] = Some(SavedHotkey { skill: 54, side: SavedSide::Right, source: None }); // Teleport
        sorc.hotkeys[2] = Some(SavedHotkey { skill: 155, side: SavedSide::Right, source: Some(999) }); // Stale charged item
        sorc.hotkeys[3] = Some(SavedHotkey { skill: 54, side: SavedSide::Left, source: None }); // Teleport invalid on Left
        sorc.left_skill = Some(SavedHandSkill { skill: 47, source: None });
        sorc.right_skill = Some(SavedHandSkill { skill: 54, source: None });

        let path = sorc.save_to_dir(&dir, &sorc_key).unwrap();
        assert!(path.exists());
        // Overwrite atomically a second time to verify Windows replace works cleanly.
        sorc.hotkeys[4] = Some(SavedHotkey { skill: 42, side: SavedSide::Right, source: None }); // Static Field
        sorc.save_to_dir(&dir, &sorc_key).unwrap();

        // Reload Sorceress bindings and verify zero leakage to Paladin or FreshNewHero.
        let reloaded = CharacterBindings::load_from_dir(&dir, &sorc_key).expect("sorc bindings must reload");
        assert_eq!(reloaded, sorc);
        assert!(CharacterBindings::load_from_dir(&dir, &pal_key).is_none(), "char A must not leak onto char B");
        assert!(CharacterBindings::load_from_dir(&dir, &new_key).is_none(), "char A must not leak onto new char");

        // Validate against server-confirmed owned skills (Fire Ball 47 = left+right, Teleport 54 = right only, Static 42 = right only).
        let restored = reloaded.validate_restore(|skill, source, side| {
            if source.is_some() {
                return false; // stale charged item no longer equipped
            }
            match skill {
                47 => true,
                54 | 42 => side == SavedSide::Right,
                _ => false,
            }
        });
        assert_eq!(restored.hotkeys.len(), 3);
        assert_eq!(restored.hotkeys[0], (0, SavedHotkey { skill: 47, side: SavedSide::Right, source: None }));
        assert_eq!(restored.hotkeys[1], (1, SavedHotkey { skill: 54, side: SavedSide::Right, source: None }));
        assert_eq!(restored.hotkeys[2], (4, SavedHotkey { skill: 42, side: SavedSide::Right, source: None }));
        assert_eq!(restored.left_skill, Some(SavedHandSkill { skill: 47, source: None }));
        assert_eq!(restored.right_skill, Some(SavedHandSkill { skill: 54, source: None }));
        assert_eq!(restored.rejected_slots, 2, "stale charged item + invalid left Teleport must be rejected");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
