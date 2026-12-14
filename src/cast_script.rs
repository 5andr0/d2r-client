//! An unattended cast run for live tests (`D2R_CLIENT_CAST_SCRIPT`), off unless set.
//!
//! `D2R_CLIENT_CAST_SCRIPT=36,38,39,40` casts each listed skill with the right hand, in order, through the
//! window's own path. An entry with an `h` suffix (`41h`) keeps the right button held for [`HOLD_MS`] after the press:
//! the window's held frames at the same point, then the release (`casts` step 5). Each skill is selected with 0x3C, and the cast is a `casts` press with the guard and the
//! presentation. The target is a ground point six subtiles east and three south of the confirmed player position.
//! `D2R_CLIENT_CAST_SCRIPT_DUMP=<dir>` also writes PNG frames of the presented world before and after each cast.
//! The run starts once the window reports the world resident and the avatar drawn (`CastFeed::ready`), then sends
//! Leave and ends the session, which closes the window.
//! `D2R_CLIENT_CAST_SCRIPT_LEVEL=<level id>` first takes the town waypoint there, because most skills cannot be
//! cast in town (skills.txt `InTown`). The route runs to the Act 1 town waypoint (object 119, from its 0x51) with
//! client 0x04 (run to the unit); a player path stops at the face of an obstacle, so when two runs make no progress
//! it sidesteps eight subtiles to alternating sides with 0x03. Then it operates it (0x13 through `WaypointGuard::interact`), waits for the server's 0x63 menu and travels
//! with the window's own `WaypointTravel` action (0x49, the guard checks the menu history). It waits until the
//! world confirms the level, then waits for the world to be ready again before the casts.
//! `D2R_CLIENT_CAST_SCRIPT_HUNT=<subtiles>` waits before the first select until a living monster other than the
//! player's hydras is within that many subtiles: it runs to the nearest one it sees, else explores in growing legs
//! east, south, west and north (AUTHORED test route; [`HUNT_TIMEOUT_MS`] then casts anyway). Hydra and Thunder Storm
//! only act on targets the server picks, so their live checks need monsters near.
//! `D2R_CLIENT_CAST_SCRIPT_LINGER_MS=<ms>` stays that long after the last cast before Leave (default 1500 ms) and
//! dumps a frame every [`LINGER_DUMP_MS`] (`zz-<ms>.png`), for server events that come later (strikes, pet attacks).
//! `D2R_CLIENT_CAST_SCRIPT=watch` observes a two-client run without casting. It
//! walks out and hunts like a caster, then lingers; every cast of another player the server publishes (0x4C, 0x4D,
//! 0x73) is one log line and frames at [`DUMPS_MS`] after it (`other-<n>-<skill>-<ms>.png`).
//! This is a test driver only: every server answer (0x23 select, 0x95 mana, 0x5A refusal) is logged by the normal
//! session code, and the driver decides nothing from it.

use std::path::PathBuf;

use crate::casts::{CastAim, CastFeed};

pub const ENV: &str = "D2R_CLIENT_CAST_SCRIPT";
pub const DUMP_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_DUMP";
const SELECT_TO_CAST_MS: u64 = 800;
/// An unconfirmed select is sent again after this long, at most [`RESELECTS`] times; then the cast goes.
const RESELECT_MS: u64 = 2500;
const RESELECTS: u8 = 3;
const DUMPS_MS: [u64; 4] = [250, 600, 1100, 1800];
const CAST_TO_NEXT_MS: u64 = 2800;
// Extra Meteor frame requests in milliseconds after the local press.
const METEOR_PAIR_DUMPS_MS: &[u64] = &[250, 320, 360, 600, 1100, 1800, 2560, 2600, 2640, 2680, 2720, 2760, 2800, 3000];
const READY_HOLD_MS: u64 = 3000;
const READY_TIMEOUT_MS: u64 = 300_000;
const OFFSET: [i32; 2] = [6, 3];
/// `D2R_CLIENT_CAST_SCRIPT_GROUND_OFFSET=<dx>,<dy>` replaces the ground target offset
/// ([`OFFSET`], subtiles from the confirmed player position).
pub const OFFSET_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_GROUND_OFFSET";
fn ground_offset() -> [i32; 2] {
    std::env::var(OFFSET_ENV)
        .ok()
        .and_then(|v| {
            let (a, b) = v.split_once(',')?;
            Some([a.trim().parse().ok()?, b.trim().parse().ok()?])
        })
        .unwrap_or(OFFSET)
}
/// How long a held entry (`41h`) keeps the button down after its press.
pub const HOLD_MS: u64 = 1500;
pub const LEVEL_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_LEVEL";
/// `1` = the first skill is selected before the spawn (during the
/// loading screen after the waypoint arrival, or in town without a route) and cast on the first tick of a ready
/// world, without the 3 s ready hold: "a cast sent on the first frame after the spawn".
pub const SPAWN_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_SPAWN";
/// The Act 1 town waypoint (objects.txt record 119, `crate::stash_pick::OBJECT_WAYPOINT_ACT1`).
pub const WAYPOINT_CLASS: u16 = 119;
/// The other towns' waypoints the route takes (objects.txt records).
pub const TOWN_WAYPOINTS: [u16; 1] = [429];
/// The waypoint records of the installed objects.txt (operate function 23, the rule of
/// `crate::stash_pick`), so a route can start in the town the character was saved in: a town holds one waypoint.
/// Without installed files the Act 1 record alone. `D2R_CLIENT_CAST_SCRIPT_WAYPOINTS=<record>,...` replaces the
/// list (test driver).
pub const WAYPOINTS_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_WAYPOINTS";
/// The records with operate function 23 of an objects.txt text; the record index skips the `Expansion` row.
fn waypoint_records(objects: &str) -> Vec<u16> {
    const TAB: char = 9 as char;
    let mut lines = objects.trim_start_matches(char::from_u32(0xFEFF).unwrap_or(TAB)).lines();
    let Some(operate) = lines.next().and_then(|h| h.split(TAB).position(|c| c.trim() == "OperateFn")) else { return Vec::new() };
    lines
        .filter(|l| !l.trim().is_empty() && l.split(TAB).next().map(str::trim) != Some("Expansion"))
        .enumerate()
        .filter(|(_, l)| l.split(TAB).nth(operate).map(str::trim) == Some("23"))
        .filter_map(|(record, _)| u16::try_from(record).ok())
        .collect()
}
pub fn town_waypoint(class: u16) -> bool {
    static LIST: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        let named = std::env::var(WAYPOINTS_ENV).ok().map(|v| v.split(',').filter_map(|c| c.trim().parse().ok()).collect::<Vec<u16>>()).filter(|l| !l.is_empty());
        let installed = || d2r_assets::gamefiles::active().and_then(|f| f.read(crate::stash_pick::OBJECTS_TXT).ok()).map(|b| waypoint_records(&String::from_utf8_lossy(&b))).filter(|l| !l.is_empty());
        named.or_else(installed).unwrap_or_else(|| vec![WAYPOINT_CLASS])
    })
    .contains(&class)
}
/// `<ms>` the route stays in an arrived level before its next waypoint travel (4000).
pub const LEG_HOLD_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_LEG_HOLD_MS";
/// `<x>,<y>` (subtiles) the route runs to while no waypoint object is assigned: a town
/// whose waypoint is out of the server's object range at the spawn (Lut Gholein). AUTHORED test input.
pub const WAYPOINT_AT_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_WAYPOINT_AT";
/// loadperf dynfix (test driver): `<subtiles>` the hero walks a square loop of that half-size around the arrival
/// point during each leg hold (streaming windows, roof fade, wall transparency while moving), and back to the arrival
/// point for the last [`LEG_WALK_BACK_MS`] of the hold. Unset or 0: the hold stands still (former behaviour).
pub const LEG_WALK_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_LEG_WALK";
const LEG_WALK_BACK_MS: u64 = 6000;
const LEG_WALK_EVERY_MS: u64 = 2500;
fn leg_walk() -> i32 {
    std::env::var(LEG_WALK_ENV).ok().and_then(|v| v.trim().parse::<i32>().ok()).filter(|r| *r > 0).map_or(0, |r| r.min(60))
}
/// The `k`-th corner of the walk loop around `anchor` (east, south-east, south, ... clockwise in subtiles).
fn leg_walk_target(anchor: (u16, u16), r: i32, k: usize) -> (u16, u16) {
    const DIRS: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
    let (dx, dy) = DIRS[k % DIRS.len()];
    let c = |v: u16, d: i32| (i32::from(v) + d * r).clamp(0, i32::from(u16::MAX)) as u16;
    (c(anchor.0, dx), c(anchor.1, dy))
}
/// loadperf dynfix (test driver): `<level>:<n>,...` during a leg hold in `<level>` the hero walks into up to `n`
/// roof-fade buildings (the loaded INSIDE boxes, nearest first; from one building to the next counts as leaving it),
/// then the hold goes on (walk loop / back to the arrival point). E.g. `1:8,40:1`. Unset: no tour.
pub const ROOF_TOUR_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_ROOF_TOUR";
/// The longest tour of one level; a building not reached in [`ROOF_TOUR_TRY_MS`] is logged and skipped.
const ROOF_TOUR_MAX_MS: u64 = 120_000;
/// Allow extra time to walk from the Act I camp to the Blood Moor cottages (level 2).
fn roof_tour_max_ms(level: u16) -> u64 {
    if level == 1 { 240_000 } else { ROOF_TOUR_MAX_MS }
}
const ROOF_TOUR_TRY_MS: u64 = 75_000;
/// Back at the tour's start within this many subtiles.
const ROOF_TOUR_HOME: i32 = 4;
/// The longest walk back to the tour's start (from a Blood Moor cottage to the camp waypoint).
const ROOF_HOME_MS: u64 = 120_000;
const ROOF_TOUR_RUN_MS: u64 = 1500;
/// A building counts as entered within this many subtiles of its INSIDE box centre.
const ROOF_TOUR_ARRIVE: i32 = 2;
fn roof_tour_budgets(v: Option<&str>) -> Vec<(u16, usize)> {
    v.unwrap_or("").split(',').filter_map(|e| {
        let (l, n) = e.split_once(':')?;
        Some((l.trim().parse().ok()?, n.trim().parse().ok()?))
    }).collect()
}
/// Optional targetId to visit first with a [`ROOF_FIRST_TRY_MS`] time budget. Unset visits the nearest roof first.
pub const ROOF_FIRST_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_ROOF_FIRST";
const ROOF_FIRST_TRY_MS: u64 = 200_000;
fn roof_first() -> Option<&'static str> {
    static FIRST: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    FIRST.get_or_init(|| std::env::var(ROOF_FIRST_ENV).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())).as_deref()
}
/// No 3-subtile gain toward the building for this long is a stall: one side step, then a new route.
const ROOF_STALL_MS: u64 = 6000;
const ROOF_DETOUR_MS: u64 = 1800;
const ROOF_DETOURS: [(i32, i32); 4] = [(10, -10), (-10, -10), (-10, 10), (10, 10)];
pub fn roof_tour_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !roof_tour_budgets(std::env::var(ROOF_TOUR_ENV).ok().as_deref()).is_empty())
}
fn roof_tour_budget(level: u16) -> usize {
    static LIST: std::sync::OnceLock<Vec<(u16, usize)>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| roof_tour_budgets(std::env::var(ROOF_TOUR_ENV).ok().as_deref()))
        .iter()
        .find(|(l, _)| *l == level)
        .map_or(0, |(_, n)| *n)
}
/// loadperf dynfix: the roof tour of one level ([`ROOF_TOUR_ENV`]).
#[derive(Debug, Default)]
struct RoofTour {
    level: u16,
    started: u64,
    entered: usize,
    failed: usize,
    finished: bool,
    done: std::collections::BTreeSet<String>,
    /// (targetId, centre, first run, next run).
    target: Option<(String, (u16, u16), u64, u64)>,
    /// The building entered last until the hero leaves its INSIDE box.
    left_pending: Option<String>,
    /// Progress toward the target: (best reach, when, stalls, detour (side point, until)).
    progress: Option<(i32, u64, usize, Option<((u16, u16), u64)>)>,
    left: usize,
    /// Where the tour started (the way out of the last building).
    origin: Option<(u16, u16)>,
    /// When the tour began to walk back to `origin`.
    ending: Option<u64>,
    next_run: u64,
}
fn leg_hold_ms() -> u64 {
    std::env::var(LEG_HOLD_ENV).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(4000)
}
/// The first level of a [`LEVEL_ENV`] value and the levels after it (`103,75,103`).
fn legs(value: Option<&str>) -> (Option<u16>, Vec<u16>) {
    let mut levels = value.unwrap_or("").split(',').map(|v| v.trim().parse::<u16>().ok());
    let Some(Some(first)) = levels.next() else { return (None, Vec::new()) };
    (Some(first), levels.flatten().collect())
}
const RUN_EVERY_MS: u64 = 1500;
pub const HUNT_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_HUNT";
pub const LINGER_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_LINGER_MS";
/// Walk out of town to the specified level instead of using a waypoint (e.g. 2 for the Blood Moor).
pub const WALKOUT_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_WALKOUT";
const LINGER_DEFAULT_MS: u64 = 1500;
pub const LINGER_DUMP_MS: u64 = 2000;
/// Limit hunting time to leave time for casts.
pub const HUNT_TIMEOUT_MS: u64 = 45_000;
/// The first explore leg (subtiles); every second leg grows by this much.
const HUNT_LEG: i32 = 15;
/// The longest hunt run (subtiles).
const HUNT_STEP: i32 = 10;
/// A run target within this many subtiles counts as reached.
const HUNT_ARRIVE: i32 = 3;
/// Shorter delay after reaching a hunt step so the player can keep moving.
const HUNT_REARM_MS: u64 = 300;
const OPERATE_WITHIN: i32 = 4;
/// Monster unit type on the wire.
const UNIT_MONSTER: u8 = 1;
const SIDESTEP: i32 = 8;
const MENU_TIMEOUT_MS: u64 = 4000;
const TRAVEL_TIMEOUT_MS: u64 = 20_000;
/// Inside the 60 s GPU hold cap of a test session (was 120 s).
const ROUTE_TIMEOUT_MS: u64 = 40_000;
/// After this long without progress toward the waypoint, leave so the duo driver can retry with a new seed.
const APPROACH_STALL_MS: u64 = 20_000;
/// The line the duo driver looks for when a waypoint walk stalls.
pub const STALL_LINE: &str = "cast script: waypoint walk stalled";

/// What the session confirmed this tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    /// The confirmed player subtile.
    pub position: Option<(u16, u16)>,
    /// The object of the open waypoint menu (0x63).
    pub menu: Option<u32>,
    /// The player's level as the world confirms it.
    pub level: Option<u16>,
    /// The nearest living monster that is not one of the player's hydras or a hireling (the hunt step).
    pub hostile: Option<(u16, u16)>,
    /// The server unit id of that monster (a `u` entry casts on it, client 0x0D).
    pub hostile_id: Option<u32>,
    /// Walk-out mode ([`WALKOUT_ENV`]): the centre of the nearest revealed room of the walk-out level while the
    /// player is not yet in one ([`walk_facts`]).
    pub exit: Option<(u16, u16)>,
    /// The percentage while the skill effects are still being prepared (castbg `preparing`): the client
    /// refuses to present casts until then, so the test script holds its cast (it still walks and hunts).
    pub effects: Option<u32>,
    /// The server unit id of the nearest monster corpse (a `c` entry presses it through the window's pointer
    /// cast path).
    pub corpse_id: Option<u32>,
    /// The levels of the revealed rooms while they are of several levels ([`room_levels`]; 0: none).
    /// A waypoint at a level border lands there and `level` stays unknown.
    pub rooms: [u8; 4],
    /// The server unit id of the nearest ground item (an `i` entry casts `TargetItem = 1` Iron Golem on it).
    pub ground_item_id: Option<u32>,
    /// Wait until the server confirms the right skill or a cast could use the previous selection.
    pub right_skill: Option<u16>,
    /// sorc-skills2: the left skill the server confirmed (HUD), the same wait for an `l` entry.
    pub left_skill: Option<u16>,
}

