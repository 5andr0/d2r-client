//! S2C 0x11, an overlay the server plays once on a unit (the hit overlays:
//! life and mana steal, double damage, Energy Shield and Frozen Armor hits, fire hits).
//!
//! The eight-byte 0x11 frame contains a u8 unit type, u32 GUID and u16 overlay id.
//! Require a known unit and an id within overlay.txt. Play once (type 2), replacing the same id.
//! Overlay 151 (`steallife`) uses sound 396 (`impact_steal_life`), and 152 (`stealmana`) uses
//! 397 (`impact_steal_mana`). `D2R_CLIENT_UNIT_OVERLAYS=0` disables the cues.

use std::sync::OnceLock;

use d2_gs::d2gs_messages::ServerOwnerLayout;

use super::state_cues::{known, Known};
use super::state_overlays::{OverlayRef, OverlayRows};
use super::Facts;

pub const OFF_ENV: &str = "D2R_CLIENT_UNIT_OVERLAYS";
pub const OPCODE: u8 = 0x11;
/// Overlay rows with associated sounds.
pub const HEALING: u16 = 26;
pub const STEAL_LIFE: u16 = 151;
pub const STEAL_MANA: u16 = 152;
pub const VAMPIRE_STEAL: u16 = 168;
pub const NPC_HEAL_SOUND: &str = "npc_heal";
pub const STEAL_LIFE_SOUND: &str = "impact_steal_life";
pub const STEAL_MANA_SOUND: &str = "impact_steal_mana";

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var(OFF_ENV).map_or(true, |v| v != "0"))
}

/// One 0x11 the client accepted, before the overlay row is resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitOverlay {
    pub unit: (u8, u32),
    pub overlay: u16,
    /// sounds.txt row to play on the unit.
    pub sound: Option<&'static str>,
}

/// A resolved 0x11 for the drawer: play `overlay` once on `unit`, and `sound` on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitOverlayCue {
    pub unit: (u8, u32),
    pub overlay: OverlayRef,
    pub sound: Option<&'static str>,
}

/// The frame's fields, or None for a frame of another id or size (the d2-proto catalogue layout).
pub fn parse(frame: &[u8]) -> Option<(u8, u32, u16)> {
    match ServerOwnerLayout::decode(frame).ok()? {
        ServerOwnerLayout::UnitOverlay(m) => Some((m.unit_type, m.unit_id, m.overlay)),
        _ => None,
    }
}

#[derive(Default)]
pub struct UnitOverlays {
    pub pending: Vec<UnitOverlay>,
    /// Frames dropped by the original's checks (unknown unit, id outside the table).
    pub dropped: u32,
    pub off: bool,
}

impl UnitOverlays {
    /// `rows`: the overlay.txt row count (None: not installed, the id check is skipped).
    pub fn on_frame(&mut self, frame: &[u8], facts: &Facts<'_>, remote_player: impl Fn(u32) -> bool, rows: Option<usize>) -> bool {
        let Some((unit_type, unit_id, overlay)) = parse(frame) else { return false };
        let known = known(facts, unit_type, unit_id, remote_player(unit_id));
        if known == Known::No || rows.is_some_and(|n| usize::from(overlay) >= n) {
            self.dropped += 1;
            return false;
        }
        if self.off {
            return false;
        }
        let sound = match overlay {
            HEALING => Some(NPC_HEAL_SOUND),
            STEAL_LIFE | VAMPIRE_STEAL => Some(STEAL_LIFE_SOUND),
            STEAL_MANA => Some(STEAL_MANA_SOUND),
            _ => None,
        };
        self.pending.push(UnitOverlay { unit: (unit_type, unit_id), overlay, sound });
        true
    }
}

