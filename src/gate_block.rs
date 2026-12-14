//! Handle blocking units during release gate approach steps.
//!
//! The player's walk mask 0x1c09 includes unit presence (0x1000). A nearby pack can truncate a
//! planned run at the hero's own cell. Since the gate script never fights, retrying the same 0x03
//! can leave the hero stationary until the pack moves or dies.
//!
//! **Answer.** [`unit_block`] proves the block on the lane's plan grid: the server path to the run leg ends
//! within [`BLOCK_NEAR`] of the confirmed cell with the live units in the collision, and more than
//! [`BLOCK_LEG`] away without them. After [`BLOCK_TICKS`] such ticks on one cell, [`EscapeWatch`] has the
//! step escape once, waits for the confirmed cell to change (or [`ESCAPE_WAIT_MS`]) and runs on:
//! - out of town with Teleport 54 on the right hand (the gate hero's restored binding): one Teleport hop along the
//!   route;
//! - in town (no Teleport there) or without it: a sidestep run ([`sidestep`]) to a nearby sub-tile the server
//!   path with the units does reach, the one closest to the leg's goal. Even a stationary hireling
//!   on the next diagonal subtile can block the hero in town.
//!
//! At most [`ESCAPE_CAP`] escapes per step; after that the step runs as before. `scripts/release_gate.py` keeps
//! counting identical no-move run legs across the escape lines, so an escape that does not move the hero still fails
//! the gate as `move-loop`. `D2R_GATE_UNIT_ESCAPE=0` turns the escape off (the probe is still logged).

use d2r_game::click_path::WalkPlanner;

/// A send this close to the confirmed cell moves nothing (Chebyshev sub-tiles; `release_gate.py` MOVE_LOOP_NEAR).
pub const BLOCK_NEAR: u32 = 2;
/// The path without the units must lead farther than this (`release_gate.py` MOVE_LOOP_LEG).
pub const BLOCK_LEG: u32 = 8;
/// Proven blocked ticks on one confirmed cell before an escape (the gate's `move-loop` fails at 10 sends).
pub const BLOCK_TICKS: u32 = 3;
/// Escapes per approach step.
pub const ESCAPE_CAP: u32 = 6;
/// How long an escape waits for the confirmed cell to change before the step runs again.
pub const ESCAPE_WAIT_MS: u64 = 1500;
/// The confirmed cell moved this far: the escape landed. A sidestep goes at least this far.
pub const ESCAPE_MOVED: u32 = 3;
/// Sidestep radii (Chebyshev sub-tiles around the confirmed cell) and directions per ring.
pub const SIDESTEP_RADII: [i32; 3] = [4, 6, 8];
pub const SIDESTEP_DIRS: usize = 16;

pub fn escape_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_GATE_UNIT_ESCAPE").map_or(true, |v| v.trim() != "0"))
}

fn near_filter(units: &[([u16; 2], bool)], cell: [u16; 2]) -> Vec<([u16; 2], bool)> {
    units.iter().copied().filter(|&(at, big)| {
        let d = (i32::from(at[0]) - i32::from(cell[0])).abs() + (i32::from(at[1]) - i32::from(cell[1])).abs();
        d > if big { 2 } else { 1 }
    }).collect()
}

fn cheb(a: [u16; 2], b: [u16; 2]) -> u32 {
    (i32::from(a[0]) - i32::from(b[0])).unsigned_abs().max((i32::from(a[1]) - i32::from(b[1])).unsigned_abs())
}

/// A run leg the live units keep from leaving the confirmed cell ([`unit_block`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitBlock {
    /// Units in the collision (after the lane's own filter of units on the start cell).
    pub units: usize,
    /// Where the server path ends with them, and without them.
    pub with: [u16; 2],
    pub without: [u16; 2],
    /// The nearest unit cells (at most three), for the log.
    pub nearest: Vec<[u16; 2]>,
}

/// Whether the units' presence is what keeps a run from `cell` toward `goal` (act sub-tiles) on the confirmed cell:
/// the server path (`server_path_units` with the walk mask `mask`) ends within [`BLOCK_NEAR`] of `cell` with
/// `units` in the collision and more than [`BLOCK_LEG`] from it without them. Units within one sub-tile (two for a
/// big one) of `cell` are left out, as the lane's `server_route_walk` does. None when not blocked by units, or
/// when the grid has no answer.
pub fn unit_block(planner: &WalkPlanner, cell: [u16; 2], goal: [u16; 2], mask: u16, units: &[([u16; 2], bool)]) -> Option<UnitBlock> {
    let mut units = near_filter(units, cell);
    if units.is_empty() || cheb(cell, goal) <= BLOCK_LEG {
        return None;
    }
    let end = |units: &[([u16; 2], bool)]| planner.server_path_units(cell, goal, mask, units).map(|p| p.points.last().copied().unwrap_or(cell));
    let without = end(&[])?;
    if cheb(without, cell) <= BLOCK_LEG {
        return None; // walls, not units
    }
    let with = end(&units)?;
    if cheb(with, cell) > BLOCK_NEAR {
        return None;
    }
    units.sort_by_key(|(at, _)| cheb(*at, cell));
    Some(UnitBlock { units: units.len(), with, without, nearest: units.iter().take(3).map(|(at, _)| *at).collect() })
}