/// Up to four distinct levels of the revealed rooms when they are of several levels, else zeros.
pub fn room_levels(levels: impl Iterator<Item = u8>) -> [u8; 4] {
    let mut out = [0u8; 4];
    let mut n = 0;
    for level in levels {
        if n < out.len() && !out[..n].contains(&level) {
            out[n] = level;
            n += 1;
        }
    }
    if n < 2 { [0; 4] } else { out }
}

/// Act tiles per stock wilderness room side (8 x 8 tiles), and subtiles per tile.
const ROOM_TILES: i32 = 8;
const SUBTILES_PER_TILE: i32 = 5;

/// Walk-out facts from the revealed rooms `(level, tile x, tile y)`: (the centre of the nearest room of `level`,
/// in subtiles; whether the player stands in a room of `level`). The room side is the stock wilderness 8 tiles
/// (AUTHORED for the test route). While the player is not out, the hunt takes no monster: the town NPCs are
/// monster units too.
pub fn walk_facts(rooms: &[(u8, u16, u16)], player: (u16, u16), level: u16) -> (Option<(u16, u16)>, bool) {
    let tile = [player.0, player.1].map(|v| i32::from(v) / SUBTILES_PER_TILE);
    let of_level = || rooms.iter().filter(|r| u16::from(r.0) == level).map(|r| [i32::from(r.1), i32::from(r.2)]);
    let out = of_level().any(|[x, y]| (x..x + ROOM_TILES).contains(&tile[0]) && (y..y + ROOM_TILES).contains(&tile[1]));
    if out {
        return (None, true);
    }
    let half = ROOM_TILES * SUBTILES_PER_TILE / 2;
    let exit = of_level()
        .map(|[x, y]| [x * SUBTILES_PER_TILE + half, y * SUBTILES_PER_TILE + half])
        .min_by_key(|c| (c[0] - i32::from(player.0)).abs().max((c[1] - i32::from(player.1)).abs()))
        .map(|c| (c[0].clamp(0, 65535) as u16, c[1].clamp(0, 65535) as u16));
    (exit, false)
}

/// Farther than this (subtiles, Chebyshev) from every route point, the walk-out asks a new route.
const OFF_ROUTE: i32 = 20;

/// The route point a run step takes: from the route point nearest `here`, the last following point within one hunt
/// step ([`HUNT_STEP`]); the next one when the player stands at that point (within 3). With the Chebyshev gap to the nearest point.
pub fn route_carrot(points: &[(u16, u16)], here: (u16, u16)) -> Option<(i32, (u16, u16))> {
    let gap = |p: &(u16, u16)| (i32::from(p.0) - i32::from(here.0)).abs().max((i32::from(p.1) - i32::from(here.1)).abs());
    let (i, near) = points.iter().enumerate().min_by_key(|(_, p)| gap(p))?;
    let within = points[i..].iter().take_while(|p| gap(p) <= HUNT_STEP).count();
    // The pick, or the point after it when the player already stands at the pick (the step clips a far one).
    let mut pick = i + within.saturating_sub(1);
    if gap(&points[pick]) <= 3 && pick + 1 < points.len() {
        pick += 1;
    }
    Some((gap(near), points[pick]))
}

/// Follow the window's route toward `target` and request a new route if missing or off course.
/// Use `target` directly when the window has no route.
pub fn follow_route(feed: &CastFeed, here: (u16, u16), target: (u16, u16)) -> (u16, u16) {
    // Use the planned leg when available. Until the window replies, keep the target.
    if d2r_game::client_route::on() {
        return route_step(feed, here, target).unwrap_or(target);
    }
    follow_carrot(feed, here, target)
}

/// Reach of one scripted Teleport hop along the route, in subtiles (Chebyshev distance).
pub const TP_ROUTE_REACH: i32 = 24;

/// Choose a reachable point on the window's walk route ([`CastFeed::route`]) to avoid teleporting into
/// walls or voids. Wait for a new route when the player is off the path or the window has yet to reply.
/// `D2R_MOVE_TP_ROUTE=0`: the straight hops as before.
pub fn teleport_route_hop(feed: &CastFeed, here: (u16, u16), target: (u16, u16)) -> Option<(u16, u16)> {
    if std::env::var("D2R_MOVE_TP_ROUTE").is_ok_and(|v| v.trim() == "0") {
        return None;
    }
    let to = [target.0, target.1];
    let (route, pending) = feed.route();
    let hop = route.filter(|(t, _)| *t == to).and_then(|(_, points)| route_hop(&points, here, TP_ROUTE_REACH));
    if hop.is_none() && !pending {
        feed.ask_route([here.0, here.1], to);
    }
    hop
}

/// The farthest point along the route polyline `points` (from the point nearest `here` on) that stays within `reach`
/// (Chebyshev) of `here`: a route point, or the point of the leg that leaves the reach, clipped to it. None when the
/// route is empty, the player stands more than [`OFF_ROUTE`] from it, or the hop would not move.
pub fn route_hop(points: &[[u16; 2]], here: (u16, u16), reach: i32) -> Option<(u16, u16)> {
    let gap = |p: [f32; 2]| (p[0] - f32::from(here.0)).abs().max((p[1] - f32::from(here.1)).abs());
    let f = |p: [u16; 2]| [f32::from(p[0]), f32::from(p[1])];
    let (i0, near) = points.iter().enumerate().min_by(|a, b| gap(f(*a.1)).total_cmp(&gap(f(*b.1))))?;
    if gap(f(*near)) > OFF_ROUTE as f32 {
        return None;
    }
    let reach = reach as f32;
    let mut best = f(*near);
    for p in &points[i0 + 1..] {
        let q = f(*p);
        if gap(q) <= reach {
            best = q;
            continue;
        }
        // The leg best -> q leaves the reach: the last point of it inside (bisection on the Chebyshev gap).
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..24 {
            let mid = 0.5 * (lo + hi);
            let m = [best[0] + (q[0] - best[0]) * mid, best[1] + (q[1] - best[1]) * mid];
            if gap(m) <= reach { lo = mid } else { hi = mid }
        }
        best = [best[0] + (q[0] - best[0]) * lo, best[1] + (q[1] - best[1]) * lo];
        break;
    }
    let hop = (best[0].round().clamp(0., 65535.) as u16, best[1].round().clamp(0., 65535.) as u16);
    (gap(f([hop.0, hop.1])) >= 3.0).then_some(hop)
}

/// The breadth-first route's carrot (`D2R_CLIENT_ROUTE=0`): [`route_carrot`] on the window's route points.
fn follow_carrot(feed: &CastFeed, here: (u16, u16), target: (u16, u16)) -> (u16, u16) {
    let to = [target.0, target.1];
    let (route, pending) = feed.route();
    match route.filter(|(t, _)| *t == to) {
        Some((_, points)) if points.is_empty() => target,
        Some((_, points)) => {
            let points: Vec<(u16, u16)> = points.iter().map(|p| (p[0], p[1])).collect();
            match route_carrot(&points, here) {
                Some((gap, carrot)) if gap <= OFF_ROUTE => carrot,
                _ => {
                    if !pending {
                        feed.ask_route([here.0, here.1], to);
                    }
                    target
                }
            }
        }
        None => {
            if !pending {
                feed.ask_route([here.0, here.1], to);
            }
            target
        }
    }
}

/// Plan a scripted run toward `target` in act subtiles. From the confirmed player position, the window uses
/// the target if reachable or the farthest reachable cell on the global route. Replan when the start is farther
/// than [`ROUTE_FRESH`] from `here`. Return `None` while waiting for an updated route. Before the first
/// reply or when no route exists, use the target directly.
pub fn route_step(feed: &CastFeed, here: (u16, u16), target: (u16, u16)) -> Option<(u16, u16)> {
    let to = [target.0, target.1];
    let (route, pending) = feed.route();
    let gap = |p: [u16; 2]| (i32::from(p[0]) - i32::from(here.0)).abs().max((i32::from(p[1]) - i32::from(here.1)).abs());
    let ever_answered = route.is_some();
    match route.filter(|(t, _)| *t == to) {
        Some((_, points)) if points.is_empty() => Some(target),
        Some((_, points)) if gap(points[0]) <= ROUTE_FRESH => Some(points.get(1).map_or(target, |p| (p[0], p[1]))),
        _ => {
            if !pending {
                feed.ask_route([here.0, here.1], to);
            }
            // the window answers on its next frame; before its first answer (the first ask, or no window), the target
            if ever_answered { None } else { Some(target) }
        }
    }
}

/// A route answer planned this close to the player (subtiles, Chebyshev) is still its route.
/// Require the exact start cell. Reusing a leg from a neighbouring cell can put it beyond the 18-subtile A*
/// limit and leave the hero running into a wall.
pub const ROUTE_FRESH: i32 = 0;

/// At most `step` subtiles (Chebyshev) from `here` toward `to`. A long 0x03 run can go unanswered.
/// One Act I room of the installed generator's level plan: (level, [x, y, width, depth] in act tiles), as
/// `d2r_render::world_host::client::connected_act1_room_rects` gives it.
pub type PlanRoom = (u16, [i32; 4]);

/// Walk-out facts from the level plan (live run 18: the revealed-room facts with an assumed 8-tile room flipped in and
/// out at the camp seam, and no Moor room was revealed within 90 s in two of five games). None while the plan is not
/// resolved. Else (the run target, whether the player stands in a `level` room):
/// - not out: the centre of the `level` room nearest to the player (the Moor rooms border the camp on its exit side);
/// - out: the centre of all `level` rooms, deeper into the level, until the hunt sees a monster.
pub fn plan_walk_facts(plan: &[PlanRoom], player: (u16, u16), level: u16) -> Option<(Option<(u16, u16)>, bool)> {
    let rects: Vec<[i32; 4]> = plan.iter().filter(|r| r.0 == level).map(|r| r.1).collect();
    if rects.is_empty() {
        return None;
    }
    let [tx, ty] = [player.0, player.1].map(|v| i32::from(v) / SUBTILES_PER_TILE);
    let gap = |[x, y, w, h]: [i32; 4]| (x - tx).max(tx - (x + w - 1)).max(0).max((y - ty).max(ty - (y + h - 1)).max(0));
    let out = rects.iter().any(|&r| gap(r) == 0);
    let sub = |t2: i32| (t2 * SUBTILES_PER_TILE / 2).clamp(0, 65535) as u16;
    let target = if out {
        let lo = [0, 1].map(|i| rects.iter().map(|r| r[i]).min().unwrap_or(0));
        let hi = [0, 1].map(|i| rects.iter().map(|r| r[i] + r[i + 2]).max().unwrap_or(0));
        (sub(lo[0] + hi[0]), sub(lo[1] + hi[1]))
    } else {
        let [x, y, w, h] = *rects.iter().min_by_key(|&&r| gap(r)).expect("not empty");
        (sub(2 * x + w), sub(2 * y + h))
    };
    Some((Some(target), out))
}

/// The walk-out plan rooms, resolved once per act seed and difficulty on their own thread (2-4 s).
#[derive(Debug, Default)]
pub struct WalkPlan {
    key: Option<(u32, usize)>,
    job: Option<std::thread::JoinHandle<Vec<PlanRoom>>>,
    rooms: Vec<PlanRoom>,
}

impl WalkPlan {
    /// The plan rooms for this act seed and difficulty: `resolve` runs once on a thread; empty until it is done
    /// (the cast script's and, move, the move script's walk-out).
    pub fn rooms(&mut self, seed: u32, difficulty: usize, resolve: fn(u32, usize) -> Vec<PlanRoom>, who: &str) -> &[PlanRoom] {
        let key = Some((seed, difficulty));
        if self.key != key {
            let job = std::thread::Builder::new().name("walk-out plan".into()).spawn(move || resolve(seed, difficulty)).ok();
            *self = Self { key, job, rooms: Vec::new() };
        }
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            self.rooms = self.job.take().and_then(|j| j.join().ok()).unwrap_or_default();
            let level = |l: u16| self.rooms.iter().filter(|r| r.0 == l).count();
            eprintln!("{who}: walk-out plan: {} rooms (level 1: {}, level 2: {})", self.rooms.len(), level(1), level(2));
        }
        &self.rooms
    }
}

fn step_toward(here: (u16, u16), to: (u16, u16), step: i32) -> (u16, u16) {
    let (dx, dy) = (i32::from(to.0) - i32::from(here.0), i32::from(to.1) - i32::from(here.1));
    let far = dx.abs().max(dy.abs());
    if far <= step {
        return to;
    }
    let at = |v: u16, d: i32| (i32::from(v) + (f64::from(d) * f64::from(step) / f64::from(far)).round() as i32).clamp(0, i32::from(u16::MAX)) as u16;
    (at(here.0, dx), at(here.1, dy))
}

/// Chebyshev distance in subtiles.
fn reach(a: (u16, u16), b: (u16, u16)) -> i32 {
    (i32::from(a.0) - i32::from(b.0)).abs().max((i32::from(a.1) - i32::from(b.1)).abs())
}

/// The hunt step before the casts (`HUNT_ENV`).
#[derive(Debug, PartialEq)]
struct Hunt {
    within: i32,
    began: Option<u64>,
    run_ms: Option<u64>,
    /// The explore leg index and its run target.
    leg: u32,
    target: Option<(u16, u16)>,
    from: Option<(u16, u16)>,
    still: u8,
    done: bool,
    /// The last run step sent.
    sent: Option<(u16, u16)>,
}

impl Hunt {
    fn new(within: i32) -> Self {
        Self { within, began: None, run_ms: None, leg: 0, target: None, from: None, still: 0, done: false, sent: None }
    }

    /// The explore leg's run target from `here`: east, south, west, north, with the length growing every second leg.
    fn leg_target(&self, here: (u16, u16)) -> (u16, u16) {
        const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
        let (dx, dy) = DIRS[(self.leg % 4) as usize];
        let len = HUNT_LEG * (self.leg as i32 / 2 + 1);
        let to = |v: u16, d: i32| (i32::from(v) + d * len).clamp(0, i32::from(u16::MAX)) as u16;
        (to(here.0, dx), to(here.1, dy))
    }

    /// None when the hunt is over (a monster is near, or the time ran out); else this tick's step.
    fn step(&mut self, now: u64, facts: Facts) -> Option<Option<Script>> {
        if self.done {
            return None;
        }
        let Some(here) = facts.position else { return Some(None) };
        let began = *self.began.get_or_insert(now);
        if let Some(m) = facts.hostile.filter(|m| reach(*m, here) <= self.within) {
            eprintln!("cast script: hunt: monster at {m:?} within {} subtiles of {here:?} after {} ms", self.within, now - began);
            self.done = true;
            return None;
        }
        if now >= began + HUNT_TIMEOUT_MS {
            eprintln!("cast script: hunt: no monster within {} subtiles in {} s; casting anyway", self.within, HUNT_TIMEOUT_MS / 1000);
            self.done = true;
            return None;
        }
        let arrived = self.sent.is_some_and(|s| reach(s, here) <= HUNT_ARRIVE);
        if self.run_ms.is_some_and(|t| now < t + if arrived { HUNT_REARM_MS } else { RUN_EVERY_MS }) {
            return Some(None);
        }
        self.still = if self.from == Some(here) { self.still + 1 } else { 0 };
        self.from = Some(here);
        self.run_ms = Some(now);
        let to = if let Some(m) = facts.hostile {
            m
        } else if let Some(e) = facts.exit.filter(|_| self.still < 2) {
            e
        } else {
            let reached = self.target.is_some_and(|t| reach(t, here) <= HUNT_ARRIVE);
            if self.target.is_none() {
                self.target = Some(self.leg_target(here));
            } else if reached || self.still >= 2 {
                self.leg += 1;
                self.still = 0;
                self.target = Some(self.leg_target(here));
            }
            self.target.expect("set above")
        };
        let to = step_toward(here, to, HUNT_STEP);
        self.sent = Some(to);
        eprintln!("cast script: hunt: run to {to:?} from {here:?} (monster seen {:?}, walk-out room {:?}, leg {})", facts.hostile, facts.exit, self.leg);
        Some(Some(Script::Run(to.0, to.1)))
    }
}

