//! S2C 0x47 / 0x48. Each one makes the client re-check the equipped
//! items of one unit against its requirements. Items that fail are disabled (their stats come off the unit and the
//! unit is redrawn without them). Disabled items that pass again are enabled.
//!
//! The server owns the result: it runs the same check on its own unit and sends the stat totals. This module
//! reproduces the client's rule, so the presentation (equipment draw, inventory marks, Character damage sheet) can
//! show which equipped items currently give nothing. It is presentation only.
//!
//! Both packets are 11 bytes and identify the unit by type and GUID. Recheck players and
//! mercenaries (unit flag 9). Enable eligible inventory charms and leave other charms alone.
//! Scan body locations 0..=10 in order, skipping broken items. Disable failing items immediately
//! so later checks see reduced totals. Then re-enable qualifying items and apply their stats,
//! repeating while anything changes for at most 101 rounds.
//!
//! - Strength and dexterity must be positive and meet `reqstr` and `reqdex` adjusted by
//!   `item_req_percent`, minus 10 for ethereal items. Enabled items count toward their own requirements.
//! - Require identification, sufficient level (-1 means unrestricted), positive book quantity and
//!   matching item class. Act 5 mercenaries qualify as barbarians.
//! - Quivers require the matching launcher in the other hand (location 4 or 5).
//!   In itemtypes.txt, bowq / mboq require bow and xboq / mxbq require xbow.
//!
//! The requirement values themselves come from `item_requirements` (the tooltip lines); this module takes them
//! as inputs. Not modelled: set bonus lists (the caller gives each item's additions as they stand).
//!
//! S2C 0x7D carries owner type at byte 1, owner GUID at 2, item GUID at 6, flag at 10 and
//! a masked value at 14. Ignore missing items or owners (including type 6 with GUID -1).
//! For 0x100 a nonzero value marks the item broken. For 0x200 clear the broken flag regardless
//! of value. Either update triggers a recheck. Ignore other flags.
//!
//! Off switch: `D2R_CLIENT_EQUIP_RECHECK=0` (no recheck is queued; the 0x7D broken state is still kept).

use std::collections::BTreeSet;
use std::sync::OnceLock;

pub const OFF_ENV: &str = "D2R_CLIENT_EQUIP_RECHECK";
/// Recheck body locations 0 through 10.
pub const BODY_LOCATIONS: u8 = 11;
/// Limit repeated passes when enabling equipment.
pub const ENABLE_ROUNDS: u32 = 101;
/// Break and repair flags in 0x7D.
pub const FLAG_BROKEN: u32 = 0x100;
pub const FLAG_REPAIRED: u32 = 0x200;
/// The highest unit type (0 player .. 5 tile); 6 is "no unit".
const LAST_UNIT_TYPE: u8 = 5;
const RIGHT_ARM: u8 = 4;
const LEFT_ARM: u8 = 5;

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var(OFF_ENV).map_or(true, |v| v != "0"))
}

/// Broken state after 0x7D. `Some` requests a recheck of the owner’s equipped items.
pub fn repair_break(owner_type: u8, flag: u32, set: u32) -> Option<bool> {
    if owner_type > LAST_UNIT_TYPE {
        return None;
    }
    match flag {
        FLAG_BROKEN => Some(set != 0),
        FLAG_REPAIRED => Some(false),
        _ => None,
    }
}

/// The unit totals the check reads, or what one item adds to them while it is enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub strength: i32,
    pub dexterity: i32,
    pub level: i32,
}

impl Totals {
    fn add(&mut self, o: Totals, sign: i32) {
        self.strength += sign * o.strength;
        self.dexterity += sign * o.dexterity;
        self.level += sign * o.level;
    }
}

/// One equipped item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    /// Body location 0..=10.
    pub location: u8,
    pub item: u32,
    /// Strength and dexterity requirements with the percent and ethereal terms applied.
    pub strength: i32,
    pub dexterity: i32,
    /// The required level; None is the -1 "no requirement".
    pub level: Option<i32>,
    pub identified: bool,
    /// itemtypes.txt `Class` is empty or the unit's class.
    pub class_ok: bool,
    /// A book whose quantity is 0 or less.
    pub empty_book: bool,
    /// itemtypes.txt `Quiver` type codes of this item (empty: not a quiver).
    pub quiver_of: Vec<String>,
    /// Type codes this item is (with parents), for the other hand's quiver test.
    pub types: Vec<String>,
    /// What its stat lists add to the unit while enabled.
    pub adds: Totals,
    pub broken: bool,
    /// Its state before the recheck.
    pub disabled: bool,
}

/// The result of one recheck.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recheck {
    /// Items disabled after the recheck.
    pub disabled: BTreeSet<u32>,
    pub newly_disabled: Vec<u32>,
    pub enabled_again: Vec<u32>,
    /// The unit totals after the recheck.
    pub totals: Totals,
    /// Something changed: the unit is redrawn (player COF reload, mercenary monster message 7).
    pub redraw: bool,
}

/// Check the item against `totals`, including its own active stats.
pub fn meets(slot: &Slot, totals: Totals, slots: &[Slot]) -> bool {
    let stat = |have: i32, need: i32| have > 0 && have >= need;
    let level = slot.level.map_or(true, |need| totals.level >= need);
    let ok = stat(totals.strength, slot.strength) && stat(totals.dexterity, slot.dexterity) && level
        && slot.identified && !slot.empty_book && slot.class_ok;
    if !ok || slot.quiver_of.is_empty() {
        return ok;
    }
    // The other hand: location 4, or 5 when the quiver itself is at 4.
    let other = if slot.location == RIGHT_ARM { LEFT_ARM } else { RIGHT_ARM };
    slots.iter().find(|s| s.location == other)
        .is_some_and(|hand| hand.types.iter().any(|t| slot.quiver_of.iter().any(|q| q.eq_ignore_ascii_case(t))))
}

