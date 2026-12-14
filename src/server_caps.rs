//! panels: D2R panel features that a legacy 1.14d server cannot back, gated by a server capability.
//!
//! HOST POLICY (connected client; the game server owns items, gold and travel):
//! - Only a negotiated D2R session can publish a Terror Zone snapshot. The connected HUD, entry banner
//!   and waypoint list share one immutable snapshot per frame. The dump preview has separate waypoint flags.
//! - The Shared stash pages and the Gems / Materials / Runes tabs are D2R features. The 1.14d server keeps one
//!   personal stash grid (0x77 16 / 0x4F); it has no shared pages, no per-page messages and no advanced stash
//!   counts. A local-only shared stash file cannot hold real items: the server owns every item, and a local copy
//!   could not be moved into a game. The safe option is applied: the tabs are drawn from the installed layout but
//!   stay disabled, and their content is never shown, until a server announces the capability.
//! - No 1.14d message announces these capabilities. The dump test enables them only for preview frames.
//!
//! Server support each one needs (not on 1.14d):
//! - terror zones: the active terror zone set per difficulty (level ids) and its change notice;
//! - shared stash: the account's shared pages (count, items per page), a page select and item moves between a page
//!   and the inventory / personal stash, and the shared gold balance with its deposit / withdraw;
//! - gems, materials, runes: per-code stack counts of the account's advanced stash, add (from the cursor or the
//!   inventory) and withdraw-one requests, and the tab's Horadric Cube area if it is used there.

use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use d2_gs::d2r::CAP_TERROR_ZONES;

/// The presentation subset of one full server update. Keep the wire order for grouped HUD names.
/// The wire view retains the full announcement. Its UTC deadline can retire this display,
/// but only another server update can select new levels.
#[derive(Debug, PartialEq, Eq)]
pub struct TerrorGame {
    /// (levels.txt Id, displayed level) for each confirmed area.
    pub(crate) active: Vec<(u32, i32)>,
}

impl TerrorGame {
    pub(crate) fn contains(&self, level: u16) -> bool {
        self.active.iter().any(|&(id, _)| id == u32::from(level))
    }
}

#[derive(Default)]
struct TerrorState {
    current: Option<TimedZone>,
}

struct TimedZone {
    expires_at: u64,
    game: Arc<TerrorGame>,
}

fn unix_seconds() -> Option<u64> {
    SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|t| t.as_secs())
}

/// The server's exclusive end is in UTC seconds. Zero has no deadline.
/// A local offset, an offline calendar slot or the elapsed game time cannot extend it.
fn unexpired(expires_at: u64, clock: impl FnOnce() -> Option<u64>) -> bool {
    expires_at == 0 || clock().is_some_and(|now| now < expires_at)
}

impl TerrorState {
    fn reset(&mut self) {
        self.current = None;
    }

    fn replace(&mut self, d2r: bool, caps: u32, active: &[(u32, i32)], expires_at: u64, clock: impl FnOnce() -> Option<u64>) -> bool {
        if !d2r || caps & CAP_TERROR_ZONES == 0 {
            return false;
        }
        // E0 is a full replacement. Even an already expired update retires the preceding display.
        self.current = (!active.is_empty() && unexpired(expires_at, clock)).then(|| TimedZone {
            expires_at,
            game: Arc::new(TerrorGame { active: active.to_vec() }),
        });
        true
    }

    fn snapshot(&mut self, d2r: bool, caps: u32, clock: impl FnOnce() -> Option<u64>) -> Option<Arc<TerrorGame>> {
        let zone = self.current.as_ref()?;
        if !d2r || caps & CAP_TERROR_ZONES == 0 || !unexpired(zone.expires_at, clock) {
            // Retire under the same lock as replacement. A clock rollback cannot revive a retired slot.
            self.reset();
            return None;
        }
        Some(Arc::clone(&zone.game))
    }
}

static TERROR: Mutex<TerrorState> = Mutex::new(TerrorState { current: None });