#[derive(Debug, PartialEq)]
enum Leg {
    /// `from`: the position at the last run; `still`: runs without progress; `side`: sidesteps taken.
    Approach { run_ms: Option<u64>, from: Option<(u16, u16)>, still: u8, side: u8 },
    Opening { sent: u64 },
    Travelling { sent: u64 },
    Arrived,
}

#[derive(Debug)]
struct Route {
    level: u16,
    waypoint: Option<(u32, (u16, u16))>,
    leg: Leg,
    began: Option<u64>,
}

/// What the session does this tick.
#[derive(Debug, PartialEq)]
pub enum Script {
    Select(u16),
    Cast(CastAim),
    /// sorc-skills2 (CL1.skill-45): an `l` entry selects its skill for the left hand (0x3C, left) ...
    SelectLeft(u16),
    /// ... and casts it with the left button through the window's ordinary cast path.
    CastLeft(CastAim),
    /// Run to a subtile (client 0x03).
    Run(u16, u16),
    /// Run to the object (client 0x04, unit type 2).
    RunToObject(u32),
    /// Operate the waypoint object (client 0x13 through the waypoint guard).
    Operate(u32),
    /// Travel from the open menu (the window's `WaypointTravel`).
    Travel { object: u32, level: u16 },
    /// The held right button of a held entry, at the press's point.
    Hold(CastAim),
    /// A right press through the window's pointer cast path (`Action::PointerCast`): on the corpse `unit` (a
    /// `c` entry) or, with no unit, at the ground point (a `p` entry).
    Press { unit: Option<u32>, point: CastAim },
    /// The held right button goes up.
    Release,
    Leave,
}

#[derive(Debug)]
pub struct CastScript {
    skills: Vec<u16>,
    dump: Option<PathBuf>,
    ready_since: Option<u64>,
    /// The last logged tenth of the effects preparation (one log line per 10 %).
    effects_logged: Option<u32>,
    /// Select before the spawn, cast on the first ready frame.
    spawn: bool,
    /// The last `CastFeed::ready` seen (logged on change).
    ready_seen: Option<bool>,
    started: Option<u64>,
    /// The skill index, when its step began, when its cast was sent, and how many dumps were taken.
    at: usize,
    step_ms: u64,
    cast_ms: Option<u64>,
    dumps: usize,
    first: Option<u64>,
    selected: bool,
    /// Selects sent again for the current skill (the server had not confirmed it).
    reselects: u8,
    done: bool,
    route: Option<Route>,
    /// The last 0x95 mana and the last cast sent (skill, ms), for the mana log.
    mana_seen: Option<u16>,
    last_cast: Option<(u16, u64)>,
    /// The skills listed with `h` (held entries), the point of the current press and whether it was released.
    held: Vec<u16>,
    aim: Option<CastAim>,
    released: bool,
    hunt: Option<Hunt>,
    linger_ms: u64,
    linger_dumps: u64,
    /// The walk-out level ([`WALKOUT_ENV`]).
    walkout: Option<u16>,
    plan: WalkPlan,
    /// The observer of a duo run (`watch`): no casts.
    watch: bool,
    /// Casts of other players seen: (time, skill or missile, frames dumped).
    others: Vec<(u64, u16, usize)>,
    /// Player names by their first unit id (0x59), for the corpse rule of [`Self::on_player_assigned`].
    players: Vec<(u32, Vec<u8>)>,
    /// Player corpses seen (a planned death of a duo run): (time, corpse id, frames dumped).
    corpses: Vec<(u64, u32, usize)>,
    /// The waypoint walk's nearest distance so far and when it was reached ([`APPROACH_STALL_MS`]).
    approach_best: Option<(i32, u64)>,
    /// The levels after the first one of [`LEVEL_ENV`] (`103,75,103`: one waypoint travel after
    /// the other in one session, each after [`LEG_HOLD_ENV`] in the arrived level); with them the session
    /// leaves after the last hold instead of casting.
    legs: Vec<u16>,
    /// The end of the hold in the arrived level; `true`: the last one (then the session leaves).
    leg_hold: Option<(u64, bool)>,
    /// loadperf dynfix ([`LEG_WALK_ENV`]): (arrival point, next run time, corner index) of the hold's walk.
    leg_walk: Option<((u16, u16), u64, usize)>,
    /// loadperf dynfix ([`ROOF_TOUR_ENV`]): the current level's roof tour.
    tour: Option<RoofTour>,
    /// [`WAYPOINT_AT_ENV`]: where the route runs while no waypoint object is assigned yet.
    waypoint_at: Option<(u16, u16)>,
    hint_run: Option<u64>,
    /// The route has several legs.
    multi: bool,
    /// Per skill entry: listed with `u`, cast on the nearest monster (client 0x0D) instead of at a point (0x0C).
    on_unit: Vec<bool>,
    /// sorc-skills2: per skill entry, listed with `l`: selected for and cast with the left hand.
    left: Vec<bool>,
    /// Per entry, `c` (press the nearest corpse) or `p` (press the ground point) through the pointer path.
    press: Vec<Option<char>>,
    /// The frame times after each own cast when [`STRIP_ENV`] is set ([`DUMPS_MS`] plus the strip),
    /// empty otherwise.
    strip: Vec<u64>,
    /// druid-skills4: the finished-dump count (`crate::ui::DUMPS`) when the last strip frame was asked. A dump
    /// stalls its frame for the read-back, so a dense strip asked faster than frames are presented queues up and the
    /// written images fall seconds behind their names; the next strip frame waits until this one was written.
    strip_asked: Option<u32>,
    /// When the waypoint menu was first seen open; the travel waits 800 ms for one menu frame.
    menu_seen: Option<u64>,
    /// Optional cast offset (`D2R_CLIENT_CAST_SCRIPT_OFFSET=<dx>,<dy>`, default `ground_offset()`).
    offset: [i32; 2],
    /// Optional ms between consecutive casts (`D2R_CLIENT_CAST_SCRIPT_GAP_MS`, default `CAST_TO_NEXT_MS`).
    /// When set and the next skill matches the previous one, skips redundant re-select so rapid teleports can be stressed.
    gap_ms: Option<u64>,
}

/// `D2R_CLIENT_CAST_SCRIPT_STRIP_MS=<step>,<span>` adds a frame every `step` ms up to
/// `span` ms after each own cast, beside [`DUMPS_MS`], for motion strips (a hit overlay's height over its life).
/// The next entry waits until the strip is taken.
pub const STRIP_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_STRIP_MS";
/// After the first cast, the scripted hover rests on the nearest live
/// waypoint (play HOOK). Off unless `=1`.
pub const HOVER_WP_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_HOVER_WP";
pub fn hover_wp_on() -> bool {
    std::env::var(HOVER_WP_ENV).is_ok_and(|v| v.trim() == "1")
}
/// After the first cast, the scripted hover rests on the nearest live
/// selectable portal (play HOOK). Off unless `=1`.
pub const HOVER_TP_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_HOVER_TP";
pub fn hover_tp_on() -> bool {
    std::env::var(HOVER_TP_ENV).is_ok_and(|v| v.trim() == "1")
}
/// The interval of the near-monster trace after the first cast (`play.rs`), unset = off.
pub const MONSTERS_ENV: &str = "D2R_CLIENT_CAST_SCRIPT_MONSTERS_MS";
pub fn monster_trace_ms() -> Option<u64> {
    static MS: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *MS.get_or_init(|| std::env::var(MONSTERS_ENV).ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|&ms| ms > 0))
}

/// The strip frame times: [`DUMPS_MS`] and every `step` ms from `step` to `span`, sorted, without repeats.
/// cast-guard 1212: a third field `only` leaves [`DUMPS_MS`] out, for presses closer than 1800 ms (Hydra's 1.6 s delay).
fn strip_ms(v: &str) -> Vec<u64> {
    let only = v.split(',').nth(2).is_some_and(|p| p.trim() == "only");
    let mut it = v.split(',').map(|p| p.trim().parse::<u64>().ok());
    let (Some(Some(step)), Some(Some(span))) = (it.next(), it.next()) else { return Vec::new() };
    if step == 0 || span == 0 {
        return Vec::new();
    }
    let mut ms: Vec<u64> = if only { Vec::new() } else { DUMPS_MS.to_vec() };
    ms.extend((1..=span / step).map(|k| k * step));
    ms.sort_unstable();
    ms.dedup();
    ms
}

/// One `D2R_CLIENT_CAST_SCRIPT` entry: (skill, held `h`, on the nearest monster `u`), suffixes in any order;
/// `l` (left hand, sorc-skills2) is read by [`left`].
fn entry(s: &str) -> Option<(u16, bool, bool)> {
    let s = s.trim();
    let id = s.trim_end_matches(['h', 'u', 'c', 'p', 'i', 'l']);
    let flags = &s[id.len()..];
    id.parse().ok().map(|id| (id, flags.contains('h'), flags.contains('u')))
}

/// sorc-skills2 (CL1.skill-45): an entry with the `l` suffix is selected for and cast with the left hand.
fn left(s: &str) -> bool {
    s.trim().chars().rev().take_while(|c| c.is_ascii_alphabetic()).any(|c| c == 'l')
}

