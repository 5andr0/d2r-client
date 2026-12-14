//! clientwire W1.8: the right-click on a transmogrify item (client 0x4C, `WireCommand::Transmogrify`).
//!
//! Check an owned bag item with an empty cursor before ordinary 0x20 use. If its installed row
//! has `Transmogrify` set, send the five-byte 0x4C with the item id without an inventory delay.
//! The server uses `TMogType` and stack bounds `TMogMin`..`TMogMax`, then replies with 0x3F.
//! Wait for authoritative item updates. The client omits the interruptibility check.
//!
//! Installed misc.txt marks eleven `body` items (`hrt`..`spe`), all with `spawnable` and `useable` 0.
//! Weapons and armor have no matching rows. Retail parity remains tentative. Cursor type 8
//! (item id or -1) has no known trigger and is unsupported.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use super::commands::WireCommand;
use super::Wire;
use crate::live_items::{LiveItems, Place};
use crate::presentation::Location;
use crate::world::ClientWorld;

/// The installed item tables with a `Transmogrify` column.
pub const ITEM_TABLES: [&str; 3] = ["data/global/excel/misc.txt", "data/global/excel/weapons.txt", "data/global/excel/armor.txt"];

/// Item codes whose installed row has `Transmogrify` 1.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransmogCodes(pub BTreeSet<String>);

impl TransmogCodes {
    /// Adds one table's rows. A table without the column adds nothing (the game reads a missing number as 0).
    pub fn add(&mut self, text: &str) -> Result<(), String> {
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().ok_or("empty item table")?.split('\t').collect();
        let col = |name: &str| header.iter().position(|h| h.trim().eq_ignore_ascii_case(name));
        let code = col("code").ok_or("item table has no code")?;
        let Some(flag) = col("Transmogrify") else { return Ok(()) };
        for line in lines {
            let cells: Vec<&str> = line.split('\t').collect();
            if cells.get(flag).map(|c| c.trim()) == Some("1") {
                if let Some(c) = cells.get(code).map(|c| c.trim().to_ascii_lowercase()).filter(|c| !c.is_empty()) {
                    self.0.insert(c);
                }
            }
        }
        Ok(())
    }

    /// The installed tables, read once; None (logged once) when one cannot be read.
    pub fn installed() -> Option<&'static TransmogCodes> {
        static CODES: OnceLock<Option<TransmogCodes>> = OnceLock::new();
        let files = d2r_assets::gamefiles::active()?;
        CODES
            .get_or_init(|| {
                let mut codes = TransmogCodes::default();
                for path in ITEM_TABLES {
                    let read = files.read(path).map_err(|e| format!("{path}: {e}"));
                    if let Err(e) = read.and_then(|b| codes.add(&String::from_utf8_lossy(&b))) {
                        eprintln!("clientwire: {e}; no transmogrify right-click");
                        return None;
                    }
                }
                Some(codes)
            })
            .as_ref()
    }

    pub fn contains(&self, code: &str) -> bool {
        self.0.contains(&code.trim().to_ascii_lowercase())
    }
}

/// live_items.rs HOOK: whether the installed row of `code` has `Transmogrify` (false when the tables are not read).
pub fn is_transmogrify(code: &str) -> bool {
    TransmogCodes::installed().is_some_and(|c| c.contains(code))
}

/// The classic right-click rule for item `id` against `codes` (module notes).
pub fn right_click(items: &LiveItems, codes: &TransmogCodes, id: u32) -> Option<WireCommand> {
    if items.cursor().is_some() {
        return None;
    }
    let item = items.get(id)?;
    if item.place == Place::Cursor || !matches!(items.panel_location(item), Some(Location::Bag { .. })) {
        return None;
    }
    let code = item.code.as_ref()?;
    codes.contains(code.as_str()).then_some(WireCommand::Transmogrify { item: Some(id) })
}

impl Wire {
    /// play.rs HOOK in the `UseItem` arm: the 0x4C for a transmogrify item, or None for the 0x20 planner.
    pub fn transmogrify_use(&self, world: &ClientWorld, id: u32) -> Option<WireCommand> {
        right_click(&world.items, TransmogCodes::installed()?, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_transmogrify_codes_read_the_column() {
        let mut c = TransmogCodes::default();
        c.add("name\tcode\tuseable\tTransmogrify\tTMogType\nHeart\thrt\t0\t1\thpo\nHealing Potion\thp1\t1\t\t\nEye\teyz \t0\t1\tmpo\n").unwrap();
        c.add("name\tcode\nShort Sword\tssd\n").unwrap();
        assert!(c.add("").is_err());
        assert_eq!(c.0.iter().map(String::as_str).collect::<Vec<_>>(), ["eyz", "hrt"]);
        assert!(c.contains("HRT ") && !c.contains("hp1") && !c.contains("ssd"));
    }

    #[test]
    fn wire_transmogrify_installed_marks_the_body_parts() {
        let _ = d2r_assets::gamefiles::require();
        let codes = TransmogCodes::installed().expect("installed item tables");
        for code in ["hrt", "brz", "jaw", "eyz", "hrn", "tal", "fng", "qll", "sol", "scz", "spe"] {
            assert!(codes.contains(code), "{code}");
        }
        assert!(!codes.contains("hp1") && !codes.contains("box"));
    }
}
