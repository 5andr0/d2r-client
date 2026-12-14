//! CPU replay of camp entrance runs (0x03) on the stamped collision grid. Supply the grid
//! from the engine probe (`D2R_HOME_DUMP`) via `D2R_HOME_GRID`. The ignored test fails
//! without it. Check for alternating targets when 0x96 confirmations stop near the entrance.
use super::*;
use std::sync::Arc;

const ME: u32 = 7;
const SORC: u8 = 1;
const CHARSTATS_TXT: &str = "class\tWalkVelocity\tRunVelocity\nAmazon\t6\t9\nSorceress\t6\t9\nNecromancer\t6\t9\nPaladin\t6\t9\nBarbarian\t6\t9\nExpansion\t\t\nDruid\t6\t9\nAssassin\t6\t9\n";

fn at(x: u16, y: u16) -> Position {
    Position { x, y }
}

fn load() -> d2r_game::click_path::WalkPlanner {
    let path = std::env::var_os("D2R_HOME_GRID").expect("D2R_HOME_GRID");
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

fn send(l: &mut MovementLane, target: Position, confirmed: Position, now: u64) -> (Option<Position>, String) {
    match l.request_move(target, true, Some(ME), Some(confirmed), now) {
        Ok(c) => {
            let p = match c {
                MoveCommand::Run(p) | MoveCommand::Walk(p) => Some(p),
                _ => None,
            };
            (p, format!("{c:?} (drawn {:?})", l.request_focus(now)))
        }
        Err(e) => (None, format!("refused {e:?}")),
    }
}

/// Returns to an earlier, different send in a row of sends (the gate's `move-flip` count).
fn returns(sent: &[Option<Position>]) -> usize {
    let mut seen: Vec<Option<Position>> = Vec::new();
    let mut n = 0;
    for (k, s) in sent.iter().enumerate() {
        if k > 0 && sent[k - 1] != *s && seen.contains(s) {
            n += 1;
        }
        if !seen.contains(s) {
            seen.push(*s);
        }
    }
    n
}

#[test]
#[ignore = "reads a camp grid dump outside git (D2R_HOME_GRID)"]
fn gate_home_lane_sends() {
    let planner = load();
    let leg = at(6138, 4985);
    // standing requests from the logged cells and the cells the drawn hero passed
    for from in [at(6136, 5002), at(6137, 5002), at(6138, 5002), at(6139, 5002), at(6140, 5002)] {
        let mut l = lane(&planner);
        verify(&mut l, from, 0);
        println!("standing at {from:?} -> {leg:?}: {}", send(&mut l, leg, from, 100).1);
    }
    // the source path from start cells near the stop (the lane's model without units)
    for c in [[6136u16, 5002u16], [6137, 5002], [6138, 5002], [6139, 5002], [6140, 5002], [6138, 5001], [6139, 5001]] {
        let r = planner.server_object_walk(c, [6138, 4985], WALK_PATH_MASK, WALK_PATH_MASK, &[], 2304, None, None);
        println!("model from {c:?}: {:?}", r.map(|(p, s)| (p.route, p.reached, p.points, s)));
    }
    // the live order: the run east toward [6146, 4996], the 0x96 (6137, 5002), then the leg [6138, 4985] repeated every
    // `gap` ms with the 0x96 (6140, 5002) after the first; `pending` adds the old route-pending send of the far target
    // (6124, 4925) between the first two requests.
    let mut rows = Vec::new();
    for pending in [true, false] {
        for gap in [150u64, 200, 270, 350] {
            let mut l = lane(&planner);
            verify(&mut l, at(6123, 5002), 0);
            let _ = send(&mut l, at(6146, 4996), at(6123, 5002), 100);
            verify(&mut l, at(6137, 5002), 1700);
            let mut now = 1800;
            let mut sent = Vec::new();
            let mut text = Vec::new();
            if pending {
                let (p, t) = send(&mut l, at(6124, 4925), at(6137, 5002), now);
                text.push(format!("far {t}"));
                let _ = p;
                now += gap;
            }
            let mut confirmed = at(6137, 5002);
            for k in 0..12u64 {
                if k == 1 {
                    confirmed = at(6140, 5002);
                    verify(&mut l, confirmed, now - gap / 2);
                }
                let (p, t) = send(&mut l, leg, confirmed, now);
                sent.push(p);
                text.push(t);
                now += gap;
            }
            let n = returns(&sent);
            println!("live order, pending {pending}, gap {gap} ms: {n} returns; sends {text:?}");
            rows.push((pending, gap, n));
        }
    }
    println!("rows (route-pending send, gap, returns): {rows:?}");
}