impl CastScript {
    pub fn from_env() -> Option<Self> {
        let list = std::env::var(ENV).ok()?;
        let entries: Vec<(u16, bool, bool)> = list.split(',').filter_map(entry).collect();
        let skills: Vec<u16> = entries.iter().map(|e| e.0).collect();
        let watch = list.trim() == "watch";
        if skills.is_empty() && !watch {
            eprintln!("cast script: {ENV}={list:?} names no skill");
            return None;
        }
        let dump = std::env::var_os(DUMP_ENV).map(PathBuf::from);
        if let Some(d) = &dump {
            if let Err(e) = std::fs::create_dir_all(d) {
                eprintln!("cast script: dump dir {}: {e}", d.display());
            }
        }
        let (level, legs) = legs(std::env::var(LEVEL_ENV).ok().as_deref());
        eprintln!("cast script: skills {skills:?}, waypoint to {level:?}, dumps {}", dump.as_ref().map_or("off".into(), |d| d.display().to_string()));
        let mut script = Self::new(skills, dump);
        script.watch = watch;
        if watch {
            eprintln!("cast script: watch (duo observer): no casts, frames after every other player's cast");
        }
        script.held = entries.iter().filter(|e| e.1).map(|e| e.0).collect();
        script.spawn = std::env::var(SPAWN_ENV).is_ok_and(|v| v.trim() == "1");
        if script.spawn {
            eprintln!("cast script: spawn: the first skill is selected before the spawn and cast on the first ready tick");
        }
        script.on_unit = entries.iter().map(|e| e.2).collect();
        script.left = list.split(',').filter(|e| entry(e).is_some()).map(left).collect();
        script.press = list.split(',').filter(|e| entry(e).is_some()).map(|e| e.trim().chars().rev().take_while(|c| c.is_ascii_alphabetic()).find(|c| matches!(c, 'c' | 'p' | 'i'))).collect();
        script.hunt = std::env::var(HUNT_ENV).ok().and_then(|v| v.trim().parse::<i32>().ok()).filter(|w| *w > 0).map(Hunt::new);
        if let Some(ms) = std::env::var(LINGER_ENV).ok().and_then(|v| v.trim().parse::<u64>().ok()) {
            script.linger_ms = ms;
        }
        script.strip = std::env::var(STRIP_ENV).map(|v| strip_ms(&v)).unwrap_or_default();
        if !script.strip.is_empty() {
            eprintln!("cast script: strip of {} frames per cast up to {} ms", script.strip.len(), script.strip.last().copied().unwrap_or(0));
        }
        if let Some((dx, dy)) = std::env::var("D2R_CLIENT_CAST_SCRIPT_OFFSET").ok().and_then(|v| {
            let (a, b) = v.split_once(',')?;
            Some((a.trim().parse::<i32>().ok()?, b.trim().parse::<i32>().ok()?))
        }) {
            script.offset = [dx, dy];
            eprintln!("cast script: offset [{dx}, {dy}] subtiles");
        }
        if let Some(ms) = std::env::var("D2R_CLIENT_CAST_SCRIPT_GAP_MS").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|&ms| ms > 0) {
            script.gap_ms = Some(ms);
            eprintln!("cast script: gap_ms {ms} ms");
        }
        eprintln!("cast script: hunt {:?} subtiles, linger {} ms", script.hunt.as_ref().map(|h| h.within), script.linger_ms);
        if !legs.is_empty() {
            eprintln!("cast script: then waypoints to {legs:?}, {} ms in each level; the session leaves after the last", leg_hold_ms());
        }
        script.multi = !legs.is_empty();
        script.legs = legs;
        script.waypoint_at = std::env::var(WAYPOINT_AT_ENV).ok().and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        });
        script.route = level.map(|level| Route { level, waypoint: None, leg: Leg::Approach { run_ms: None, from: None, still: 0, side: 0 }, began: None });
        script.walkout = std::env::var(WALKOUT_ENV).ok().and_then(|v| v.trim().parse::<u16>().ok());
        if let Some(level) = script.walkout {
            eprintln!("cast script: walk out into level {level} (hunt {:?})", script.hunt.as_ref().map(|h| h.within));
        }
        Some(script)
    }

    /// The walk-out plan rooms for this act seed and difficulty ([`plan_walk_facts`]): `resolve` runs once on a
    /// thread; empty until it is done.
    pub fn walk_plan(&mut self, seed: u32, difficulty: usize, resolve: fn(u32, usize) -> Vec<PlanRoom>) -> &[PlanRoom] {
        self.plan.rooms(seed, difficulty, resolve, "cast script")
    }

    /// The walk-out level ([`WALKOUT_ENV`]) while the hunt still runs.
    /// A cast went out (the near-monster trace starts).
    pub fn cast_seen(&self) -> bool {
        self.last_cast.is_some()
    }
    /// The script started in its world, or its waypoint route began (the town waypoint hover).
    pub fn started(&self) -> bool {
        self.started.is_some() || self.route.as_ref().is_some_and(|r| r.began.is_some())
    }
    pub fn walkout(&self) -> Option<u16> {
        self.walkout.filter(|_| self.hunt.as_ref().is_some_and(|h| !h.done))
    }

    fn new(skills: Vec<u16>, dump: Option<PathBuf>) -> Self {
        Self { multi: false, legs: Vec::new(), leg_hold: None, leg_walk: None, tour: None, waypoint_at: None, hint_run: None, approach_best: None, on_unit: Vec::new(), left: Vec::new(), press: Vec::new(), skills, dump, ready_since: None, ready_seen: None, started: None, at: 0, step_ms: 0, cast_ms: None, dumps: 0, first: None, selected: false, reselects: 0, done: false, route: None, mana_seen: None, last_cast: None, held: Vec::new(), aim: None, released: false, hunt: None, linger_ms: LINGER_DEFAULT_MS, linger_dumps: 0, walkout: None, plan: WalkPlan::default(), watch: false, others: Vec::new(), players: Vec::new(), corpses: Vec::new(), effects_logged: None, spawn: false, strip: Vec::new(), strip_asked: None, menu_seen: None, offset: ground_offset(), gap_ms: None }
    }

    fn frame(&self, feed: &CastFeed, name: String) {
        if let Some(d) = &self.dump {
            feed.dump(d.join(name));
        }
    }

    /// A 0x95 vitals update: once the casts began, each mana change is one log line with the time since the last
    /// cast sent (the server owns mana; the script decides nothing from it).
    pub fn on_vitals(&mut self, now: u64, mana: u16) -> Option<String> {
        let before = self.mana_seen.replace(mana);
        let started = self.started?;
        if before == Some(mana) {
            return None;
        }
        let delta = before.map_or(String::new(), |b| format!(" ({:+})", i32::from(mana) - i32::from(b)));
        let since = match self.last_cast {
            Some((skill, at)) => format!("{} ms after the skill {skill} cast", now.saturating_sub(at)),
            None => format!("{} ms into the casts, before the first", now.saturating_sub(started)),
        };
        Some(format!("cast script: 0x95 mana {mana}{delta}, {since}"))
    }

    /// A cast of another player published by the server (0x4C / 0x4D, or a 0x73 missile of another owner): frames
    /// follow at [`DUMPS_MS`]. Only kept while the run has started (the world is drawn).
    pub fn on_other_cast(&mut self, now: u64, skill: u16) {
        if self.started.is_some() && self.others.len() < 64 {
            self.others.push((now, skill, 0));
        }
    }

    /// A 0x59 player assignment. The first id of a name is the player; a later 0x59 of a known name with a new id is
    /// that player's corpse (as in `play::movement::others`),
    /// the local player's own included. A corpse gives one log line (returned) and frames at [`DUMPS_MS`] as
    /// `corpse-<n>-<ms>.png` once the run has started.
    pub fn on_player_assigned(&mut self, now: u64, id: u32, name: &[u8]) -> Option<String> {
        let name: Vec<u8> = name.iter().copied().take_while(|b| *b != 0).collect();
        match self.players.iter().find(|(_, n)| n.eq_ignore_ascii_case(&name)) {
            None => {
                self.players.push((id, name));
                None
            }
            Some((first, _)) if *first == id => None,
            Some((first, _)) => {
                let first = *first;
                if self.corpses.iter().any(|c| c.1 == id) {
                    return None;
                }
                if self.started.is_some() && self.corpses.len() < 16 {
                    self.corpses.push((now, id, 0));
                }
                Some(format!("0x59 corpse {id} of player {first} ({}) at {now} ms", String::from_utf8_lossy(&name)))
            }
        }
    }

    /// A 0x74 / 0x8E corpse assignment (owner, corpse): frames as [`Self::on_player_assigned`] unless that corpse
    /// is already kept.
    pub fn on_corpse(&mut self, now: u64, corpse: u32) {
        if self.started.is_some() && self.corpses.len() < 16 && !self.corpses.iter().any(|c| c.1 == corpse) {
            self.corpses.push((now, corpse, 0));
        }
    }

    fn other_frames(&mut self, now: u64, feed: &CastFeed) {
        let mut names = Vec::new();
        for (n, (at, _, done)) in self.corpses.iter_mut().enumerate() {
            if let Some(ms) = DUMPS_MS.get(*done).filter(|ms| now >= *at + **ms) {
                names.push(format!("corpse-{n:02}-{ms:04}.png"));
                *done += 1;
            }
        }
        for (n, (at, skill, done)) in self.others.iter_mut().enumerate() {
            if let Some(ms) = DUMPS_MS.get(*done).filter(|ms| now >= *at + **ms) {
                names.push(format!("other-{n:02}-{skill}-{ms:04}.png"));
                *done += 1;
            }
        }
        for name in names {
            self.frame(feed, name);
        }
    }

    /// A 0x51 object assignment: the route keeps the Act 1 town waypoint.
    pub fn on_object(&mut self, guid: u32, class: u16, at: (u16, u16)) {
        // After the route, every server object assignment (the Grim Ward totem trace).
        if self.route.as_ref().is_none_or(|r| r.leg == Leg::Arrived) {
            eprintln!("cast script: object 0x51 guid {guid} class {class} at {at:?}");
        }
        // `D2R_CLIENT_CAST_SCRIPT_OBJECT_LOG=1` lists every assigned object's record (test driver).
        if self.route.is_some() && std::env::var_os("D2R_CLIENT_CAST_SCRIPT_OBJECT_LOG").is_some_and(|v| v == "1") {
            eprintln!("cast script: object {guid} record {class} at {at:?}");
        }
        if let Some(route) = self.route.as_mut().filter(|_| town_waypoint(class) || TOWN_WAYPOINTS.contains(&class)) {
            if route.waypoint.is_none() {
                eprintln!("cast script: town waypoint {guid} at {at:?} (objects.txt record {class})");
            }
            route.waypoint = Some((guid, at));
        }
    }

    /// loadperf dynfix: one roof tour step in a leg hold. None: no tour here or it ended (the hold goes on as
    /// before); Some(None): touring, nothing to send now; Some(Some(p)): run to `p`.
    fn roof_tour_step(&mut self, now: u64, feed: &CastFeed, facts: &Facts) -> Option<Option<(u16, u16)>> {
        // Keep the tour active through gaps in confirmed level or position so the leg walk cannot interrupt it.
        let active = self.tour.as_ref().filter(|t| !t.finished).map(|t| t.level);
        // A running tour keeps its level: the Act I tour walks out into the Blood Moor (level 2) and back.
        let level = active.or(facts.level)?;
        let budget = roof_tour_budget(level);
        if budget == 0 {
            return None;
        }
        let Some(here) = facts.position.filter(|p| *p != (0, 0)) else {
            return active.map(|_| None);
        };
        if self.tour.as_ref().is_none_or(|t| t.level != level) {
            self.tour = Some(RoofTour { level, started: now, ..RoofTour::default() });
        }
        let t = self.tour.as_mut()?;
        if t.finished {
            return None;
        }
        // The window publishes the boxes of its open world; right after an arrival they can still be the previous
        // level's (acts share coordinates near 5000): wait for the arrived level's ready world.
        if t.origin.is_none() && feed.ready_level() != Some(level) {
            return Some(None);
        }
        let boxes = feed.roof_boxes();
        let inside = |id: &str| boxes.iter().any(|(i, _, n)| i == id && *n);
        // Leaving: the building entered last drops out of the environment's INSIDE list.
        if let Some(id) = t.left_pending.clone() && !inside(&id) {
            t.left += 1;
            t.left_pending = None;
            eprintln!("cast script: roof tour: left building {id} at {here:?} in level {level} ({now} ms)");
        }
        let out_of_boxes = t.target.is_none() && now >= t.started + 8000 && boxes.iter().all(|(id, _, _)| t.done.contains(id));
        if t.ending.is_some() || t.entered + t.failed >= budget || now >= t.started + roof_tour_max_ms(level) || out_of_boxes {
            // Out of the last building and back to where the tour started (the waypoint), before the hold goes on.
            let since = *t.ending.get_or_insert(now);
            let origin = t.origin.unwrap_or(here);
            if reach(origin, here) > ROOF_TOUR_HOME && now < since + ROOF_HOME_MS {
                if now >= t.next_run {
                    t.next_run = now + ROOF_TOUR_RUN_MS;
                    return Some(Some(follow_route(feed, here, origin)));
                }
                return Some(None);
            }
            t.finished = true;
            eprintln!("cast script: roof tour of level {level} ended at {now} ms at {here:?} (start {origin:?}): {} buildings entered, {} left, {} not reached (budget {budget}, {} INSIDE boxes loaded)", t.entered, t.left, t.failed, boxes.len());
            return None;
        }
        t.origin.get_or_insert(here);
        if let Some((id, p, since, next)) = t.target.clone() {
            // Entered: the environment's INSIDE list holds the box (the roof fade hides by it), or the hero stands at
            // its centre.
            if inside(&id) || reach(p, here) <= ROOF_TOUR_ARRIVE {
                t.entered += 1;
                t.done.insert(id.clone());
                t.target = None;
                t.left_pending = Some(id.clone());
                t.progress = None;
                eprintln!("cast script: roof tour: entered building {id} (centre {p:?}) at {here:?} in level {level} after {} ms (INSIDE {})", now - since, inside(&id));
                return Some(None);
            }
            let try_ms = if roof_first() == Some(id.as_str()) { ROOF_FIRST_TRY_MS } else { ROOF_TOUR_TRY_MS };
            if now >= since + try_ms {
                t.failed += 1;
                t.done.insert(id.clone());
                t.target = None;
                t.progress = None;
                eprintln!("cast script: roof tour: building {id} at {p:?} NOT reached in {} s (stopped at {here:?})", try_ms / 1000);
                return Some(None);
            }
            // Stalls (a fence, a cliff edge the route crossed): as the portal script, a side step, then a new route.
            let r = reach(p, here);
            let (best, best_at, stalls, detour) = *t.progress.get_or_insert((r, now, 0, None));
            if r + 3 <= best {
                t.progress = Some((r, now, stalls, detour));
            } else if detour.is_none() && now >= best_at + ROOF_STALL_MS {
                let (dx, dy) = ROOF_DETOURS[stalls % ROOF_DETOURS.len()];
                let at = |v: u16, d: i32| (i32::from(v) + d).clamp(0, 65535) as u16;
                let side = (at(here.0, dx), at(here.1, dy));
                eprintln!("cast script: roof tour: stalled ({}) at {here:?} ({r} from building {id}); side step to {side:?}, then a new route", stalls + 1);
                t.progress = Some((best, now, stalls + 1, Some((side, now + ROOF_DETOUR_MS))));
                return Some(Some(side));
            }
            if let Some((_, until)) = t.progress.and_then(|p| p.3) {
                if now < until {
                    return Some(None);
                }
                if let Some(p) = t.progress.as_mut() {
                    p.3 = None;
                }
                feed.ask_route([here.0, here.1], [p.0, p.1]);
            }
            if now >= next {
                t.target = Some((id, p, since, now + ROOF_TOUR_RUN_MS));
                // The window's route around walls and fences (the Blood Moor cottages lie outside the
                // camp's palisade), as the portal script.
                return Some(Some(follow_route(feed, here, p)));
            }
            return Some(None);
        }
        let known = boxes.len();
        let first = roof_first();
        match boxes.iter().filter(|(id, _, _)| !t.done.contains(id)).min_by_key(|(id, p, _)| (first != Some(id.as_str()), reach(*p, here))) {
            Some((id, p, _)) => {
                eprintln!("cast script: roof tour: to building {id} at {p:?} from {here:?} ({known} INSIDE boxes loaded, {} done)", t.done.len());
                t.target = Some((id.clone(), *p, now, now + ROOF_TOUR_RUN_MS));
                Some(Some(follow_route(feed, here, *p)))
            }
            None => Some(None),
        }
    }

    /// The waypoint route before the casts; None once it arrived (or there is none).
    fn route(&mut self, now: u64, feed: &CastFeed, facts: Facts) -> Option<Option<Script>> {
        // The hold in an arrived level, then the next leg or the end of the session.
        if let Some((until, last)) = self.leg_hold {
            match self.roof_tour_step(now, feed, &facts) {
                Some(Some((x, y))) => return Some(Some(Script::Run(x, y))),
                Some(None) => return Some(None),
                None => {}
            }
            if now < until {
                let r = leg_walk();
                if r > 0 && let Some(here) = facts.position.filter(|p| *p != (0, 0)) {
                    let (anchor, next, k) = *self.leg_walk.get_or_insert((here, now + 1000, 0));
                    if now >= next {
                        let back = now + LEG_WALK_BACK_MS >= until;
                        let (x, y) = if back { anchor } else { leg_walk_target(anchor, r, k) };
                        self.leg_walk = Some((anchor, now + LEG_WALK_EVERY_MS, k + 1));
                        if !back || k % 2 == 0 {
                            eprintln!("cast script: leg walk at {now} ms: run to ({x}, {y}) from {here:?}{}", if back { " (back to the arrival point)" } else { "" });
                        }
                        return Some(Some(Script::Run(x, y)));
                    }
                }
                return Some(None);
            }
            self.leg_hold = None;
            self.leg_walk = None;
            if last {
                eprintln!("cast script: the last leg's hold ended at {now} ms; leaving");
                self.done = true;
                return Some(Some(Script::Leave));
            }
            if let Some(route) = self.route.as_mut() {
                route.level = self.legs.remove(0);
                route.leg = Leg::Approach { run_ms: None, from: None, still: 0, side: 0 };
                route.began = None;
                self.approach_best = None;
                eprintln!("cast script: next leg at {now} ms: waypoint to level {}", route.level);
            }
        }
        let route = self.route.as_mut().filter(|r| r.leg != Leg::Arrived)?;
        let began = *route.began.get_or_insert(now);
        if now >= began + ROUTE_TIMEOUT_MS {
            eprintln!("cast script: no waypoint travel to level {} in {} s; leaving", route.level, ROUTE_TIMEOUT_MS / 1000);
            self.done = true;
            return Some(Some(Script::Leave));
        }
        let Some((guid, at)) = route.waypoint else {
            // a town whose waypoint class the route does not know (Act IV): one
            // later frame, after the camp floor lift and the flame warm-up (the first town frame comes at the ready world).
            static LATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if now >= began + 4000 && !LATE.swap(true, std::sync::atomic::Ordering::Relaxed) {
                self.frame(feed, "00-town-late.png".into());
            }
            // No waypoint object yet: toward the named point ([`WAYPOINT_AT_ENV`]).
            let (Some(hint), Some(here)) = (self.waypoint_at, facts.position) else { return Some(None) };
            if self.hint_run.is_some_and(|t| now < t + RUN_EVERY_MS) || reach(hint, here) <= OPERATE_WITHIN {
                return Some(None);
            }
            self.hint_run = Some(now);
            let to = if d2r_game::client_route::on() { route_step(feed, here, hint) } else { Some(follow_route(feed, here, hint)) };
            return Some(to.map(|to| {
                eprintln!("cast script: no waypoint object yet: run to {to:?} from {here:?} (toward {hint:?})");
                Script::Run(to.0, to.1)
            }));
        };
        let Some(here) = facts.position else { return Some(None) };
        let step = match route.leg {
            Leg::Approach { run_ms, from, still, side } => {
                let (dx, dy) = (i32::from(at.0) - i32::from(here.0), i32::from(at.1) - i32::from(here.1));
                let gap = dx.abs().max(dy.abs());
                let best = self.approach_best.filter(|b| b.0 <= gap).unwrap_or((gap, now));
                self.approach_best = Some(best);
                if gap > OPERATE_WITHIN && now >= best.1 + APPROACH_STALL_MS {
                    eprintln!("{STALL_LINE}: no closer than {} subtiles to the waypoint for {} s at {here:?}; leaving (a new game, a new seed)", best.0, APPROACH_STALL_MS / 1000);
                    self.done = true;
                    return Some(Some(Script::Leave));
                }
                if dx.abs().max(dy.abs()) <= OPERATE_WITHIN {
                    route.leg = Leg::Opening { sent: now };
                    Some(Script::Operate(guid))
                } else if run_ms.is_none_or(|t| now >= t + RUN_EVERY_MS) {
                    let still = if from == Some(here) { still + 1 } else { 0 };
                    // The live-proven host route (walk-out run 20, 5/5 groups left the camp): the camp walls stalled
                    // the bare 0x04 run-to-object in duo24-28. Its carrot while the route answers and the player is
                    // not yet near its end; else the run-to-object and the sidestep below.
                    // Wait for the window's route from this cell before sending another run.
                    let routed = if d2r_game::client_route::on() {
                        let Some(routed) = route_step(feed, here, at) else { return Some(None) };
                        routed
                    } else {
                        follow_route(feed, here, at)
                    };
                    if routed != at && reach(routed, here) > HUNT_ARRIVE && still < 2 {
                        eprintln!("cast script: waypoint route: run to {routed:?} from {here:?}");
                        route.leg = Leg::Approach { run_ms: Some(now), from: Some(here), still, side };
                        Some(Script::Run(routed.0, routed.1))
                    } else if still >= 2 {
                        // Perpendicular to the direction to the waypoint, alternating sides.
                        let len = f64::from(dx * dx + dy * dy).sqrt().max(1.0);
                        let sign = if side % 2 == 0 { 1.0 } else { -1.0 };
                        let (px, py) = (-f64::from(dy) / len * sign, f64::from(dx) / len * sign);
                        let to = |v: u16, d: f64| (i32::from(v) + (d * f64::from(SIDESTEP)).round() as i32).clamp(0, i32::from(u16::MAX)) as u16;
                        let (x, y) = (to(here.0, px), to(here.1, py));
                        eprintln!("cast script: no progress at {here:?}; sidestep to [{x}, {y}]");
                        route.leg = Leg::Approach { run_ms: Some(now), from: Some(here), still: 0, side: side + 1 };
                        Some(Script::Run(x, y))
                    } else {
                        route.leg = Leg::Approach { run_ms: Some(now), from: Some(here), still, side };
                        Some(Script::RunToObject(guid))
                    }
                } else {
                    None
                }
            }
            Leg::Opening { sent } => {
                // one frame of the open menu (Current row) before the travel.
                if facts.menu == Some(guid) && hover_wp_on() && self.menu_seen.is_none_or(|t| now < t + 800) {
                    let seen = *self.menu_seen.get_or_insert(now);
                    if now >= seen + 600 && let Some(d) = &self.dump {
                        feed.dump(d.join("00-wpmenu.png"));
                        self.menu_seen = Some(seen.saturating_sub(800));
                    }
                    return Some(None);
                }
                if facts.menu == Some(guid) {
                    self.menu_seen = None;
                    route.leg = Leg::Travelling { sent: now };
                    Some(Script::Travel { object: guid, level: route.level })
                } else {
                    if now >= sent + MENU_TIMEOUT_MS {
                        eprintln!("cast script: no waypoint menu {} s after the operate (open menu {:?}); again", MENU_TIMEOUT_MS / 1000, facts.menu);
                        route.leg = Leg::Approach { run_ms: None, from: None, still: 0, side: 0 };
                    }
                    None
                }
            }
            Leg::Travelling { sent } => {
                // A waypoint at a level border: rooms of several levels, one of them the route's.
                let border = facts.level.is_none() && facts.rooms.iter().any(|&l| l != 0 && u16::from(l) == route.level);
                if facts.level == Some(route.level) || border {
                    eprintln!("cast script: arrived in level {} at {now} ms{}", route.level, if border { format!(" (rooms of levels {:?})", facts.rooms) } else { String::new() });
                    if self.multi {
                        // A route of several legs holds here, then goes on or leaves.
                        self.leg_hold = Some((now + leg_hold_ms(), self.legs.is_empty()));
                        route.leg = Leg::Approach { run_ms: None, from: None, still: 0, side: 0 };
                        return Some(None);
                    }
                    route.leg = Leg::Arrived;
                    self.ready_since = None;
                    self.first = Some(now);
                } else if now >= sent + TRAVEL_TIMEOUT_MS {
                    eprintln!("cast script: no arrival {} s after the travel; again", TRAVEL_TIMEOUT_MS / 1000);
                    route.leg = Leg::Approach { run_ms: None, from: None, still: 0, side: 0 };
                }
                None
            }
            Leg::Arrived => None,
        };
        // The hero stands at the town waypoint (its flames on screen for the waypoint check).
        if hover_wp_on() && matches!(step, Some(Script::Operate(_))) {
            self.frame(feed, "00-wp.png".into());
        }
        Some(step)
    }

    /// One session tick with the confirmed facts.
    pub fn tick(&mut self, now: u64, feed: &CastFeed, facts: Facts) -> Option<Script> {
        if self.done {
            return None;
        }
        self.other_frames(now, feed);
        let position = facts.position;
        let ready = feed.ready();
        if self.ready_seen != Some(ready) {
            eprintln!("cast script: world ready {ready} at {now} ms (position {position:?}, level {:?})", facts.level);
            self.ready_seen = Some(ready);
        }
        // The route starts on a ready world (the town frame); once begun it needs no frame, only the position.
        let route_begun = self.route.as_ref().is_some_and(|r| r.began.is_some());
        if self.started.is_none() && (ready || route_begun) && position.is_some() {
            if self.route.as_ref().is_some_and(|r| r.began.is_none()) {
                self.frame(feed, "00-town.png".into());
            }
            if let Some(step) = self.route(now, feed, facts) {
                return step;
            }
        }
        // Select before the spawn (the route has arrived, or there is none).
        if self.spawn && self.started.is_none() && !self.selected && position.is_some() && self.route.as_ref().is_none_or(|r| matches!(r.leg, Leg::Arrived)) {
            if let Some(&skill) = self.skills.first() {
                self.selected = true;
                self.step_ms = now;
                eprintln!("cast script: spawn: skill {skill} selected before the spawn at {now} ms");
                return Some(Script::Select(skill));
            }
        }
        let first = *self.first.get_or_insert(now);
        let Some(started) = self.started else {
            // After a waypoint arrival only a world that took in the arrival level
            // starts the script (live wp10: the old world stayed ready 3.3 s after the arrival, until the level
            // change reached the window, and the script cast into the closing world and left).
            let arrival_seen = arrival_seen(self.route.as_ref().map(|r| (matches!(r.leg, Leg::Arrived), r.level)), feed.ready_level());
            if feed.ready() && position.is_some() && arrival_seen {
                let since = *self.ready_since.get_or_insert(now);
                let hold = if self.spawn { 0 } else { READY_HOLD_MS };
                if now >= since + hold {
                    eprintln!("cast script: world ready, starting at {now} ms");
                    self.frame(feed, "00-ready.png".into());
                    self.started = Some(now);
                    if !self.spawn {
                        self.step_ms = now;
                    } else if self.selected {
                        eprintln!("cast script: spawn: first ready tick after the loading screen at {now} ms; the cast goes now");
                        return self.tick(now, feed, facts);
                    }
                }
            } else {
                self.ready_since = None;
                if now >= first + READY_TIMEOUT_MS {
                    eprintln!("cast script: the world was not ready in {} s; leaving", READY_TIMEOUT_MS / 1000);
                    self.done = true;
                    return Some(Script::Leave);
                }
            }
            return None;
        };
        let _ = started;
        if self.at == 0 && !self.selected {
            if let Some(step) = self.hunt.as_mut().and_then(|h| h.step(now, facts)) {
                return step;
            }
        }
        let Some(&skill) = self.skills.get(self.at) else {
            let due = (self.linger_dumps + 1) * LINGER_DUMP_MS;
            if self.linger_ms > LINGER_DEFAULT_MS && due < self.linger_ms && now >= self.step_ms + due {
                self.frame(feed, format!("zz-{due:05}.png"));
                self.linger_dumps += 1;
            }
            if now >= self.step_ms + self.linger_ms {
                eprintln!("cast script: done, leaving");
                self.done = true;
                return Some(Script::Leave);
            }
            return None;
        };
        let left = self.left.get(self.at).copied().unwrap_or(false);
        if !self.selected {
            self.selected = true;
            self.step_ms = now;
            return Some(if left { Script::SelectLeft(skill) } else { Script::Select(skill) });
        }
        if self.cast_ms.is_none() {
            if let Some(p) = facts.effects {
                if self.effects_logged != Some(p / 10) {
                    eprintln!("cast script: skill {skill} waits, the skill effects are being prepared {p}% at {now} ms");
                    self.effects_logged = Some(p / 10);
                }
                self.step_ms = now;
                return None;
            }
        }
        let select_wait = if self.gap_ms.is_some() && self.at > 0 && self.skills.get(self.at - 1) == Some(&skill) {
            0
        } else {
            SELECT_TO_CAST_MS
        };
        if self.cast_ms.is_none() && select_wait > 0 && now >= self.step_ms + select_wait {
            let hand = if left { facts.left_skill } else { facts.right_skill };
            if let Some(right) = hand.filter(|r| *r != skill) {
                if now < self.step_ms + RESELECT_MS {
                    return None;
                }
                if self.reselects < RESELECTS {
                    self.reselects += 1;
                    self.step_ms = now;
                    eprintln!("cast script: skill {skill} not confirmed ({} skill {right}) {} ms after the select; select again ({})", if left { "left" } else { "right" }, RESELECT_MS, self.reselects);
                    return Some(if left { Script::SelectLeft(skill) } else { Script::Select(skill) });
                }
                eprintln!("cast script: skill {skill} still not confirmed (right skill {right}) after {RESELECTS} selects; casting anyway");
            }
        }
        match self.cast_ms {
            None if now >= self.step_ms + select_wait => {
                let (x, y) = position?;
                self.cast_ms = Some(now);
                self.last_cast = Some((skill, now));
                self.dumps = 0;
                let p = |v: u16, d: i32| (i32::from(v) + d).clamp(0, i32::from(u16::MAX)) as u16;
                let point = CastAim::Point { x: p(x, self.offset[0]), y: p(y, self.offset[1]) };
                let aim = match (self.on_unit.get(self.at).copied().unwrap_or(false), facts.hostile_id) {
                    (true, Some(id)) => {
                        eprintln!("cast script: skill {skill} on monster {id} at {:?} (0x0D)", facts.hostile);
                        CastAim::Unit { unit_type: UNIT_MONSTER, unit_id: id }
                    }
                    (true, None) => {
                        eprintln!("cast script: skill {skill} on a monster: none in view; at a point instead (0x0C)");
                        point
                    }
                    _ => point,
                };
                self.aim = Some(aim);
                self.released = !self.held.contains(&skill);
                match self.press.get(self.at).copied().flatten() {
                    Some('c') => {
                        eprintln!("cast script: skill {skill} pressed on corpse {:?} (pointer path)", facts.corpse_id);
                        Some(Script::Press { unit: facts.corpse_id, point })
                    }
                    Some('i') => {
                        if let Some(id) = facts.ground_item_id {
                            eprintln!("cast script: skill {skill} on ground item {id} (0x0D unit_type=4)");
                            Some(Script::Cast(CastAim::Unit { unit_type: crate::casts::UNIT_ITEM, unit_id: id }))
                        } else {
                            eprintln!("cast script: skill {skill} on ground item: none on ground");
                            Some(Script::Press { unit: None, point })
                        }
                    }
                    Some(_) => {
                        eprintln!("cast script: skill {skill} pressed at the ground {point:?} (pointer path)");
                        Some(Script::Press { unit: None, point })
                    }
                    None if left => Some(Script::CastLeft(aim)),
                    None => Some(Script::Cast(aim)),
                }
            }
            Some(cast) => {
                let gap_ms = self.gap_ms.unwrap_or(CAST_TO_NEXT_MS);
                let meteor_pair = self.dump.is_some() && self.skills.as_slice() == [56, 57] && skill == 56;
                let strip = self.dump.is_some() && !self.strip.is_empty();
                let dumps_ms: Vec<u64> = if meteor_pair {
                    METEOR_PAIR_DUMPS_MS.to_vec()
                } else if strip {
                    self.strip.clone()
                } else if self.gap_ms.is_some() {
                    vec![gap_ms.min(250)]
                } else {
                    DUMPS_MS.to_vec()
                };
                // druid-skills4: a strip frame waits for the previous dump, then takes the latest due time (the
                // times passed while waiting are skipped), so the name is the time the frame shows.
                let strip_wait = strip && self.strip_asked.is_some_and(|asked| crate::ui::DUMPS.load(std::sync::atomic::Ordering::Relaxed) <= asked);
                if strip && !strip_wait {
                    while dumps_ms.get(self.dumps + 1).is_some_and(|ms| now >= cast + *ms) {
                        self.dumps += 1;
                    }
                }
                if let Some(ms) = dumps_ms.get(self.dumps).copied().filter(|ms| !strip_wait && now >= cast + *ms) {
                    if strip {
                        self.strip_asked = Some(crate::ui::DUMPS.load(std::sync::atomic::Ordering::Relaxed));
                    }
                    let name = format!("cast-{:02}-{skill}-{ms:04}.png", self.at); // the entry index: a skill listed twice (36,36u) keeps both
                    // The real time of a strip frame (a slow frame takes it late), so a video of the
                    // strip can play at the real pace.
                    if strip {
                        eprintln!("cast script: strip frame {name} at {} ms after the cast", now - cast);
                    }
                    self.frame(feed, name);
                    self.dumps += 1;
                }
                if !self.released {
                    if now < cast + HOLD_MS {
                        return self.aim.map(Script::Hold);
                    }
                    self.released = true;
                    return Some(Script::Release);
                }
                if now >= cast + gap_ms && (!(meteor_pair || strip) || self.dumps == dumps_ms.len()) {
                    let same_next = self.gap_ms.is_some() && self.skills.get(self.at + 1) == Some(&skill);
                    self.at += 1;
                    self.cast_ms = None;
                    self.selected = same_next;
                    self.reselects = 0;
                    self.step_ms = now;
                }
                None
            }
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The driver's waypoint list is the installed table's operate function 23, by record index.
    #[test]
    fn waypoint_records_are_the_operate_23_rows_by_record_index() {
        let text = ["Class,OperateFn", "A,0", "Waypoint,23", "Expansion,", "B,4", "Wp2,23"].join("|").replace(',', &(9 as char).to_string()).replace('|', &(10 as char).to_string());
        assert_eq!(waypoint_records(&text), [1, 3], "the Expansion row has no record");
        assert!(waypoint_records("Class").is_empty());
    }

    /// The strip merges [`DUMPS_MS`] with every step up to the span.
    #[test]
    fn strip_frames_merge_the_fixed_dumps() {
        assert_eq!(strip_ms("500,2000"), vec![250, 500, 600, 1000, 1100, 1500, 1800, 2000]);
        assert!(strip_ms("0,2000").is_empty());
        assert!(strip_ms("100").is_empty());
        assert_eq!(strip_ms("200,800,only"), vec![200, 400, 600, 800], "only: no DUMPS_MS");
        assert_eq!(strip_ms("100,4500").len(), 45 + 1, "600, 1100 and 1800 are steps");
    }

    fn at(x: u16, y: u16) -> Facts {
        Facts { position: Some((x, y)), ..Default::default() }
    }

    /// The route: wait for the waypoint, run to it, operate it, travel from its menu, wait for the level, then the
    /// world must be ready again for 3 s before the first select.
    #[test]
    fn the_route_takes_the_town_waypoint_before_the_casts() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        feed.set_ready_level(Some(1));
        let mut s = CastScript::new(vec![36], None);
        s.route = Some(Route { level: 3, waypoint: None, leg: Leg::Approach { run_ms: None, from: None, still: 0, side: 0 }, began: None });
        assert_eq!(s.tick(0, &feed, at(100, 100)), None, "no waypoint yet");
        s.on_object(77, 1, (120, 100));
        assert_eq!(s.tick(10, &feed, at(100, 100)), None, "another object");
        s.on_object(55, WAYPOINT_CLASS, (120, 100));
        assert_eq!(s.tick(20, &feed, at(100, 100)), Some(Script::RunToObject(55)));
        assert_eq!(s.tick(30, &feed, at(105, 100)), None, "between runs");
        assert_eq!(s.tick(1520, &feed, at(110, 100)), Some(Script::RunToObject(55)));
        assert_eq!(s.tick(2000, &feed, at(117, 101)), Some(Script::Operate(55)));
        assert_eq!(s.tick(2100, &feed, at(117, 101)), None, "menu not open yet");
        let menu = Facts { position: Some((117, 101)), menu: Some(55), level: Some(1), hostile: None, hostile_id: None, exit: None, effects: None, corpse_id: None, rooms: [0; 4], ground_item_id: None, right_skill: None, left_skill: None };
        assert_eq!(s.tick(2200, &feed, menu), Some(Script::Travel { object: 55, level: 3 }));
        assert_eq!(s.tick(2300, &feed, Facts { menu: None, ..menu }), None, "travelling");
        let there = Facts { position: Some((5000, 6000)), menu: None, level: Some(3), hostile: None, hostile_id: None, exit: None, effects: None, corpse_id: None, rooms: [0; 4], ground_item_id: None, right_skill: None, left_skill: None };
        assert_eq!(s.tick(4000, &feed, there), None, "arrived; the town world is still the ready one");
        feed.set_ready_level(Some(3)); // The world of level 3 is ready
        assert_eq!(s.tick(4010, &feed, there), None, "ready again from now");
        assert_eq!(s.tick(7010, &feed, there), None, "ready held 3 s: started");
        assert_eq!(s.tick(7020, &feed, there), Some(Script::Select(36)));
        assert_eq!(s.tick(7820, &feed, there), Some(Script::Cast(CastAim::Point { x: 5006, y: 6003 })));
    }

    /// A route of several legs travels again from the arrived level's waypoint after its hold, and
    /// the session leaves after the last hold.
    #[test]
    fn a_route_of_several_legs_travels_again_after_each_hold() {
        assert_eq!(legs(Some("103, 75,103")), (Some(103), vec![75, 103]));
        assert_eq!(legs(Some("3")), (Some(3), vec![]));
        assert_eq!(legs(None), (None, vec![]));
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![36], None);
        s.route = Some(Route { level: 103, waypoint: Some((55, (120, 100))), leg: Leg::Approach { run_ms: None, from: None, still: 0, side: 0 }, began: None });
        (s.legs, s.multi) = (vec![75], true);
        let fact = |position, menu, level| Facts { position: Some(position), menu, level: Some(level), hostile: None, hostile_id: None, exit: None, effects: None, corpse_id: None, rooms: [0; 4], ground_item_id: None, right_skill: None, left_skill: None };
        assert_eq!(s.tick(0, &feed, fact((118, 100), None, 1)), Some(Script::Operate(55)));
        assert_eq!(s.tick(100, &feed, fact((118, 100), Some(55), 1)), Some(Script::Travel { object: 55, level: 103 }));
        assert_eq!(s.tick(900, &feed, fact((5000, 5000), None, 103)), None, "arrived: the hold begins");
        s.on_object(9, WAYPOINT_CLASS, (5001, 5000)); // the arrived level's waypoint replaces the town's
        let hold = leg_hold_ms();
        assert_eq!(s.tick(900 + hold - 1, &feed, fact((5000, 5000), None, 103)), None, "holding");
        assert_eq!(s.tick(900 + hold, &feed, fact((5000, 5000), None, 103)), Some(Script::Operate(9)), "the next leg");
        assert_eq!(s.tick(1000 + hold, &feed, fact((5000, 5000), Some(9), 103)), Some(Script::Travel { object: 9, level: 75 }));
        assert_eq!(s.tick(2000 + hold, &feed, fact((7000, 7000), None, 75)), None, "arrived in the last level");
        assert_eq!(s.tick(2000 + 2 * hold, &feed, fact((7000, 7000), None, 75)), Some(Script::Leave));
    }

    /// loadperf dynfix: the roof tour budget list.
    #[test]
    fn roof_tour_budgets_parse() {
        assert_eq!(roof_tour_budgets(Some("1:8, 40:1")), vec![(1, 8), (40, 1)]);
        assert_eq!(roof_tour_budgets(Some("x,2:")), vec![]);
        assert_eq!(roof_tour_budgets(None), vec![]);
    }

    /// loadperf dynfix: the leg walk loop corners and their clamping.
    #[test]
    fn leg_walk_targets() {
        assert_eq!(leg_walk_target((100, 100), 12, 0), (112, 100));
        assert_eq!(leg_walk_target((100, 100), 12, 3), (88, 112));
        assert_eq!(leg_walk_target((100, 100), 12, 8), (112, 100), "the loop repeats");
        assert_eq!(leg_walk_target((5, 5), 12, 5), (0, 0), "clamped at the map origin");
    }

    /// Two runs without progress: sidestep perpendicular to the waypoint direction, alternating sides.
    #[test]
    fn a_blocked_approach_sidesteps() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![36], None);
        s.route = Some(Route { level: 3, waypoint: Some((55, (120, 100))), leg: Leg::Approach { run_ms: None, from: None, still: 0, side: 0 }, began: None });
        let here = at(100, 100);
        assert_eq!(s.tick(0, &feed, here), Some(Script::RunToObject(55)));
        assert_eq!(s.tick(1500, &feed, here), Some(Script::RunToObject(55)), "one run without progress");
        assert_eq!(s.tick(3000, &feed, here), Some(Script::Run(100, 108)), "two: sidestep to one side");
        assert_eq!(s.tick(4500, &feed, at(100, 108)), Some(Script::RunToObject(55)));
        assert_eq!(s.tick(6000, &feed, at(100, 108)), Some(Script::RunToObject(55)));
        assert_eq!(s.tick(7500, &feed, at(100, 108)), Some(Script::Run(97, 101)), "then the other side");
    }

    /// 0x95 mana is logged only after the casts began and only when it changes, with the time since the last cast.
    #[test]
    fn mana_changes_are_logged_between_casts() {
        let mut s = CastScript::new(vec![36], None);
        assert_eq!(s.on_vitals(0, 900), None, "before the casts");
        s.started = Some(100);
        assert_eq!(s.on_vitals(150, 900), None, "unchanged");
        s.last_cast = Some((36, 1000));
        assert_eq!(s.on_vitals(1040, 897).as_deref(), Some("cast script: 0x95 mana 897 (-3), 40 ms after the skill 36 cast"));
    }

    #[test]
    fn a_waypoint_menu_that_never_opens_is_operated_again() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![36], None);
        s.route = Some(Route { level: 3, waypoint: Some((55, (120, 100))), leg: Leg::Approach { run_ms: None, from: None, still: 0, side: 0 }, began: None });
        assert_eq!(s.tick(0, &feed, at(119, 100)), Some(Script::Operate(55)));
        assert_eq!(s.tick(MENU_TIMEOUT_MS, &feed, at(119, 100)), None, "timed out: approach again");
        assert_eq!(s.tick(MENU_TIMEOUT_MS + 1, &feed, at(119, 100)), Some(Script::Operate(55)));
        assert_eq!(s.tick(ROUTE_TIMEOUT_MS, &feed, at(119, 100)), Some(Script::Leave));
    }

    #[test]
    fn the_script_waits_for_the_world_then_selects_casts_and_leaves() {
        let feed = CastFeed::default();
        let mut s = CastScript::new(vec![36, 40], Some("dumps".into()));
        assert_eq!(s.tick(0, &feed, at(100, 200)), None);
        feed.set_ready(true);
        assert_eq!(s.tick(10, &feed, at(100, 200)), None);
        assert_eq!(s.tick(3010, &feed, at(100, 200)), None, "ready held 3 s: started");
        assert_eq!(feed.take_dumps(), vec![PathBuf::from("dumps").join("00-ready.png")]);
        let mut t = 3010;
        let mut out = Vec::new();
        while t < 20_000 {
            t += 10;
            if let Some(o) = s.tick(t, &feed, at(100, 200)) {
                out.push((t, o));
            }
        }
        let kinds: Vec<_> = out.iter().map(|(_, o)| o).collect();
        assert_eq!(kinds, [
            &Script::Select(36),
            &Script::Cast(CastAim::Point { x: 106, y: 203 }),
            &Script::Select(40),
            &Script::Cast(CastAim::Point { x: 106, y: 203 }),
            &Script::Leave,
        ]);
        assert_eq!(feed.take_dumps().len(), 8, "four frames per cast");
    }

    /// sorc-skills2 (CL1.skill-45): an `l` entry selects and casts with the left hand and waits for the server's left
    /// skill, not the right one.
    #[test]
    fn a_left_entry_selects_and_casts_with_the_left_hand() {
        assert!(left("45l") && left("45ul") && !left("45") && !left("45u"));
        assert_eq!(entry("45l"), Some((45, false, false)));
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![45], None);
        s.left = vec![true];
        let old = Facts { position: Some((100, 200)), right_skill: Some(45), left_skill: Some(0), ..Facts::default() };
        assert_eq!(s.tick(0, &feed, old), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, old), None, "starts");
        let t0 = READY_HOLD_MS + 1;
        assert_eq!(s.tick(t0, &feed, old), Some(Script::SelectLeft(45)));
        assert_eq!(s.tick(t0 + SELECT_TO_CAST_MS, &feed, old), None, "the right hand holding 45 does not count: no cast");
        assert_eq!(s.tick(t0 + RESELECT_MS, &feed, old), Some(Script::SelectLeft(45)), "select again");
        let now = Facts { left_skill: Some(45), ..old };
        let t1 = t0 + RESELECT_MS + SELECT_TO_CAST_MS;
        assert!(matches!(s.tick(t1, &feed, now), Some(Script::CastLeft(CastAim::Point { .. }))));
    }

    /// A cast waits for the server's right skill; an unconfirmed select goes again, then casts.
    #[test]
    fn the_cast_waits_for_the_confirmed_right_skill() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![251], None);
        let old = Facts { position: Some((100, 200)), right_skill: Some(266), ..Facts::default() };
        assert_eq!(s.tick(0, &feed, old), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, old), None, "starts");
        let t0 = READY_HOLD_MS + 1;
        assert_eq!(s.tick(t0, &feed, old), Some(Script::Select(251)));
        assert_eq!(s.tick(t0 + SELECT_TO_CAST_MS, &feed, old), None, "266 is still the right skill: no cast");
        assert_eq!(s.tick(t0 + RESELECT_MS, &feed, old), Some(Script::Select(251)), "select again");
        let now = Facts { right_skill: Some(251), ..old };
        let t1 = t0 + RESELECT_MS + SELECT_TO_CAST_MS;
        assert_eq!(s.tick(t1, &feed, now), Some(Script::Cast(CastAim::Point { x: 106, y: 203 })));
        let mut never = CastScript::new(vec![251], None);
        never.tick(0, &feed, old);
        never.tick(READY_HOLD_MS, &feed, old);
        let mut t = READY_HOLD_MS;
        let mut out = Vec::new();
        while out.len() < 5 && t < 60_000 {
            t += 10;
            if let Some(o) = never.tick(t, &feed, old) { out.push(o) }
        }
        assert_eq!(out.iter().filter(|o| matches!(o, Script::Select(251))).count(), 1 + usize::from(RESELECTS));
        assert!(matches!(out.last(), Some(Script::Cast(_))), "after the last select the cast goes anyway: {out:?}");
    }

    #[test]
    fn a_held_entry_holds_then_releases() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![41], None);
        s.held = vec![41];
        let facts = Facts { position: Some((100, 200)), ..Facts::default() };
        assert_eq!(s.tick(0, &feed, facts), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, facts), None, "starts");
        assert_eq!(s.tick(READY_HOLD_MS + 1, &feed, facts), Some(Script::Select(41)));
        let at = READY_HOLD_MS + 1 + SELECT_TO_CAST_MS;
        let aim = CastAim::Point { x: 106, y: 203 };
        assert_eq!(s.tick(at, &feed, facts), Some(Script::Cast(aim)));
        assert_eq!(s.tick(at + 40, &feed, facts), Some(Script::Hold(aim)));
        assert_eq!(s.tick(at + HOLD_MS - 1, &feed, facts), Some(Script::Hold(aim)));
        assert_eq!(s.tick(at + HOLD_MS, &feed, facts), Some(Script::Release));
        assert_eq!(s.tick(at + HOLD_MS + 1, &feed, facts), None);
    }

    #[test]
    fn a_world_that_never_gets_ready_ends_the_run() {
        let feed = CastFeed::default();
        let mut s = CastScript::new(vec![36], None);
        assert_eq!(s.tick(0, &feed, Facts::default()), None);
        assert_eq!(s.tick(READY_TIMEOUT_MS, &feed, Facts::default()), Some(Script::Leave));
        assert_eq!(s.tick(READY_TIMEOUT_MS + 1, &feed, Facts::default()), None);
    }

    /// The hunt explores east, then runs to a seen monster, and starts the casts once one is within reach; the linger
    /// keeps the session after the last cast and dumps a frame every 2 s.
    #[test]
    fn the_hunt_finds_a_monster_and_the_linger_waits() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![57], Some("d".into()));
        s.hunt = Some(Hunt::new(10));
        s.linger_ms = 6000;
        let here = at(100, 100);
        assert_eq!(s.tick(0, &feed, here), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, here), None, "started");
        let t = READY_HOLD_MS + 1;
        assert_eq!(s.tick(t, &feed, here), Some(Script::Run(110, 100)), "first leg east (115, 100), one 10-subtile step");
        assert_eq!(s.tick(t + 10, &feed, at(105, 100)), None, "between runs");
        assert_eq!(s.tick(t + RUN_EVERY_MS, &feed, at(114, 100)), Some(Script::Run(114, 110)), "leg reached: south");
        let seen = Facts { position: Some((114, 110)), hostile: Some((140, 112)), ..Facts::default() };
        assert_eq!(s.tick(t + 2 * RUN_EVERY_MS, &feed, seen), Some(Script::Run(124, 111)), "a step toward the monster");
        let near = Facts { position: Some((132, 112)), hostile: Some((140, 112)), ..Facts::default() };
        assert_eq!(s.tick(t + 3 * RUN_EVERY_MS, &feed, near), Some(Script::Select(57)), "within 10: casts");
        let c = t + 3 * RUN_EVERY_MS + SELECT_TO_CAST_MS;
        assert_eq!(s.tick(c, &feed, near), Some(Script::Cast(CastAim::Point { x: 138, y: 115 })));
        let _ = feed.take_dumps();
        let mut leave = None;
        for ms in (c..c + 20_000).step_by(10) {
            if s.tick(ms, &feed, near) == Some(Script::Leave) {
                leave = Some(ms);
                break;
            }
        }
        assert_eq!(leave, Some(c + CAST_TO_NEXT_MS + 6000), "linger 6 s after the last step");
        let names: Vec<String> =
            feed.take_dumps().into_iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
        assert!(names.ends_with(&["zz-02000.png".to_string(), "zz-04000.png".to_string()]), "{names:?}");
    }

    /// Live run 21: casts sent while castbg still prepares the skill effects are refused by the client ("not
    /// presented"), so the script selects its skill but holds the cast until the effects are ready.
    #[test]
    fn the_script_holds_its_cast_while_the_skill_effects_are_prepared() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![36], None);
        let here = at(100, 100);
        assert_eq!(s.tick(0, &feed, here), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, here), None, "started");
        let preparing = Facts { effects: Some(98), ..here };
        assert_eq!(s.tick(READY_HOLD_MS + 10, &feed, preparing), Some(Script::Select(36)));
        for ms in (READY_HOLD_MS + 20..READY_HOLD_MS + 40_000).step_by(100) {
            assert_eq!(s.tick(ms, &feed, preparing), None, "held at {ms} ms");
        }
        let ready_at = READY_HOLD_MS + 40_000;
        let cast = (ready_at..ready_at + 10_000).step_by(10).find_map(|ms| match s.tick(ms, &feed, here) {
            Some(Script::Cast(_)) => Some(ms),
            _ => None,
        });
        assert!(cast.is_some_and(|ms| ms - ready_at <= SELECT_TO_CAST_MS), "cast once the effects are ready: {cast:?}");
    }

    /// Duo observer (`watch`): no casts; every other player's cast seen after the start dumps frames at DUMPS_MS,
    /// and the script leaves after its linger.
    #[test]
    fn the_watch_script_dumps_frames_after_other_players_casts() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![], Some("d".into()));
        s.watch = true;
        s.linger_ms = 9000;
        let here = at(100, 100);
        s.on_other_cast(0, 36); // before the start: not kept
        assert_eq!(s.tick(0, &feed, here), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, here), None, "started");
        let _ = feed.take_dumps();
        let t = READY_HOLD_MS + 100;
        s.on_other_cast(t, 47);
        let mut leave = None;
        for ms in (t..t + 20_000).step_by(10) {
            match s.tick(ms, &feed, here) {
                Some(Script::Leave) => {
                    leave = Some(ms);
                    break;
                }
                None => {}
                other => panic!("the watch script casts nothing: {other:?}"),
            }
        }
        assert_eq!(leave, Some(READY_HOLD_MS + 9000));
        let names: Vec<String> =
            feed.take_dumps().into_iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
        for ms in DUMPS_MS {
            assert!(names.contains(&format!("other-00-47-{ms:04}.png")), "{names:?}");
        }
        assert!(!names.iter().any(|n| n.contains("-36-")), "{names:?}");
    }

    /// A planned death of a duo run: a known player's name with a new 0x59 id is its corpse (one line, frames at
    /// DUMPS_MS); the first id, a repeated corpse id and the 0x74 of the same corpse add nothing.
    #[test]
    fn a_player_corpse_dumps_frames_once() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![], Some("d".into()));
        s.watch = true;
        s.linger_ms = 9000;
        let here = at(100, 100);
        assert_eq!(s.on_player_assigned(0, 2, b"SorcB\0\0"), None, "the player itself");
        assert_eq!(s.tick(0, &feed, here), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, here), None, "started");
        let _ = feed.take_dumps();
        let t = READY_HOLD_MS + 100;
        assert_eq!(s.on_player_assigned(t, 2, b"SorcB"), None, "the same id again");
        assert_eq!(s.on_player_assigned(t, 3, b"sorcb").as_deref(), Some(&*format!("0x59 corpse 3 of player 2 (sorcb) at {t} ms")));
        assert_eq!(s.on_player_assigned(t + 5, 3, b"SorcB"), None, "one line per corpse");
        s.on_corpse(t + 5, 3);
        for ms in (t..t + 3_000).step_by(10) {
            let _ = s.tick(ms, &feed, here);
        }
        let names: Vec<String> =
            feed.take_dumps().into_iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
        for ms in DUMPS_MS {
            assert_eq!(names.iter().filter(|n| **n == format!("corpse-00-{ms:04}.png")).count(), 1, "{names:?}");
        }
        assert!(!names.iter().any(|n| n.starts_with("corpse-01")), "{names:?}");
    }

    /// Walk out of the camp toward the nearest revealed Moor room, with no monster
    /// taken in town (the NPCs are monster units), then the hunt as before.
    #[test]
    fn the_walk_out_leaves_the_town_before_the_hunt_takes_a_monster() {
        // A camp room at tiles (896, 1120) and two Moor rooms; the player in the camp at subtile (4490, 5610).
        let rooms = [(1, 896, 1120), (2, 904, 1120), (2, 904, 1136)];
        assert_eq!(walk_facts(&rooms, (4490, 5610), 2), (Some((4540, 5620)), false), "the nearest Moor room centre");
        assert_eq!(walk_facts(&rooms, (4525, 5610), 2), (None, true), "in the Moor room at tiles 904..912");
        assert_eq!(walk_facts(&rooms[..1], (4490, 5610), 2), (None, false), "no Moor room revealed yet");
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![57], None);
        s.hunt = Some(Hunt::new(8));
        s.walkout = Some(2);
        assert_eq!(s.walkout(), Some(2));
        let here = at(4490, 5610);
        assert_eq!(s.tick(0, &feed, here), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, here), None, "started");
        let t = READY_HOLD_MS + 1;
        let camp = Facts { position: Some((4490, 5610)), exit: Some((4540, 5620)), ..Facts::default() };
        assert_eq!(s.tick(t, &feed, camp), Some(Script::Run(4500, 5612)), "toward the Moor room, one 10-subtile step");
        let early = Facts { position: Some((4500, 5612)), exit: Some((4540, 5620)), ..Facts::default() };
        assert_eq!(s.tick(t + HUNT_REARM_MS, &feed, early), Some(Script::Run(4510, 5614)), "step reached: the next run early");
        let out = Facts { position: Some((4525, 5612)), hostile: Some((4530, 5615)), ..Facts::default() };
        assert_eq!(s.tick(t + HUNT_REARM_MS + 1, &feed, out), Some(Script::Select(57)), "out, a monster within 8: casts");
        assert_eq!(s.walkout(), None, "the walk-out ends with the hunt");
    }

    /// The plan walk-out (live run 18): toward the nearest Moor room while in the camp, then deeper into the Moor; a
    /// blocked run (two runs without progress) takes an explore leg instead.
    /// Live run 19: the walk-out follows the window's route: it asks once, runs straight until the answer, then takes
    /// the last route point within one hunt step; off the route it asks again; an empty answer runs straight.
    #[test]
    fn the_walk_out_follows_the_window_route() {
        let feed = CastFeed::default();
        let follow_route = follow_carrot;
        assert_eq!(follow_route(&feed, (100, 100), (200, 100)), (200, 100), "no route yet: straight");
        assert_eq!(feed.take_route_ask(), Some(([100, 100], [200, 100])));
        feed.set_route([200, 100], vec![[100, 105], [100, 110], [105, 110], [110, 110], [130, 110], [200, 100]]);
        assert_eq!(follow_route(&feed, (100, 101), (200, 100)), (110, 110), "the last point within one step");
        assert_eq!(feed.take_route_ask(), None);
        assert_eq!(follow_route(&feed, (112, 110), (200, 100)), (130, 110), "a far next point: the step clips it");
        assert_eq!(follow_route(&feed, (100, 160), (200, 100)), (200, 100), "off the route");
        assert_eq!(feed.take_route_ask(), Some(([100, 160], [200, 100])), "asks again");
        assert_eq!(follow_route(&feed, (100, 101), (300, 100)), (300, 100), "another target");
        feed.take_route_ask();
        feed.set_route([300, 100], Vec::new());
        assert_eq!(follow_route(&feed, (100, 101), (300, 100)), (300, 100), "no route found: straight");
        assert_eq!(feed.take_route_ask(), None, "and no new ask");
    }

    #[test]
    fn the_plan_walk_out_heads_for_the_nearest_moor_room_then_deeper() {
        // Camp tiles 900..940 x 1100..1140; Moor rooms east of it (940..948) and further east (948..980).
        let plan = [(1, [900, 1100, 40, 40]), (2, [940, 1104, 8, 8]), (2, [948, 1096, 32, 40])];
        assert_eq!(plan_walk_facts(&plan[..1], (4600, 5600), 2), None, "no Moor room in the plan yet");
        assert_eq!(plan_walk_facts(&plan, (4600, 5600), 2), Some((Some((4720, 5540)), false)), "the nearest Moor room's centre");
        assert_eq!(plan_walk_facts(&plan, (4705, 5525), 2), Some((Some((4800, 5580)), true)), "out: the Moor's centre");
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![57], None);
        s.hunt = Some(Hunt::new(8));
        s.walkout = Some(2);
        let here = at(4600, 5600);
        assert_eq!(s.tick(0, &feed, here), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, here), None, "started");
        let t = READY_HOLD_MS + 1;
        let camp = Facts { position: Some((4600, 5600)), exit: Some((4720, 5540)), ..Facts::default() };
        assert_eq!(s.tick(t, &feed, camp), Some(Script::Run(4610, 5595)), "toward the Moor room");
        let stuck = Facts { position: Some((4600, 5600)), exit: Some((4720, 5540)), ..Facts::default() };
        assert_eq!(s.tick(t + RUN_EVERY_MS, &feed, stuck), Some(Script::Run(4610, 5595)), "one run without progress");
        assert!(matches!(s.tick(t + 2 * RUN_EVERY_MS, &feed, stuck), Some(Script::Run(x, y)) if (x, y) != (4610, 5595)), "blocked: an explore leg");
    }

    #[test]
    fn the_hunt_gives_up_after_its_timeout() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![57], None);
        s.hunt = Some(Hunt::new(10));
        assert_eq!(s.tick(0, &feed, at(100, 100)), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, at(100, 100)), None);
        assert!(matches!(s.tick(READY_HOLD_MS + 1, &feed, at(100, 100)), Some(Script::Run(..))));
        assert_eq!(s.tick(READY_HOLD_MS + 1 + HUNT_TIMEOUT_MS, &feed, at(100, 100)), Some(Script::Select(57)));
    }

    /// The waypoint approach waits for a route from the player's current cell and replans stale routes.
    #[test]
    fn the_waypoint_approach_runs_the_route_leg_from_here() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![36], None);
        s.route = Some(Route { level: 3, waypoint: None, leg: Leg::Approach { run_ms: None, from: None, still: 0, side: 0 }, began: None });
        s.on_object(55, WAYPOINT_CLASS, (160, 100));
        assert_eq!(s.tick(0, &feed, at(100, 100)), Some(Script::RunToObject(55)), "before the window's first answer: as before");
        assert_eq!(feed.take_route_ask(), Some(([100, 100], [160, 100])));
        // [start, first leg, the leg after it]
        feed.set_route([160, 100], vec![[100, 100], [130, 110], [157, 100]]);
        assert_eq!(s.tick(1500, &feed, at(100, 100)), Some(Script::Run(130, 110)), "the first leg");
        assert_eq!(feed.take_route_ask(), None);
        // stall: a leg is checked from the cell the route was planned at only; one sub-tile off, plan again
        assert_eq!(route_step(&feed, (101, 101), (160, 100)), None, "planned one sub-tile off: asks from here");
        assert_eq!(feed.take_route_ask(), Some(([101, 101], [160, 100])));
        feed.set_route([160, 100], vec![[100, 100], [130, 110], [157, 100]]);
        assert_eq!(s.tick(3000, &feed, at(130, 110)), None, "planned at another start: asks from here, sends nothing");
        assert_eq!(feed.take_route_ask(), Some(([130, 110], [160, 100])));
        feed.set_route([160, 100], vec![[130, 110], [157, 100]]);
        assert_eq!(s.tick(3001, &feed, at(130, 110)), Some(Script::Run(157, 100)));
        assert_eq!(s.tick(4501, &feed, at(157, 100)), Some(Script::Operate(55)));
        // the window has no route (empty answer): the run to the object
        let mut s = CastScript::new(vec![36], None);
        s.route = Some(Route { level: 3, waypoint: None, leg: Leg::Approach { run_ms: None, from: None, still: 0, side: 0 }, began: None });
        s.on_object(55, WAYPOINT_CLASS, (160, 100));
        feed.set_route([160, 100], Vec::new());
        assert_eq!(s.tick(5000, &feed, at(100, 100)), Some(Script::RunToObject(55)));
        assert_eq!(route_step(&feed, (100, 100), (160, 100)), Some((160, 100)), "no route: the target");
    }

    /// A `u` entry casts on the nearest monster (0x0D); at a point when none is in view.
    #[test]
    fn a_u_entry_casts_on_the_nearest_monster() {
        assert_eq!(entry(" 36u"), Some((36, false, true)));
        assert_eq!(entry("59hu"), Some((59, true, true)));
        assert_eq!(entry("51"), Some((51, false, false)));
        assert_eq!(entry("watch"), None);
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![36, 36], None);
        s.on_unit = vec![false, true];
        let seen = Facts { position: Some((100, 200)), hostile: Some((110, 204)), hostile_id: Some(4242), ..Facts::default() };
        assert_eq!(s.tick(0, &feed, seen), None);
        assert_eq!(s.tick(READY_HOLD_MS, &feed, seen), None, "started");
        assert_eq!(s.tick(READY_HOLD_MS + 1, &feed, seen), Some(Script::Select(36)));
        let t = READY_HOLD_MS + 1 + SELECT_TO_CAST_MS;
        assert_eq!(s.tick(t, &feed, seen), Some(Script::Cast(CastAim::Point { x: 106, y: 203 })), "plain entry: a point");
        let t = t + CAST_TO_NEXT_MS;
        assert_eq!(s.tick(t, &feed, seen), None, "next entry");
        assert_eq!(s.tick(t + 1, &feed, seen), Some(Script::Select(36)));
        let t = t + 1 + SELECT_TO_CAST_MS;
        assert_eq!(s.tick(t, &feed, seen), Some(Script::Cast(CastAim::Unit { unit_type: 1, unit_id: 4242 })));
    }

    /// Leave after 20 seconds without progress toward the waypoint.
    #[test]
    fn a_stalled_waypoint_walk_leaves() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CastScript::new(vec![36], None);
        s.route = Some(Route { level: 3, waypoint: None, leg: Leg::Approach { run_ms: None, from: None, still: 0, side: 0 }, began: None });
        s.on_object(55, WAYPOINT_CLASS, (160, 100));
        let _ = feed.take_route_ask();
        assert_eq!(s.tick(0, &feed, at(100, 100)), Some(Script::RunToObject(55)));
        assert!(s.tick(10_000, &feed, at(120, 100)).is_some(), "closer: the clock restarts");
        assert_ne!(s.tick(29_000, &feed, at(120, 105)), Some(Script::Leave), "19 s without getting closer (gap 40 again)");
        assert_eq!(s.tick(30_000, &feed, at(120, 105)), Some(Script::Leave), "20 s: stalled");
        assert_eq!(s.tick(30_100, &feed, at(120, 105)), None, "done");
    }
}