/// The wire owner passes decoded levels (empty for disabled / empty updates) and the original UTC expiry.
pub fn replace_terror_zones(active: &[(u32, i32)], expires_at: u64) -> bool {
    TERROR.lock().is_ok_and(|mut state| {
        state.replace(crate::ruleset::d2r(), crate::ruleset::negotiated_caps(), active, expires_at, unix_seconds)
    })
}

/// Unconditional, including teardown after the negotiated capability bits have already been cleared.
pub fn reset_terror_zones() {
    if let Ok(mut state) = TERROR.lock() {
        state.reset();
    }
}

/// One decision for all three consumers of a rendered frame, even without a new wire publication.
pub fn terror_game() -> Option<Arc<TerrorGame>> {
    let d2r = crate::ruleset::d2r();
    if !d2r {
        return None;
    }
    TERROR.lock().ok()?.snapshot(d2r, crate::ruleset::negotiated_caps(), unix_seconds)
}

/// The panel capabilities a server announced (all off by default and on 1.14d).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerCaps {
    /// Dump preview flags by waypoint index. Connected play projects the confirmed level IDs instead.
    pub terror_zones: Vec<bool>,
    /// Shared stash pages the server keeps; 0: no shared stash.
    pub shared_stash_pages: u8,
    /// Advanced stash counts (gems, materials, runes) by item code; None: not supported.
    pub advanced_stash: Option<Vec<(String, u32)>>,
    /// The shared stash's gold; None: not known (not drawn).
    pub shared_stash_gold: Option<u32>,
    /// The advanced stash's cube area is open (the player has a Horadric Cube). UNRESOLVED whether a host derives it
    /// from the player's confirmed items or from its advanced stash answer.
    pub advanced_cube: bool,
}

static CAPS: RwLock<ServerCaps> = RwLock::new(ServerCaps {
    terror_zones: Vec::new(),
    shared_stash_pages: 0,
    advanced_stash: None,
    shared_stash_gold: None,
    advanced_cube: false,
});

/// The current capabilities (a copy).
pub fn caps() -> ServerCaps {
    CAPS.read().map(|c| c.clone()).unwrap_or_default()
}

/// Replace the announced capabilities (a server that supports them; the dump preview).
#[allow(dead_code)] // no 1.14d message sets them (module note)
pub fn set(caps: ServerCaps) {
    if let Ok(mut c) = CAPS.write() {
        *c = caps;
    }
}

#[cfg(test)]
mod tz_check_final;

#[cfg(test)]
mod tests {
    use super::*;

    fn no_clock() -> Option<u64> {
        panic!("no UTC read for idle, denied or unlimited displays")
    }

    #[test]
    fn terror_requires_both_gates_and_replaces_the_whole_snapshot() {
        let mut state = TerrorState::default();
        let cap = CAP_TERROR_ZONES;
        for (d2r, caps) in [(false, cap), (true, 0), (true, !cap)] {
            assert!(!state.replace(d2r, caps, &[(2, 91)], 0, no_clock));
            assert!(state.snapshot(true, cap, no_clock).is_none());
        }
        let first = [(34, 91), (35, 92)];
        assert!(state.replace(true, cap, &first, 0, no_clock));
        let frame = state.snapshot(true, cap, no_clock).unwrap();
        assert!(state.snapshot(false, cap, no_clock).is_none());
        assert!(state.replace(true, cap, &first, 0, no_clock));
        assert!(state.snapshot(true, 0, no_clock).is_none());
        assert!(state.snapshot(true, cap, no_clock).is_none(), "a grant needs a new packet");
        assert!(state.replace(true, cap, &[(2, 67)], 0, no_clock));
        assert_eq!(frame.active, first, "a rotation cannot mutate an in-flight frame");
        assert_eq!(state.snapshot(true, cap, no_clock).unwrap().active, [(2, 67)]);
        assert!(state.replace(true, cap, &[], 0, no_clock));
        assert!(state.snapshot(true, cap, no_clock).is_none());
        assert!(state.replace(true, cap, &first, 0, no_clock));
        state.reset();
        assert!(state.snapshot(true, cap, no_clock).is_none(), "new session");
    }

