//! Release gate runs near the A* range limit.
//!
//! The server's player path (`path::player_path`) takes A* only when the target is within 18 sub-tiles
//! (`dx^2 + dy^2 <= 18^2`); farther, it has Toward alone. The route picks as leg the farthest route cell that the
//! planned path reaches from the confirmed cell, but the movement lane plans each send from the drawn hero's start
//! sub-tile, which runs ahead of the 0x96. From there a leg just past the A* radius is Toward only: the lane sends the
//! path's end on a wall, the server walks back, the drawn start comes back into range and the next send is the leg
//! again (`move-flip`). This is not a unit block (`gate_block::unit_block`: walls, not units).
//!
//! [`edge_leg`] tests a far leg from the cells the drawn hero passes first on the leg's own path (within
//! [`EDGE_AHEAD`] of the confirmed cell) and from the lane's drawn start cells. When the confirmed cell reaches the
//! leg and one of those does not, the step runs instead to the farthest cell of that path, beyond the look-ahead, that
//! the planner reaches from the confirmed cell and every test cell. `D2R_GATE_EDGE=0` turns the change
//! off (the test is still logged).

use d2r_game::click_path::WalkPlanner;

/// The look-ahead on the leg's path (Chebyshev sub-tiles from the confirmed cell).
pub const EDGE_AHEAD: u32 = 4;
/// Only legs farther than this are tested (`gate_approach::FLIP_LEG`, the gate's `move-flip` reach).
pub const EDGE_LEG: u32 = crate::gate_approach::FLIP_LEG;
/// Player walk mask used by `play::movement` (`WALK_PATH_MASK`).
pub const WALK_MASK: u16 = 0x1c09;

pub fn edge_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_GATE_EDGE").map_or(true, |v| v.trim() != "0"))
}

fn cheb(a: [u16; 2], b: [u16; 2]) -> u32 {
    (i32::from(a[0]) - i32::from(b[0])).unsigned_abs().max((i32::from(a[1]) - i32::from(b[1])).unsigned_abs())
}

/// A far leg that a cell ahead of the confirmed one does not reach ([`edge_leg`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeLeg {
    /// First tested cell from which the planned path misses the leg.
    pub from: [u16; 2],
    /// The run target instead: a cell of the leg's path reached from the confirmed cell and every tested cell. None:
    /// no such cell beyond the look-ahead (the leg is sent as before).
    pub run: Option<[u16; 2]>,
}

/// Whether the player path (`mask`, no units) from `from` ends on `to` (one sub-tile of slack, as
/// `gate_block::sidestep`). None when `from` is closed for the player pattern (the lane starts elsewhere).
fn reaches(planner: &WalkPlanner, from: [u16; 2], to: [u16; 2], mask: u16) -> Option<bool> {
    let p = planner.server_path_units(from, to, mask, &[])?;
    Some(cheb(p.points.last().copied().unwrap_or(from), to) <= 1)
}

/// The sub-tiles along the polyline `from`, `points...` (one per Chebyshev step, `from` left out).
pub fn cells_along(from: [u16; 2], points: &[[u16; 2]]) -> Vec<[u16; 2]> {
    let mut out = Vec::new();
    let mut a = from;
    for &b in points {
        let (dx, dy) = (i32::from(b[0]) - i32::from(a[0]), i32::from(b[1]) - i32::from(a[1]));
        let n = dx.abs().max(dy.abs());
        for k in 1..=n {
            let c = [
                (i32::from(a[0]) as f32 + dx as f32 * k as f32 / n as f32).round() as i32,
                (i32::from(a[1]) as f32 + dy as f32 * k as f32 / n as f32).round() as i32,
            ];
            let (Ok(x), Ok(y)) = (u16::try_from(c[0]), u16::try_from(c[1])) else { continue };
            if out.last() != Some(&[x, y]) {
                out.push([x, y]);
            }
        }
        a = b;
    }
    out
}