/// The sidestep of an escape without Teleport (module note): of the sub-tiles on rings [`SIDESTEP_RADII`] around
/// `cell` ([`SIDESTEP_DIRS`] directions each), one the server path with `units` (filtered as in
/// [`unit_block`]) reaches (its end within one sub-tile of it) at least [`ESCAPE_MOVED`] from `cell`; of those
/// the one whose path end is closest to `goal`, then the nearer ring. None when no ring sub-tile is reachable.
pub fn sidestep(planner: &WalkPlanner, cell: [u16; 2], goal: [u16; 2], mask: u16, units: &[([u16; 2], bool)]) -> Option<[u16; 2]> {
    let units = near_filter(units, cell);
    let mut best: Option<(u32, i32, [u16; 2])> = None;
    for r in SIDESTEP_RADII {
        for k in 0..SIDESTEP_DIRS {
            let a = k as f32 * std::f32::consts::TAU / SIDESTEP_DIRS as f32;
            let (x, y) = (i32::from(cell[0]) + (r as f32 * a.cos()).round() as i32, i32::from(cell[1]) + (r as f32 * a.sin()).round() as i32);
            let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else { continue };
            let to = [x, y];
            let Some(path) = planner.server_path_units(cell, to, mask, &units) else { continue };
            let end = path.points.last().copied().unwrap_or(cell);
            if cheb(end, to) > 1 || cheb(end, cell) < ESCAPE_MOVED {
                continue;
            }
            let key = (cheb(end, goal), r, end);
            if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                best = Some(key);
            }
        }
    }
    best.map(|b| b.2)
}

/// What an approach tick does ([`EscapeWatch::note`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escape {
    /// Send the run leg.
    Run,
    /// An escape was cast from `from`; send nothing until the confirmed cell changes.
    Wait { from: (u16, u16), since: u64 },
    /// Escape number `nth` (1-based): a Teleport hop or a sidestep (module note).
    Escape { nth: u32 },
}

/// The escape state of one approach step (module note).
#[derive(Debug, Default)]
pub struct EscapeWatch {
    key: Option<&'static str>,
    cell: Option<(u16, u16)>,
    blocked: u32,
    escapes: u32,
    pending: Option<((u16, u16), u64)>,
}

impl EscapeWatch {
    /// One approach tick of step `name` at the confirmed cell `here`: `blocked` when [`unit_block`] proved the leg
    /// blocked by units this tick, `can` when the escape switch is on.
    pub fn note(&mut self, name: &'static str, here: (u16, u16), blocked: bool, can: bool, now: u64) -> Escape {
        if self.key != Some(name) {
            *self = Self { key: Some(name), ..Self::default() };
        }
        if let Some((from, since)) = self.pending {
            let moved = cheb([from.0, from.1], [here.0, here.1]) >= ESCAPE_MOVED;
            if !moved && now.saturating_sub(since) < ESCAPE_WAIT_MS {
                return Escape::Wait { from, since };
            }
            self.pending = None;
        }
        if !blocked {
            self.blocked = 0;
            self.cell = Some(here);
            return Escape::Run;
        }
        self.blocked = if self.cell == Some(here) { self.blocked + 1 } else { 1 };
        self.cell = Some(here);
        if can && self.blocked >= BLOCK_TICKS && self.escapes < ESCAPE_CAP {
            self.escapes += 1;
            self.blocked = 0;
            self.pending = Some((here, now));
            return Escape::Escape { nth: self.escapes };
        }
        Escape::Run
    }

    /// The caller had no escape to send after [`Escape::Escape`]: no wait for a landing.
    pub fn cancel(&mut self) {
        self.pending = None;
    }

    /// The escapes cast in the current step.
    pub fn escapes(&self) -> u32 {
        self.escapes
    }
}