/// `route` = (arrived, route level). No route, or a route still under way: true;
/// after an arrival: only when the ready world took in that level.
fn arrival_seen(route: Option<(bool, u16)>, ready_level: Option<u16>) -> bool {
    match route {
        Some((true, level)) => ready_level == Some(level),
        _ => true,
    }
}

#[cfg(test)]
mod spawn_tests {
    use super::*;

    /// The skill is selected before the world is ready, the cast goes on the first ready
    /// tick (no 3 s hold).
    #[test]
    fn spawn_selects_before_and_casts_on_the_first_ready_tick() {
        let feed = CastFeed::default();
        let mut s = CastScript::new(vec![40], None);
        s.spawn = true;
        let here = Facts { position: Some((100, 100)), menu: None, level: Some(3), hostile: None, hostile_id: None, exit: None, effects: None, corpse_id: None, rooms: [0; 4], ground_item_id: None, right_skill: None, left_skill: None };
        assert_eq!(s.tick(0, &feed, here), Some(Script::Select(40)), "selected during the loading screen");
        assert_eq!(s.tick(500, &feed, here), None, "not ready yet");
        feed.set_ready(true);
        assert_eq!(s.tick(1000, &feed, here), Some(Script::Cast(CastAim::Point { x: 106, y: 103 })), "cast on the first ready tick");
    }
}