/// The edge test of a run leg (module note): `confirmed` the confirmed cell, `starts` the lane's drawn start cells,
/// `leg` the route's leg, `mask` the walk mask. None when the leg is near, the confirmed cell does not reach it (not
/// this case), or every tested cell reaches it.
pub fn edge_leg(planner: &WalkPlanner, confirmed: [u16; 2], starts: &[[u16; 2]], leg: [u16; 2], mask: u16) -> Option<EdgeLeg> {
    if cheb(confirmed, leg) <= EDGE_LEG || reaches(planner, confirmed, leg, mask) != Some(true) {
        return None;
    }
    let path = planner.server_path_units(confirmed, leg, mask, &[])?;
    let along = cells_along(confirmed, &path.points);
    let mut tested: Vec<[u16; 2]> = along.iter().copied().take_while(|&c| cheb(c, confirmed) <= EDGE_AHEAD).collect();
    for &s in starts {
        if s != confirmed && !tested.contains(&s) {
            tested.push(s);
        }
    }
    // closed cells (None) are not start cells of the lane
    tested.retain(|&c| reaches(planner, c, c, mask).is_some());
    let from = tested.iter().copied().find(|&c| reaches(planner, c, leg, mask) == Some(false))?;
    let run = along
        .iter()
        .rev()
        .copied()
        .filter(|&c| c != leg && cheb(c, confirmed) > EDGE_AHEAD)
        .find(|&c| reaches(planner, confirmed, c, mask) == Some(true) && tested.iter().all(|&t| reaches(planner, t, c, mask) == Some(true)));
    Some(EdgeLeg { from, run })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::play::movement::{MovementLane, Velocities};
    use d2_gs::d2gs::{Position, WorldEvent};
    use d2_gs::movement::MoveCommand;
    use std::sync::Arc;

    const MASK: u16 = WALK_MASK;
    const ME: u32 = 7;
    const CHARSTATS_TXT: &str = "class\tWalkVelocity\tRunVelocity\nAmazon\t6\t9\nSorceress\t6\t9\nNecromancer\t6\t9\nPaladin\t6\t9\nBarbarian\t6\t9\nExpansion\t\t\nDruid\t6\t9\nAssassin\t6\t9\n";

    /// Simplified Rogue Encampment entrance with act origin (6100, 4960). The palisade rows
    /// y 4996..=5000 closed for x <= 6144 and x >= 6160 (the entrance x 6145..=6159); south of it a corridor whose only
    /// pattern-free row is y 5002 (rows from 5004 closed, x <= 6129 closed), so the hero runs along y 5002 as live.
    fn camp() -> WalkPlanner {
        let (w, h) = (80u32, 50u32);
        let origin = [6100i64, 4960i64];
        let mut flags = vec![0u16; (w * h) as usize];
        let mut close = |x: i64, y: i64| {
            let (cx, cy) = (x - origin[0], y - origin[1]);
            if (0..i64::from(w)).contains(&cx) && (0..i64::from(h)).contains(&cy) {
                flags[(cy * i64::from(w) + cx) as usize] = MASK;
            }
        };
        for y in 4996..=5000 {
            for x in (6100..=6144).chain(6160..=6179) {
                close(x, y);
            }
        }
        for y in 5001..=5003 {
            for x in 6100..=6129 {
                close(x, y);
            }
        }
        for y in 5004..=5009 {
            for x in 6100..=6179 {
                close(x, y);
            }
        }
        let grid = d2r_game::walkability::CollisionGrid { width: w, height: h, flags, known: vec![1; (w * h) as usize], sha256: String::new() };
        WalkPlanner { grid: Arc::new(grid), origin }
    }

    const LEG: [u16; 2] = [6138, 4985];

    #[test]
    fn the_leg_leaves_the_source_astar_three_cells_ahead() {
        let p = camp();
        // the confirmed cells of the live row reach the leg (A* through the entrance) ...
        for x in [6136u16, 6137, 6138, 6139, 6140, 6141, 6142, 6143] {
            assert_eq!(reaches(&p, [x, 5002], LEG, MASK), Some(true), "from ({x}, 5002)");
        }
        // ... the drawn start 6 east of the leg does not: 6^2 + 17^2 = 325 > 18^2, Toward only, it stops at the palisade
        assert_eq!(reaches(&p, [6144, 5002], LEG, MASK), Some(false));
        let end = p.server_path_units([6144, 5002], LEG, MASK, &[]).and_then(|q| q.points.last().copied());
        assert!(end.is_none_or(|e| e[1] >= 5001), "the Toward path ends under the palisade: {end:?}");
    }

    #[test]
    fn a_leg_on_the_astar_edge_runs_to_a_path_cell_every_start_reaches() {
        let p = camp();
        let confirmed = [6140, 5002];
        let e = edge_leg(&p, confirmed, &[], LEG, MASK).expect("an edge leg");
        let run = e.run.expect("a shorter run on the leg's path");
        assert!(cheb(run, confirmed) > EDGE_AHEAD && run != LEG, "{e:?}");
        for x in 6136u16..=6144 {
            assert_eq!(reaches(&p, [x, 5002], run, MASK), Some(true), "{run:?} from ({x}, 5002)");
        }
        println!("edge {e:?}; from 6145/6146: {:?} {:?}", reaches(&p, [6145, 5002], run, MASK), reaches(&p, [6146, 5002], run, MASK));
        // the drawn start cells count too: from 6136 the look-ahead (6137..6140) reaches the leg, the drawn 6144 does not
        assert_eq!(edge_leg(&p, [6136, 5002], &[], LEG, MASK), None);
        assert!(edge_leg(&p, [6136, 5002], &[[6144, 5002]], LEG, MASK).is_some_and(|e| e.from == [6144, 5002] && e.run.is_some()));
        // a near leg, a leg every look-ahead cell reaches, and a leg the confirmed cell does not reach are left alone
        assert_eq!(edge_leg(&p, confirmed, &[], [6146, 4996], MASK), None);
        assert_eq!(edge_leg(&p, [6150, 5002], &[], [6152, 4985], MASK), None);
        assert_eq!(edge_leg(&p, [6131, 5002], &[], LEG, MASK), None);
        let along = cells_along([10, 10], &[[13, 10], [13, 8]]);
        assert_eq!(along, vec![[11, 10], [12, 10], [13, 10], [13, 9], [13, 8]]);
    }

    fn lane(p: &WalkPlanner) -> MovementLane {
        let mut l = MovementLane::new(Some(Velocities::parse(CHARSTATS_TXT).unwrap()), true, false);
        l.set_context(Some(1), true);
        l.planner = Some(p.clone());
        l
    }

    fn sent_from(p: &WalkPlanner, at: [u16; 2], target: [u16; 2]) -> Option<[u16; 2]> {
        let mut l = lane(p);
        let at = Position { x: at[0], y: at[1] };
        l.observe(&WorldEvent::WalkVerified { position: at, stamina: 1, target_offset: [0, 0] }, Some(at), Some(ME), 0);
        match l.request_move(Position { x: target[0], y: target[1] }, true, Some(ME), Some(at), 100) {
            Ok(MoveCommand::Run(q) | MoveCommand::Walk(q)) => Some([q.x, q.y]),
            _ => None,
        }
    }

    #[test]
    fn the_lane_sends_the_edge_run_whole_from_every_drawn_start() {
        let p = camp();
        // the lane of today's tree, standing on each cell of the live row: the old leg flips at 6144 (the leg, then the path's end
        // on the palisade)
        let old: Vec<_> = (6136u16..=6146).map(|x| (x, sent_from(&p, [x, 5002], LEG))).collect();
        println!("old leg {LEG:?}: {old:?}");
        assert_eq!(sent_from(&p, [6140, 5002], LEG), Some(LEG));
        assert_ne!(sent_from(&p, [6144, 5002], LEG), Some(LEG), "the lane cuts the leg from the drawn start 6144");
        let run = edge_leg(&p, [6140, 5002], &[], LEG, MASK).and_then(|e| e.run).expect("edge run");
        for x in 6136u16..=6144 {
            assert_eq!(sent_from(&p, [x, 5002], run), Some(run), "the edge run {run:?} from ({x}, 5002)");
        }
    }
}