/// The Teleport target of an escape when the window's route gives no hop: the run leg `leg`, clipped to `reach`
/// (Chebyshev) along the straight line from `here` (the first route leg is a straight walkable line).
pub fn clip_hop(here: (u16, u16), leg: (u16, u16), reach: i32) -> (u16, u16) {
    let (dx, dy) = (i32::from(leg.0) - i32::from(here.0), i32::from(leg.1) - i32::from(here.1));
    let d = dx.abs().max(dy.abs());
    if d <= reach {
        return leg;
    }
    let f = reach as f32 / d as f32;
    ((i32::from(here.0) + (dx as f32 * f).round() as i32).clamp(0, 65535) as u16, (i32::from(here.1) + (dy as f32 * f).round() as i32).clamp(0, 65535) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An open 80 x 80 plan grid at act origin (5000, 5000) (the way `play::movement` tests build one).
    fn planner() -> WalkPlanner {
        let (w, h) = (80u32, 80u32);
        let grid = d2r_game::walkability::CollisionGrid { width: w, height: h, flags: vec![0; (w * h) as usize], known: vec![1; (w * h) as usize], sha256: String::new() };
        WalkPlanner { grid: std::sync::Arc::new(grid), origin: [5000, 5000] }
    }

    #[test]
    fn a_wall_of_units_across_the_leg_is_a_unit_block() {
        let p = planner();
        let here = [5040, 5040];
        // A line of units across the whole grid north of the hero, three sub-tiles off it (outside the lane's start filter).
        let units: Vec<_> = (5000..5080).map(|x| ([x, 5037], false)).collect();
        let b = unit_block(&p, here, [5040, 5010], 0x1c09, &units);
        let b = b.expect("blocked by units");
        assert!(cheb(b.without, here) > BLOCK_LEG, "{b:?}");
        assert!(cheb(b.with, here) <= BLOCK_NEAR, "{b:?}");
        assert_eq!(b.nearest.len(), 3);
        // No units: not a unit block; the units out of the way: not one either.
        assert_eq!(unit_block(&p, here, [5040, 5010], 0x1c09, &[]), None);
        let aside: Vec<_> = (5000..5010).map(|y| ([5070, y], false)).collect();
        assert_eq!(unit_block(&p, here, [5040, 5010], 0x1c09, &aside), None);
        // A short leg is never one (the move-loop rule needs a leg farther than BLOCK_LEG).
        assert_eq!(unit_block(&p, here, [5040, 5034], 0x1c09, &units), None);
    }

    #[test]
    fn escapes_wait_for_the_landing_and_stop_at_the_cap() {
        let mut w = EscapeWatch::default();
        let a = (100, 100);
        assert_eq!(w.note("s", a, true, true, 0), Escape::Run);
        assert_eq!(w.note("s", a, true, true, 300), Escape::Run);
        assert_eq!(w.note("s", a, true, true, 600), Escape::Escape { nth: 1 });
        // No landing yet: wait, then run again after the wait.
        assert_eq!(w.note("s", a, true, true, 900), Escape::Wait { from: a, since: 600 });
        assert_eq!(w.note("s", a, true, true, 600 + ESCAPE_WAIT_MS), Escape::Run);
        // A landing ends the wait at once; an unblocked tick resets the row.
        assert_eq!(w.note("s", a, true, true, 2200), Escape::Run);
        assert_eq!(w.note("s", a, true, true, 2500), Escape::Escape { nth: 2 });
        assert_eq!(w.note("s", (120, 100), false, true, 2600), Escape::Run);
        // Switched off: never an escape.
        let mut n = EscapeWatch::default();
        for t in 0..20 {
            assert_eq!(n.note("s", a, true, false, t * 300), Escape::Run);
        }
        // The cap.
        let mut c = EscapeWatch::default();
        let mut casts = 0;
        for t in 0..200u64 {
            if let Escape::Escape { .. } = c.note("s", a, true, true, t * 2000) {
                casts += 1;
            }
        }
        assert_eq!(casts, ESCAPE_CAP);
        // A new step starts a new row.
        assert_eq!(c.note("t", a, true, true, 0), Escape::Run);
        assert_eq!(c.escapes(), 0);
    }

    #[test]
    fn a_hireling_on_the_diagonal_gives_a_sidestep() {
        let p = planner();
        let here = [5040, 5040];
        let goal = [5070, 5040];
        // A short wall of units east of the hero: the run east is blocked, a sidestep around it is not.
        let units: Vec<_> = (5036..5045).map(|y| ([5043, y], false)).collect();
        let s = sidestep(&p, here, goal, 0x1c09, &units).expect("a sidestep");
        assert!(cheb(s, here) >= ESCAPE_MOVED, "{s:?}");
        let end = p.server_path_units(here, s, 0x1c09, &units).unwrap().points.last().copied().unwrap();
        assert!(cheb(end, s) <= 1, "{s:?} {end:?}");
        // Units all around the hero two sub-tiles out (a closed ring, outside the start filter): no sidestep.
        let ring: Vec<_> = (5038..=5042).flat_map(|i| [([i, 5038], false), ([i, 5042], false), ([5038, i], false), ([5042, i], false)]).collect();
        assert_eq!(sidestep(&p, here, goal, 0x1c09, &ring), None);
    }

    #[test]
    fn clip_hop_keeps_the_reach() {
        assert_eq!(clip_hop((100, 100), (110, 120), 24), (110, 120));
        assert_eq!(clip_hop((100, 100), (100, 148), 24), (100, 124));
        assert_eq!(clip_hop((100, 100), (52, 124), 24), (76, 112));
    }
}