#[cfg(test)]
mod arrive_tests {
    /// The old world's ready flag does not start the script after an arrival.
    #[test]
    fn arrive_waits_for_the_world_of_the_arrival_level() {
        use super::arrival_seen as seen;
        assert!(seen(None, None), "no route");
        assert!(seen(Some((false, 5)), Some(1)), "route under way");
        assert!(!seen(Some((true, 5)), Some(1)), "arrived in 5, the ready world is still the camp's");
        assert!(!seen(Some((true, 5)), None), "the reopened world is not ready yet");
        assert!(seen(Some((true, 5)), Some(5)));
        assert!(seen(Some((true, 3)), Some(3)), "a level inside the group: the open world confirms it (Same)");
    }
}

/// Other players' cast effects (`d2r_render::world_host::client::other_casts`, `cast::player_caster`).
#[cfg(all(test, feature = "world"))]
mod other_casts_tests {
    use d2r_render::world_host::client::other_casts::{OtherCasts, Step};

    /// NET.client-local-hero-class-fx: the local hero of every class runs the world's own effects of the scene tick
    /// (torch flames, monster clip effects, enchant missiles, monster cast overlays) from the first world frame;
    /// only the Sorceress loads the Avatars avatar.
    #[test]
    fn every_class_runs_the_world_effects() {
        use d2r_render::world_host::client::plan;
        let names = ["Amazon", "Sorceress", "Necromancer", "Paladin", "Barbarian", "Druid", "Assassin"];
        for (class, name) in names.iter().enumerate() {
            let p = plan(class as u8);
            assert!(p.world_fx, "{name}: world effects");
            assert_eq!(p.avatar, class == 1, "{name}: avatar");
        }
    }