/// Resolves the pending cues (an id without a row is dropped and returned in `missing`).
pub fn resolve(pending: Vec<UnitOverlay>, rows: &OverlayRows, missing: &mut Vec<u16>) -> Vec<UnitOverlayCue> {
    pending
        .into_iter()
        .filter_map(|p| match rows.by_wire_id(p.overlay) {
            Some(overlay) => Some(UnitOverlayCue { unit: p.unit, overlay, sound: p.sound }),
            None => {
                missing.push(p.overlay);
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::ClientWorld;

    fn frame(t: u8, id: u32, overlay: u16) -> Vec<u8> {
        [&[OPCODE, t][..], &id.to_le_bytes(), &overlay.to_le_bytes()].concat()
    }

    #[test]
    fn wire_unit_overlay_follows_unit_do_overlay() {
        let mut world = ClientWorld::new("Sage");
        world.player_id = Some(1);
        let facts = Facts { world: &world, now_ms: 0 };
        let mut u = UnitOverlays::default();
        assert_eq!(parse(&frame(0, 1, 151)), Some((0, 1, 151)));
        assert_eq!(parse(&[OPCODE, 0, 1]), None);
        // The own player: life steal + town heal with their sounds; another player in view: mana steal; an unknown unit: dropped.
        assert!(u.on_frame(&frame(0, 1, HEALING), &facts, |_| false, Some(400)));
        assert!(u.on_frame(&frame(0, 1, STEAL_LIFE), &facts, |_| false, Some(400)));
        assert!(u.on_frame(&frame(0, 9, STEAL_MANA), &facts, |id| id == 9, Some(400)));
        assert!(u.on_frame(&frame(0, 1, VAMPIRE_STEAL), &facts, |_| false, Some(400)));
        assert!(u.on_frame(&frame(0, 1, 54), &facts, |_| false, Some(400)));
        assert!(!u.on_frame(&frame(0, 7, 54), &facts, |_| false, Some(400)));
        assert!(!u.on_frame(&frame(1, 3, 54), &facts, |_| false, Some(400)), "an unknown monster");
        // An id outside overlay.txt is dropped.
        assert!(!u.on_frame(&frame(0, 1, 400), &facts, |_| false, Some(400)));
        assert_eq!(u.dropped, 3);
        let p = |unit, overlay, sound| UnitOverlay { unit, overlay, sound };
        assert_eq!(
            u.pending,
            [
                p((0, 1), HEALING, Some(NPC_HEAL_SOUND)),
                p((0, 1), STEAL_LIFE, Some(STEAL_LIFE_SOUND)),
                p((0, 9), STEAL_MANA, Some(STEAL_MANA_SOUND)),
                p((0, 1), VAMPIRE_STEAL, Some(STEAL_LIFE_SOUND)),
                p((0, 1), 54, None),
            ]
        );
        // AUTHORED overlay.txt (rows 0..2): the id names its own row (no 1ofN pick); ids 151 / 152 / 168 have no row here.
        let txt = "overlay	*ID	Character	1ofN
null	0	common	1
hit	1	common	2
hit2	2	common	1
";
        let rows = OverlayRows::parse(txt.as_bytes()).unwrap();
        assert_eq!(rows.by_id(2).map(|r| r.name), Some("hit2".to_string()));
        assert_eq!(rows.len(), 3);
        u.pending.push(p((1, 4), 2, None));
        let mut missing = Vec::new();
        let cues = resolve(std::mem::take(&mut u.pending), &rows, &mut missing);
        assert_eq!(cues.len(), 1);
        assert_eq!((cues[0].unit, cues[0].overlay.id, cues[0].overlay.path.as_str()), ((1, 4), 2, "data/hd/overlays/common/hit2.json"));
        assert_eq!(missing, [HEALING, STEAL_LIFE, STEAL_MANA, VAMPIRE_STEAL, 54]);
        // The off switch: accepted, no cue.
        let mut off = UnitOverlays { off: true, ..Default::default() };
        assert!(!off.on_frame(&frame(0, 1, 54), &facts, |_| false, Some(400)) && off.pending.is_empty());

        // Compiled wire ID resolution skips Expansion divider rows and resolves declared *IDs (e.g. Apocalypse 296).
        let exp_txt = "overlay\t*ID\tCharacter\t1ofN\nnull\t0\tcommon\t1\nExpansion\txxx\t\t\napocalypse\t296\tcommon\t1\n";
        let exp_rows = OverlayRows::parse(exp_txt.as_bytes()).unwrap();
        let mut exp_missing = Vec::new();
        let exp_cues = resolve(vec![p((1, 7), 296, None)], &exp_rows, &mut exp_missing);
        assert!(exp_missing.is_empty());
        assert_eq!(exp_cues.len(), 1);
        assert_eq!(
            (exp_cues[0].overlay.id, exp_cues[0].overlay.name.as_str(), exp_cues[0].overlay.path.as_str()),
            (296, "apocalypse", "data/hd/overlays/common/apocalypse.json")
        );
    }

    #[test]
    #[ignore = "requires installed D2R 3.4 game files (D2R_GAME_FILES)"]
    fn installed_wire_0x11_apocalypse_overlay_296_resolves_to_apocalypse() {
        d2r_assets::gamefiles::require();
        let rows = OverlayRows::installed().expect("installed overlay.txt");
        let mut missing = Vec::new();
        let cues = resolve(
            vec![UnitOverlay { unit: (1, 10), overlay: 296, sound: None }],
            rows,
            &mut missing,
        );
        assert!(missing.is_empty(), "missing: {missing:?}");
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].overlay.id, 296);
        assert_eq!(cues[0].overlay.name, "apocalypse");
        assert_eq!(cues[0].overlay.path, "data/hd/overlays/common/apocalypse.json");
    }
}
