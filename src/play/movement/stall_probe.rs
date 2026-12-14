//! CPU replay of camp roof runs (0x03) on the stamped collision grid. Supply the grid from
//! the engine probe (`D2R_STALL_DUMP`) via `D2R_STALL_GRID`. The ignored test fails
//! without it. Check for repeated short moves when a route leg stalls at a wall.
use super::*;
use std::sync::Arc;

const ME: u32 = 7;
const SORC: u8 = 1;
const CHARSTATS_TXT: &str = "class\tWalkVelocity\tRunVelocity\nAmazon\t6\t9\nSorceress\t6\t9\nNecromancer\t6\t9\nPaladin\t6\t9\nBarbarian\t6\t9\nExpansion\t\t\nDruid\t6\t9\nAssassin\t6\t9\n";

fn at(x: u16, y: u16) -> Position {
    Position { x, y }
}

fn load() -> d2r_game::click_path::WalkPlanner {
    let path = std::env::var_os("D2R_STALL_GRID").expect("D2R_STALL_GRID");
    let b = std::fs::read(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    let (w, h) = (u(0), u(4));
    let origin = [i64::from(u(8) as i32), i64::from(u(12) as i32)];
    let flags: Vec<u16> = b[16..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(flags.len(), (w * h) as usize);
    let grid = d2r_game::walkability::CollisionGrid { width: w, height: h, flags, known: vec![1; (w * h) as usize], sha256: String::new() };
    d2r_game::click_path::WalkPlanner { grid: Arc::new(grid), origin }
}

fn lane(planner: &d2r_game::click_path::WalkPlanner) -> MovementLane {
    let mut l = MovementLane::new(Some(Velocities::parse(CHARSTATS_TXT).unwrap()), true, false);
    l.set_context(Some(SORC), true);
    l.planner = Some(planner.clone());
    l
}

fn verify(l: &mut MovementLane, p: Position, now: u64) {
    l.observe(&WorldEvent::WalkVerified { position: p, stamina: 1, target_offset: [0, 0] }, Some(p), Some(ME), now);
}

fn send(l: &mut MovementLane, target: Position, confirmed: Position, now: u64) -> String {
    match l.request_move(target, true, Some(ME), Some(confirmed), now) {
        Ok(c) => format!("{c:?} (drawn {:?})", l.request_focus(now)),
        Err(e) => format!("refused {e:?}"),
    }
}

#[test]
#[ignore = "reads a camp grid dump outside git (D2R_STALL_GRID)"]
fn gate_roof1_lane_sends() {
    let planner = load();
    println!("lane: strict {} reach {} range_from_drawn {}", strict_on(), command_reach(), range_from_drawn());
    // standing requests
    for (from, to) in [(at(5855, 5735), at(5816, 5739)), (at(5855, 5735), at(5623, 5743)), (at(5848, 5735), at(5831, 5739)), (at(5848, 5733), at(5831, 5739)), (at(5848, 5735), at(5623, 5743))] {
        let mut l = lane(&planner);
        verify(&mut l, from, 0);
        let s = send(&mut l, to, from, 100);
        println!("standing at {from:?} -> {to:?}: {s}");
    }
    // the live order: the roof box first (no route answer yet), then the route leg while the first run is drawn
    for delay in [0u64, 100, 200, 300, 400, 600, 800] {
        let mut l = lane(&planner);
        let from = at(5855, 5735);
        verify(&mut l, from, 0);
        let a = send(&mut l, at(5623, 5743), from, 100);
        let b = send(&mut l, at(5816, 5739), from, 100 + delay);
        println!("live order, leg after {delay} ms: box -> {a}; leg [5816, 5739] -> {b}");
    }
    // the stuck phase: confirmed at (5848, 5735) after the first leg, then the leg [5831, 5739] repeated
    for (first, stand) in [(at(5848, 5735), at(5848, 5735)), (at(5848, 5733), at(5848, 5733))] {
        let mut l = lane(&planner);
        verify(&mut l, at(5855, 5735), 0);
        let _ = send(&mut l, first, at(5855, 5735), 100);
        verify(&mut l, stand, 1000);
        let mut out = Vec::new();
        for k in 0..4u64 {
            out.push(send(&mut l, at(5831, 5739), stand, 1500 + k * 700));
        }
        println!("stuck phase after a run to {first:?}, confirmed {stand:?}: leg [5831, 5739] -> {out:?}");
    }
    // stall fix: the legs of the route with the leg reach within the lane's reach (d2r-game
    // `client_route::LEG_REACH`), planned from the cell the lane stands on (`ROUTE_FRESH` 0), are run whole
    let mut fixed = Vec::new();
    for (stand, leg) in [(at(5855, 5735), at(5825, 5739)), (at(5848, 5735), at(5831, 5739)), (at(5848, 5733), at(5832, 5739))] {
        let mut l = lane(&planner);
        verify(&mut l, stand, 0);
        let s = send(&mut l, leg, stand, 100);
        println!("fixed route leg at {stand:?} -> {leg:?}: {s}");
        fixed.push((stand, leg, s.starts_with(&format!("Run({leg:?})"))));
    }
    // the live start: the box before the window's first answer runs to the wall face (5848, 5733); the route planned
    // there gives the leg [5832, 5739]
    {
        let mut l = lane(&planner);
        verify(&mut l, at(5855, 5735), 0);
        let a = send(&mut l, at(5623, 5743), at(5855, 5735), 100);
        verify(&mut l, at(5848, 5733), 1000);
        let b = send(&mut l, at(5832, 5739), at(5848, 5733), 1100);
        println!("live start, fixed: box -> {a}; at (5848, 5733) leg [5832, 5739] -> {b}");
        fixed.push((at(5848, 5733), at(5832, 5739), b.starts_with("Run(Position { x: 5832, y: 5739 })")));
    }
    assert!(fixed.iter().all(|f| f.2), "stall: a fixed route leg was not run whole: {fixed:?}");
}