/// The 1.14d recheck of one unit. `totals`: the unit totals with every currently enabled item applied.
pub fn recheck(slots: &[Slot], totals: Totals) -> Recheck {
    let mut order: Vec<usize> = (0..slots.len()).filter(|&i| slots[i].location < BODY_LOCATIONS).collect();
    order.sort_by_key(|&i| slots[i].location);
    let mut disabled: Vec<bool> = slots.iter().map(|s| s.disabled).collect();
    let mut totals = totals;
    let mut out = Recheck::default();
    for &i in &order {
        if !slots[i].broken && !disabled[i] && !meets(&slots[i], totals, slots) {
            disabled[i] = true;
            totals.add(slots[i].adds, -1);
            out.newly_disabled.push(slots[i].item);
        }
    }
    for _ in 0..ENABLE_ROUNDS {
        let mut again = false;
        for &i in &order {
            if !slots[i].broken && disabled[i] && meets(&slots[i], totals, slots) {
                disabled[i] = false;
                totals.add(slots[i].adds, 1);
                out.enabled_again.push(slots[i].item);
                again = true;
            }
        }
        if !again {
            break;
        }
    }
    out.redraw = !out.newly_disabled.is_empty() || !out.enabled_again.is_empty();
    out.disabled = order.iter().filter(|&&i| disabled[i]).map(|&i| slots[i].item).collect();
    out.totals = totals;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(location: u8, item: u32, strength: i32, adds: i32) -> Slot {
        Slot {
            location,
            item,
            strength,
            dexterity: 0,
            level: None,
            identified: true,
            class_ok: true,
            adds: Totals { strength: adds, ..Totals::default() },
            ..Slot::default()
        }
    }
    const T: Totals = Totals { strength: 50, dexterity: 20, level: 30 };

    #[test]
    fn wire_equip_recheck_follows_the_client_passes() {
        // An enabled item keeps itself: 50 strength includes its own +10, requirement 45.
        assert!(recheck(&[slot(1, 1, 45, 10)], T).disabled.is_empty());
        // Pass 1 is in location order with the totals lowered at once: the helm (1) needs 50 and goes; its +10 comes
        // off (40), so the armor (3) needing 45 also goes. Pass 2 enables neither at 40.
        let r = recheck(&[slot(3, 3, 45, 0), slot(1, 1, 51, 10)], T);
        assert_eq!((r.newly_disabled.clone(), r.disabled.len(), r.totals.strength), (vec![1, 3], 2, 40));
        assert!(r.enabled_again.is_empty() && r.redraw);
        // Pass 2 chains: a disabled ring (6, needs 55) comes back after a disabled belt (8, needs 50, +10) does.
        let mut ring = slot(6, 6, 55, 0);
        ring.disabled = true;
        let mut belt = slot(8, 8, 50, 10);
        belt.disabled = true;
        let r = recheck(&[ring, belt], T);
        assert_eq!((r.enabled_again, r.totals.strength, r.disabled.len()), (vec![8, 6], 60, 0), "belt first round, ring second");
        // Broken items are never touched; strength 0 fails even a 0 requirement.
        let mut broken = slot(2, 2, 999, 0);
        broken.broken = true;
        assert!(recheck(&[broken], T).disabled.is_empty());
        assert_eq!(recheck(&[slot(2, 2, 0, 0)], Totals { strength: 0, ..T }).newly_disabled, [2]);
        // Level, identification, class and empty books.
        let mut s = slot(1, 1, 0, 0);
        s.level = Some(31);
        assert_eq!(recheck(&[s.clone()], T).newly_disabled, [1]);
        s.level = None;
        for f in [|s: &mut Slot| s.identified = false, |s: &mut Slot| s.class_ok = false, |s: &mut Slot| s.empty_book = true] {
            let mut t = s.clone();
            f(&mut t);
            assert_eq!(recheck(&[t], T).newly_disabled, [1]);
        }
        // A quiver needs its launcher in the other hand (4 <-> 5).
        let mut quiver = slot(5, 5, 0, 0);
        quiver.quiver_of = vec!["bow".into()];
        assert_eq!(recheck(&[quiver.clone()], T).newly_disabled, [5], "no launcher");
        let mut bow = slot(4, 4, 0, 0);
        bow.types = vec!["bow".into(), "miss".into(), "weap".into()];
        assert!(recheck(&[bow.clone(), quiver.clone()], T).disabled.is_empty());
        let mut xbow = bow.clone();
        xbow.types = vec!["xbow".into()];
        assert_eq!(recheck(&[xbow, quiver], T).newly_disabled, [5], "wrong launcher");
        // Locations past 10 (the swap arms) are not walked.
        assert!(recheck(&[slot(11, 11, 999, 0)], T).disabled.is_empty());
        // Check 0x7D with a masked flag, zero, repair, absent owner and unrelated flags.
        assert_eq!(repair_break(0, 0x100, 0x100), Some(true));
        assert_eq!(repair_break(0, 0x100, 0), Some(false));
        assert_eq!(repair_break(1, 0x200, 0x200), Some(false));
        assert_eq!(repair_break(0, 0x200, 0), Some(false));
        assert_eq!(repair_break(6, 0x100, 0x100), None, "owner type 6: no unit");
        assert_eq!(repair_break(0, 0x10, 0x10), None);
    }
}