    #[test]
    fn an_other_cast_effect_starts_once_per_serial_when_its_clip_plays() {
        let mut o = OtherCasts::default();
        assert_eq!(o.step(7, None, false, 0.1), Step::Idle);
        assert_eq!(o.step(7, Some(1), false, 0.1), Step::Wait, "the clip does not play yet");
        assert_eq!(o.step(7, Some(1), true, 0.1), Step::Start);
        assert_eq!(o.step(7, Some(1), true, 0.1), Step::Idle, "the same serial never starts twice");
        assert_eq!(o.step(7, Some(2), true, 0.1), Step::Start, "a new serial starts");
        assert_eq!(o.step(8, Some(2), true, 0.1), Step::Start, "per unit");
        let mut waited = Step::Wait;
        for _ in 0..30 {
            waited = o.step(7, Some(3), false, 0.1);
            if waited != Step::Wait {
                break;
            }
        }
        assert_eq!(waited, Step::Withhold, "a clip that never plays is withheld once");
        assert_eq!(o.step(7, Some(3), true, 0.1), Step::Idle, "and never starts later");
    }

    /// Step 1 of the other-player casts: the new entry (`attach_other`) fed with the local avatar's numbers
    /// (actor, transform, entry clip) draws the same frames as today's local path, for Fire Bolt, Fire Wall and
    /// Blizzard (every draw of 240 frames: instance order, record, simulation frame, live data).
    #[test]
    #[ignore = "needs the installed game (D2R_ROOT, D2R_GAME_FILES); packs the Sorceress cast entry when missing"]
    fn the_other_cast_entry_draws_the_local_frames_with_the_local_numbers() {
        let root = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").expect("D2R_ROOT"));
        let r = d2r_render::map_particles::cast::player_caster::same_frames(&root, &[36, 51, 59], 240).unwrap();
        for (skill, frames, draws, first) in &r {
            println!("same_frames skill {skill}: {frames} frames, {draws} draws, first differing frame {first:?}");
        }
        assert!(r.iter().all(|(_, _, draws, _)| *draws > 0), "every skill draws: {r:?}");
        assert!(r.iter().all(|(_, _, _, first)| first.is_none()), "the same frames: {r:?}");
    }
}