    #[test]
    fn classic_cannot_publish_terror_levels() {
        assert!(!replace_terror_zones(&[(2, 87)], 0));
        assert!(terror_game().is_none());
    }

    #[test]
    fn terror_expiry_exclusive_even_without_a_packet_or_after_clock_rollback() {
        let mut state = TerrorState::default();
        let cap = CAP_TERROR_ZONES;
        let end = u64::from(u32::MAX) + 71;
        assert!(state.replace(true, cap, &[(35, 91)], end, || Some(end - 2)));
        let frame = state.snapshot(true, cap, || Some(end - 1)).unwrap();
        assert!(frame.contains(35));
        assert!(state.snapshot(true, cap, || Some(end)).is_none());
        assert!(state.snapshot(true, cap, || Some(end - 1)).is_none());
        assert!(frame.contains(35), "the previous frame keeps its coherent snapshot");
        assert!(state.replace(true, cap, &[(3, 73)], 0, no_clock));
        assert!(state.snapshot(true, cap, no_clock).unwrap().contains(3));
        assert!(state.replace(true, cap, &[(35, 91)], end, || Some(end + 1)));
        assert!(state.snapshot(true, cap, no_clock).is_none(), "late replacement still clears");
    }

    #[cfg(d2r_private_overlay)]
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/_hook_server_caps_tests.rs"));

    #[test]
    fn terror_expiry_changes_with_identical_levels_and_never_uses_a_relative_timeout() {
        let mut state = TerrorState::default();
        let cap = CAP_TERROR_ZONES;
        let levels = [(19, 32), (2, 32)];
        assert!(state.replace(true, cap, &levels, 120, || Some(119)));
        assert!(state.replace(true, cap, &levels, 300, || Some(119)));
        assert_eq!(state.snapshot(true, cap, || Some(120)).unwrap().active, levels);
        assert!(state.replace(true, cap, &levels, 121, || Some(120)));
        assert!(state.snapshot(true, cap, || Some(121)).is_none());
        assert!(state.replace(true, cap, &levels, u64::MAX, || Some(122)));
        assert!(state.snapshot(true, cap, || Some(u64::MAX - 1)).is_some());
        assert!(state.replace(true, cap, &levels, 0, no_clock));
        assert!(state.snapshot(true, cap, || Some(u64::MAX)).is_some());
        assert!(state.replace(true, cap, &[], 300, no_clock));
        assert!(state.snapshot(true, cap, no_clock).is_none());
        assert!(state.replace(true, cap, &levels, 300, || Some(180)));
        assert!(state.snapshot(true, cap, || None).is_none(), "no valid UTC clock");
    }

    #[cfg(feature = "world")]
    #[test]
    fn terror_expiry_during_an_installed_slot_does_not_select_an_offline_replacement() {
        use d2r_map::generation::automap::TerrorZones;
        use d2r_ui::assets::{Files, GameReader};

        d2r_assets::gamefiles::require();
        let reader = GameReader::new().expect("installed files");
        let bytes = reader.read("data/hd/global/excel/desecratedzones.json").unwrap();
        let calendar = TerrorZones::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
        let config = calendar.configs.iter().find(|c| c.slot(c.start + 1).is_some()).expect("installed UTC slot");
        let start = u64::try_from(config.start).unwrap();
        let cap = CAP_TERROR_ZONES;
        let mut state = TerrorState::default();
        // The announced end is earlier than the installed slot's end, independent of the host time zone.
        assert!(state.replace(true, cap, &[(35, 91)], start + 1, || Some(start)));
        assert!(state.snapshot(true, cap, || Some(start)).unwrap().contains(35));
        assert!(state.snapshot(true, cap, || Some(start + 1)).is_none());
        assert!(state.snapshot(true, cap, || Some(start + 3600)).is_none());
    }

    #[test]
    fn capabilities_are_off_by_default() {
        let c = ServerCaps::default();
        assert!(c.terror_zones.is_empty() && c.shared_stash_pages == 0 && c.advanced_stash.is_none());
    }
}