/// Exercise both sides of a two-client town cast. The Sorceress tries Fire Bolt, Fire Wall, Teleport,
/// left-hand Fire Bolt and Fire Bolt targeting the Paladin. Frozen Armor (`InTown` 1) is the control.
#[cfg(test)]
mod town_cast_replay_tests {
    use d2_gs::d2gs::{decode_world_typed, Position, WorldEvent};
    use d2_gs::skill_casts::CastHand;
    use d2_gs::skill_packets::LocalSkills;

    use crate::casts::{CastAim, CastFacts, CastGuard, CastRefusal, SkillCosts};
    use crate::play::movement::others::{OtherPose, OthersTracker, OthersView};

    const A: &str = include_str!("wire/fixtures/town_duo_a.txt");
    const B: &str = include_str!("wire/fixtures/town_duo_b.txt");
    /// A's unit id on both clients.
    const CASTER: u32 = 1;

    /// Read client frames (`c2s` true) and split each server read into frames as the session
    /// does (`decode_world_typed`; the bootstrap reads 0xAF, 0x00 and the 8-byte 0x01 first).
    fn replay(capture: &str, mut f: impl FnMut(u64, bool, Option<&WorldEvent>, &[u8])) {
        let (mut pending, mut bootstrap) = (Vec::new(), 1 + 1 + 8usize);
        for line in capture.lines().filter(|l| !l.starts_with('#')) {
            let mut it = line.split(' ');
            let (ms, dir, data) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
            let ms: u64 = ms.parse().unwrap();
            let bytes: Vec<u8> = (0..data.len()).step_by(2).map(|i| u8::from_str_radix(&data[i..i + 2], 16).unwrap()).collect();
            if dir == "c2s" {
                f(ms, true, None, &bytes);
                continue;
            }
            if bootstrap > 0 {
                bootstrap = bootstrap.saturating_sub(bytes.len());
                continue;
            }
            pending.extend_from_slice(&bytes);
            let mut at = 0;
            while let Some((event, length)) = decode_world_typed(&pending[at..]).expect("frames") {
                f(ms, false, Some(&event), &pending[at..at + length]);
                at += length;
            }
            pending.drain(..at);
        }
        assert!(pending.is_empty(), "unframed rest");
    }

    /// The caster: no server message answers a refused town cast (no 0x4C / 0x4D cast, no 0x15 position, no 0x0D of
    /// its own unit) until its next client frame, so nothing would confirm a presented effect or move a Teleport; and
    /// the client's town gate refuses those skills before sending, so nothing is presented. The control Frozen Armor
    /// passes the gate.
    #[test]
    fn a_town_refused_cast_gets_no_reply_and_the_town_gate_presents_nothing_live77() {
        // 1. Pair each cast command with replies for the caster until the next client frame.
        let mut casts: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let mut selected: Vec<u16> = Vec::new();
        replay(A, |_, c2s, _, frame| {
            if c2s {
                match frame[0] {
                    0x3C => selected.push(u16::from_le_bytes([frame[1], frame[2]])),
                    _ => casts.push((frame.to_vec(), Vec::new())),
                }
                return;
            }
            let own = |at: usize| frame.len() >= at + 4 && frame[at - 1] == 0 && u32::from_le_bytes([frame[at], frame[at + 1], frame[at + 2], frame[at + 3]]) == CASTER;
            if let Some((_, replies)) = casts.last_mut() {
                if matches!(frame[0], 0x4C | 0x4D | 0x0D | 0x15) && own(2) {
                    replies.push(frame[0]);
                }
            }
        });
        assert_eq!(selected, [36, 51, 54, 36, 36, 40], "the live77 selects (0x3C)");
        assert_eq!(casts.iter().map(|(c, _)| c[0]).collect::<Vec<_>>(), [0x0C, 0x0C, 0x0C, 0x05, 0x0D, 0x0C], "the live77 casts");
        for (i, (cast, replies)) in casts.iter().enumerate().take(5) {
            assert!(replies.is_empty(), "refused town cast {i} ({:02x}, skill {}): the caster got {replies:02x?}", cast[0], selected[i]);
        }
        // 2. Check the skills.txt `InTown` gate with record indices matching skill ids.
        let mut t = String::from("skill\t*Id\tleftskill\tminmana\tmanashift\tmana\tlvlmana\tpassive\trepeat\tInTown\n");
        for i in 0..=64u16 {
            let row = match i {
                36 => "1\t1\t7\t5\t0\t\t\t",
                40 => "0\t1\t8\t7\t1\t\t\t1",
                51 => "0\t1\t8\t22\t1\t\t\t",
                54 => "0\t1\t8\t24\t-1\t\t\t",
                _ => "\t\t\t\t\t\t\t",
            };
            t.push_str(&format!("s{i}\t{i}\t{row}\n"));
        }
        let guard = CastGuard::new(Some(SkillCosts::parse(&t).unwrap()));
        let mut b = vec![0x94, 4, 1, 0, 0, 0];
        for s in [36u16, 40, 51, 54] {
            b.extend(s.to_le_bytes());
            b.push(20);
        }
        let (packet, _) = d2_gs::d2gs::decode_world(&b).unwrap().unwrap();
        let mut skills = LocalSkills::new();
        skills.set_player(CASTER, 1);
        let WorldEvent::Skill(p) = packet else { panic!("{packet:?}") };
        skills.on_packet(&p);
        let player_b = |kind: u8, id: u32| (kind == 0 && id == 2).then_some(Position { x: 0x1561, y: 0x1264 });
        let point = CastAim::Point { x: 0x1566, y: 0x1266 };
        let on_b = CastAim::Unit { unit_type: 0, unit_id: 2 };
        for (hand, skill, aim) in [(CastHand::Right, 36, point), (CastHand::Right, 51, point), (CastHand::Right, 54, point), (CastHand::Left, 36, point), (CastHand::Right, 36, on_b)] {
            let (left, right) = if hand == CastHand::Left { (Some(skill), None) } else { (None, Some(skill)) };
            let facts = CastFacts { player: Some(CASTER), position: Some(Position { x: 0x1561, y: 0x1264 }), left_skill: left, right_skill: right, mana: Some(500), skills: &skills, unit_at: &player_b, in_town: true, granted: &[], skill_delay: false, charged_hand: [false; 2] };
            assert_eq!(guard.plan(&facts, hand, aim, false), Err(CastRefusal::InTown(skill)), "skill {skill} {hand:?} in town");
        }
        let facts = CastFacts { player: Some(CASTER), position: Some(Position { x: 0x1561, y: 0x1264 }), left_skill: None, right_skill: Some(40), mana: Some(500), skills: &skills, unit_at: &player_b, in_town: true, granted: &[], skill_delay: false, charged_hand: [false; 2] };
        assert!(guard.plan(&facts, CastHand::Right, point, false).is_ok(), "Frozen Armor (InTown 1) is sent");
    }

    /// Another client in view: each refused town cast reaches it as one 0x0D with field 7 (town neutral) for the
    /// caster, never as a cast. The caster's pose after it is standing, which the world frame draws as town neutral,
    /// so the other players' cast host (`other_casts`) starts nothing. The one cast pose of the run is the control
    /// Frozen Armor (0x4D skill 40), which ends with the same 0x0D 7.
    #[test]
    fn a_town_refused_cast_is_town_neutral_on_the_other_clients_live77() {
        let mut t = OthersTracker::default();
        let mut local = None;
        let mut neutral: Vec<(u64, Option<OtherPose>, Option<bool>)> = Vec::new();
        let mut cast_serials: Vec<(u32, u32)> = Vec::new();
        let start = std::time::Instant::now();
        let latch = crate::play::movement::others::CastLatch::default();
        replay(B, |ms, c2s, event, frame| {
            let Some(event) = event.filter(|_| !c2s) else { return };
            if local.is_none() {
                if let WorldEvent::PlayerAssigned { id, .. } = event {
                    local = Some(*id);
                }
            }
            t.observe(event, local, true, &|_| None, ms);
            // One frame per packet with the tracker's shared cast latch, as a window: the control's cast pose is
            // sampled once, so its ending 0x0D draws town neutral, not a latched cast.
            let view = OthersView { units: t.units.values().map(|u| (u.clone(), Vec::new())).collect(), decoys: Vec::new(), in_town: true, latch: latch.clone(), own_corpses: Vec::new() };
            #[cfg(feature = "world")]
            let frame_now = start + std::time::Duration::from_millis(ms + 1);
            let pose = view.at(ms as f64 + 1.).into_iter().find(|p| p.0 == CASTER).map(|p| p.4);
            if let Some(OtherPose::Cast(c)) = pose {
                if !cast_serials.iter().any(|(s, _)| *s == c.serial) {
                    cast_serials.push((c.serial, c.skill));
                }
            }
            if frame[0] == 0x0D && frame[1] == 0 && frame[2..6] == CASTER.to_le_bytes() {
                assert_eq!(frame[6], 7, "field 7 (town neutral): {frame:02x?}");
                #[cfg(feature = "world")]
                let drawn = {
                    use d2r_render::locomotion::Locomotion;
                    use d2r_render::world_frame::OtherPlayerPose;
                    view.players(start, frame_now).into_iter().find(|p| p.id == CASTER).map(|p| matches!(p.pose, OtherPlayerPose::Loco(m) if matches!(m.mode, Locomotion::TownNeutral)))
                };
                #[cfg(not(feature = "world"))]
                let drawn = None;
                neutral.push((ms, pose, drawn));
            } else {
                #[cfg(feature = "world")]
                let _ = view.players(start, frame_now);
            }
        });
        let _ = start;
        assert_eq!(local, Some(2), "B's own unit");
        // The first 0x0D of A arrives in B's join read (with 0x59, 204 ms): A's state when B enters, not a cast.
        assert_eq!(neutral.first().map(|n| n.0), Some(204), "the join snapshot of A: {neutral:?}");
        assert_eq!(neutral.len(), 1 + 6, "the join snapshot, five refused casts and the control's end: {neutral:?}");
        for (ms, pose, drawn) in &neutral {
            assert_eq!(*pose, Some(OtherPose::Standing), "at {ms} ms");
            #[cfg(feature = "world")]
            assert_eq!(*drawn, Some(true), "drawn town neutral at {ms} ms");
            let _ = drawn;
        }
        assert_eq!(cast_serials.iter().map(|(_, s)| *s).collect::<Vec<_>>(), [40], "the only cast pose is the control Frozen Armor");
    }
}

#[cfg(test)]
mod tp_route_tests {
    use super::*;

    /// A scripted Teleport follows reachable route legs. Off course or awaiting a route, request a route
    /// and leave the straight hop to the caller.
    #[test]
    fn teleport_hops_follow_the_route_within_reach() {
        // An L-shaped route around a void: east 40, then south 60.
        let pts = [[100, 100], [140, 100], [140, 160]];
        assert_eq!(route_hop(&pts, (100, 100), 24), Some((124, 100)), "clipped on the first leg");
        assert_eq!(route_hop(&pts, (130, 100), 24), Some((140, 124)), "from the corner, clipped on the second leg");
        assert_eq!(route_hop(&pts, (140, 150), 24), Some((140, 160)), "the route end inside the reach");
        assert_eq!(route_hop(&pts, (140, 159), 24), None, "the hop would not move");
        assert_eq!(route_hop(&pts, (100, 160), 24), None, "off the route");
        assert_eq!(route_hop(&[], (100, 100), 24), None);

        let feed = CastFeed::default();
        assert_eq!(teleport_route_hop(&feed, (100, 100), (140, 160)), None, "no answer yet");
        assert_eq!(feed.take_route_ask(), Some(([100, 100], [140, 160])));
        feed.set_route([140, 160], pts.to_vec());
        assert_eq!(teleport_route_hop(&feed, (100, 100), (140, 160)), Some((124, 100)));
        assert_eq!(feed.take_route_ask(), None, "an answered route is not asked again");
    }
}
