//! Monster movement between server updates. Interpolation affects presentation only.
//! The registry retains the server's confirmed position.
//!
//! # Speed
//!
//! Walk packets `0x67` and `0x68` carry stat 67 (`velocitypercent`) as a signed 16-bit value.
//! A typical base is 75. Run and charge adjustments are included in this percentage. Item speed
//! bonuses (stat 96) are unavailable for monsters and assumed zero. All modes use the installed
//! monstats `Velocity`, which may differ from the 1.14d server's row.
//!
//! Path velocity is `max(25, percent) * (Velocity << 8) / 100`. Divide by 4096 for subtiles per
//! 25 Hz frame. Velocity 5 at 75 percent yields 960 path units, or about 5.86 subtiles per second.
//!
//! # Path
//!
//! A WALK or RUN with known speed travels toward the `0x67` destination or the `0x68` target
//! (a registry monster or the local player). Other modes and walks without a known speed or
//! target stand at the start point. Knockback speed remains unresolved.
//!
//! # Start point
//!
//! - `0xAC` and `0x15` place the unit at the server point.
//! - `0x68`, `0x6B`, `0x6C` and `0x6D` keep the drawn point if both axis distances are within
//!   the [`arrival_threshold`] for the previous mode. Otherwise the server point wins.
//!   The same rule applies off screen. Whether this affects visible movement is unverified.
//! - `0x69` leaves the drawn point unchanged. `0x67`, `0x6A` and `0xAB` carry no current point.
//!
//! # Route around obstacles
//!
//! `0x67` gives the destination without intermediate points. If the direct line is blocked for
//! the monster's footprint (monstats2 `SizeX`, `MONSTER_PATH`), [`route`] uses the plan
//! collision grid to find up to [`CORNERS_MAX`] corners. [`MonsterPath::advance`] follows
//! one segment at a time. A clear line, unavailable grid or incomplete route keeps the direct path.
//!
//! The player solver (`path::player_path_masked`, Toward then A* within 18 subtiles) approximates
//! the packet's path type (13 for ordinary walking). Exact routing is unverified.
//! `D2R_MONSTER_ROUTE=0` disables routing.
//!
//! # Chase
//!
//! `0x68` carries the current point, target unit, step count, path type and velocity percentage.
//! The chase follows a straight line until [`unit_range`] is within [`step_num`]. Monster sizes
//! come from monstats2 `SizeX` and player size is 2. Interpreting step counts 1 through 19 as
//! `steps - 1` and other values as zero is an assumption.
//!
//! Aim at the target's drawn position without predicting its movement. [`reaim`] changes the line
//! when the target moves more than five subtiles along either axis from the aim point. Smaller
//! movements change only the endpoint, the first point on that line within range of the target.
//! `D2R_MONSTER_CHASE=0` instead walks to the target's registry point.
//!
//! # Drift check
//!
//! Every update that brings a new current point for a unit that was travelling compares the drawn point at that
//! moment with the server's point ([`Drift`]). With `D2R_WIRE_CONSOLE=1` the client prints `W monster drift ..`
//! lines (the live check counts samples over 1 subtile).

use std::sync::OnceLock;

use d2_gs::monsters::mode;

/// Minimum percentage applied to base velocity.
const MIN_VELOCITY_PERCENT: i32 = 25;
/// Classic game frames per second.
const FRAMES_PER_SECOND: f32 = 25.;
/// Path velocity units per subtile per frame (`locomotion`).
const PATH_UNITS_PER_SUBTILE: f32 = 4096.;
/// Exclusive upper bound for a chase step count.
const PATH_MAX_STEPNUM: u8 = 20;

/// Maximum correction tolerated on either axis, in subtiles. Use the mode before the update.
/// Modes 3 through 5 allow 5 subtiles, 6 through 11 allow 7, and all others allow 15.
pub fn arrival_threshold(mode_before: u8) -> i32 {
    match mode_before {
        mode::GET_HIT..=mode::ATTACK2 => 5,
        mode::BLOCK..=mode::SKILL4 => 7,
        _ => 15,
    }
}

/// Keep the drawn position when both whole-subtile distances are within [`arrival_threshold`].
pub fn keeps(drawn: [f32; 2], server: [f32; 2], mode_before: u8) -> bool {
    let limit = arrival_threshold(mode_before) as f32;
    (drawn[0].floor() - server[0]).abs() <= limit && (drawn[1].floor() - server[1]).abs() <= limit
}

/// Where the unit's travel or stand starts after an update (module note "Start point"). `drawn`: where it
/// was drawn just before (None: a new spawn); `point`: the rule of the update's new current point, None when the
/// update brought none.
pub fn start_point(drawn: Option<[f32; 2]>, server: [f32; 2], point: Option<crate::monsters::PointRule>, mode_before: u8) -> [f32; 2] {
    use crate::monsters::PointRule as Rule;
    let Some(drawn) = drawn else { return server };
    match point {
        None | Some(Rule::Keep) => drawn,
        Some(Rule::Place) => server,
        Some(Rule::Tolerate) if keeps(drawn, server, mode_before) => drawn,
        Some(Rule::Tolerate) => server,
    }
}

/// Ground speed in subtiles per second of a monster with monstats `velocity` and stat 67 `percent` (module note).
pub fn subtiles_per_second(velocity: i32, percent: i16) -> f32 {
    let percent = i32::from(percent).max(MIN_VELOCITY_PERCENT);
    let path = percent * (velocity << 8) / 100;
    path as f32 * FRAMES_PER_SECOND / PATH_UNITS_PER_SUBTILE
}

/// One drawn travel: from a point toward a target at a speed, started at a lane time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonsterPath {
    pub from: [f32; 2],
    pub to: [f32; 2],
    /// Subtiles per second.
    pub speed: f32,
    pub since_ms: u64,
    /// A `0x68` chase: `to` is where the chaser comes within range of the target point it was aimed at.
    pub chase: Option<Chase>,
    /// realm-live 1211: the points after `to` of a routed walk (module note "Route around obstacles"); empty for a
    /// straight travel. `to` is the current segment's end, the last corner the destination.
    pub corners: Corners,
}

/// Most corner points a routed walk keeps; a longer route keeps the straight line.
pub const CORNERS_MAX: usize = 12;

/// The points after the current segment of a routed walk (act subtiles), in walk order.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners {
    n: u8,
    pts: [[f32; 2]; CORNERS_MAX],
}

impl Corners {
    pub const NONE: Self = Self { n: 0, pts: [[0.; 2]; CORNERS_MAX] };

    /// None when `pts` holds more than [`CORNERS_MAX`] points.
    pub fn of(pts: &[[f32; 2]]) -> Option<Self> {
        if pts.len() > CORNERS_MAX {
            return None;
        }
        let mut c = Self::NONE;
        c.pts[..pts.len()].copy_from_slice(pts);
        c.n = pts.len() as u8;
        Some(c)
    }

    pub fn as_slice(&self) -> &[[f32; 2]] {
        &self.pts[..usize::from(self.n)]
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
}

/// The route is on unless `D2R_MONSTER_ROUTE=0` (module note "Route around obstacles").
pub fn route_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_MONSTER_ROUTE").map_or(true, |v| v.trim() != "0"))
}

/// realm-live 1211: the route of a `0x67` walk from `from` to `to` (act subtiles) on the plan collision, for a
/// monster of monstats2 `SizeX` `size_x` (module note "Route around obstacles"): the first segment end and the
/// corners after it. None: the straight line stays (free line, unknown or refused grid, unreached destination, too
/// many corners).
pub fn route(planner: &d2r_game::click_path::WalkPlanner, from: [f32; 2], to: [f32; 2], size_x: Option<i32>) -> Option<([f32; 2], Corners)> {
    use d2r_game::path::{self, mask, UnitSize};
    let cell = |p: [f32; 2]| [(p[0].floor() as i64 - planner.origin[0]) as i32, (p[1].floor() as i64 - planner.origin[1]) as i32];
    let (start, goal) = (cell(from), cell(to));
    if start == goal {
        return None;
    }
    let grid = &*planner.grid;
    let size = UnitSize::from_size_x(size_x.unwrap_or(2));
    if path::blocked(grid, start, size, mask::MONSTER_PATH) || path::blocked(grid, goal, size, mask::MONSTER_PATH) {
        return None;
    }
    if path::ray_trace(grid, start, goal, size, mask::MONSTER_PATH).0 {
        return None;
    }
    let path = path::player_path_masked(grid, start, goal, size, mask::MONSTER_PATH);
    if !path.reached || path.points.len() < 2 {
        return None;
    }
    let act = |c: [i32; 2]| [(i64::from(c[0]) + planner.origin[0]) as f32 + 0.5, (i64::from(c[1]) + planner.origin[1]) as f32 + 0.5];
    let mut pts: Vec<[f32; 2]> = path.points.iter().map(|&c| act(c)).collect();
    *pts.last_mut()? = to;
    let first = pts.remove(0);
    Some((first, Corners::of(&pts)?))
}

/// True when `drawn` lies on a collision-blocked cell (`MONSTER_PATH`) while the server's
/// confirmed `server` coordinate is walkable for a unit of `size_x`.
///
/// Prevents stale interpolated coordinates from leaving a unit (such as a hireling arriving in
/// Harrogath or chasing around a town wall) stuck inside a wall once a valid confirmed coordinate
/// arrives within [`arrival_threshold`].
pub fn blocked_drawn_with_walkable_server(
    planner: &d2r_game::click_path::WalkPlanner,
    drawn: [f32; 2],
    server: [f32; 2],
    size_x: Option<i32>,
) -> bool {
    use d2r_game::path::{self, mask, UnitSize};
    let cell = |p: [f32; 2]| [
        (p[0].floor() as i64 - planner.origin[0]) as i32,
        (p[1].floor() as i64 - planner.origin[1]) as i32,
    ];
    let drawn_cell = cell(drawn);
    let server_cell = cell(server);
    if drawn_cell == server_cell {
        return false;
    }
    let grid = &*planner.grid;
    let size = UnitSize::from_size_x(size_x.unwrap_or(2));
    path::blocked(grid, drawn_cell, size, mask::MONSTER_PATH)
        && !path::blocked(grid, server_cell, size, mask::MONSTER_PATH)
}

/// The chase part of a `0x68` path (module note "Chase").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chase {
    /// The target unit (classic unit type, id).
    pub target: (u8, u32),
    /// Stopping range computed by [`step_num`].
    pub step_num: i32,
    /// Sizes of the target and chaser, respectively.
    pub sizes: (i32, i32),
    /// The target point the path was aimed at.
    pub aimed: [f32; 2],
}

/// Interpret the `0x68` step count as a stopping range.
pub fn step_num(steps: u8) -> i32 {
    if steps > 0 && steps < PATH_MAX_STEPNUM { i32::from(steps) - 1 } else { 0 }
}

/// Range between two units given whole-subtile separation and their `SizeX` values.
pub fn unit_range(dx: i32, dy: i32, size1: i32, size2: i32) -> i32 {
    const NEAR: [i32; 64] = [
        -1, -1, -1, 0, 2, 4, 6, 8, //
        -1, -1, 0, 1, 2, 4, 6, 8, //
        -1, 0, 0, 2, 3, 5, 7, 8, //
        0, 1, 2, 2, 4, 5, 7, 8, //
        2, 2, 3, 4, 5, 6, 7, 9, //
        4, 4, 5, 5, 6, 7, 8, 9, //
        6, 6, 7, 7, 7, 8, 10, 10, //
        8, 8, 8, 8, 9, 9, 10, 11,
    ];
    let (ax, ay) = (dx.abs(), dy.abs());
    if ax >= 8 || ay >= 8 || size1 >= 4 || size2 >= 4 {
        let sizes = ((size2 as u32 >> 1) + (size1 as u32 >> 1)) as i32;
        let (x, y) = ((ax - sizes).max(0), (ay - sizes).max(0));
        return if x <= y { x + 2 * y } else { y + 2 * x };
    }
    let mut d = NEAR[(ax + 8 * ay) as usize];
    if d >= 0 {
        if size1 == 3 || size2 == 3 {
            d -= 1;
        }
        d = d.max(0);
        if size1 <= 1 || size2 <= 1 {
            d += 1;
        }
    }
    d
}

/// Whether the chaser is within range of the target, using whole subtiles.
fn within(at: [f32; 2], target: [f32; 2], chase: &Chase) -> bool {
    let cell = |v: f32| v.floor() as i32;
    let (dx, dy) = (cell(at[0]) - cell(target[0]), cell(at[1]) - cell(target[1]));
    unit_range(dx, dy, chase.sizes.0, chase.sizes.1) <= chase.step_num
}

/// Where a straight chase from `from` toward `target` ends: the first point within range (module note), checked
/// every eighth of a subtile; `target` when no point of the line is within range.
pub fn chase_end(from: [f32; 2], target: [f32; 2], chase: &Chase) -> [f32; 2] {
    line_end(from, target, target, chase)
}

/// Recompute the line when the target moves farther than this along either axis.
const REAIM_SUBTILES: f32 = 5.;

/// The chase after its target was seen at `target` (drawn now), or None when its drawn path stays (module note
/// "Chase"):
/// - the target moved more than [`REAIM_SUBTILES`] on an axis from the aimed point: a new line from the drawn point
///   toward `target`, ending within range of it;
/// - else the line toward the aimed point stays and only its end moves: the first point from the drawn point on
///   that is within range of `target` (the drawn point itself when it already is), else the aimed point.
pub fn reaim(path: &MonsterPath, target: [f32; 2], now_ms: u64) -> Option<MonsterPath> {
    let chase = path.chase?;
    let from = path.at(now_ms);
    let moved = (target[0] - chase.aimed[0]).abs() > REAIM_SUBTILES || (target[1] - chase.aimed[1]).abs() > REAIM_SUBTILES;
    if moved {
        let chase = Chase { aimed: target, ..chase };
        return Some(MonsterPath { from, to: chase_end(from, target, &chase), speed: path.speed, since_ms: now_ms, chase: Some(chase), corners: Corners::NONE });
    }
    let to = line_end(from, chase.aimed, target, &chase);
    if (to[0] - path.to[0]).hypot(to[1] - path.to[1]) < 0.01 {
        return None;
    }
    Some(MonsterPath { from, to, speed: path.speed, since_ms: now_ms, chase: Some(chase), corners: Corners::NONE })
}

/// The first point on the line from `from` toward `toward` that is within range of `target`, checked every eighth
/// of a subtile; `toward` when none is.
fn line_end(from: [f32; 2], toward: [f32; 2], target: [f32; 2], chase: &Chase) -> [f32; 2] {
    if within(from, target, chase) {
        return from;
    }
    let (dx, dy) = (toward[0] - from[0], toward[1] - from[1]);
    let n = (dx.hypot(dy) * 8.).ceil().max(1.) as usize;
    (1..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            [from[0] + dx * t, from[1] + dy * t]
        })
        .find(|p| within(*p, target, chase))
        .unwrap_or(toward)
}

impl MonsterPath {
    /// The drawn point at `now_ms` (stops at `to`).
    pub fn at(&self, now_ms: u64) -> [f32; 2] {
        let (dx, dy) = (self.to[0] - self.from[0], self.to[1] - self.from[1]);
        let distance = dx.hypot(dy);
        if distance < f32::EPSILON {
            return self.from;
        }
        let elapsed = now_ms.saturating_sub(self.since_ms) as f32 / 1000.;
        let travelled = (self.speed * elapsed).min(distance);
        [self.from[0] + dx * travelled / distance, self.from[1] + dy * travelled / distance]
    }

    /// True once a non-chase `0x67` walk has reached its destination `to`.
    pub fn done(&self, now_ms: u64) -> bool {
        if self.chase.is_some() || !self.corners.is_empty() {
            return false;
        }
        let distance = (self.to[0] - self.from[0]).hypot(self.to[1] - self.from[1]);
        if distance < f32::EPSILON {
            return true;
        }
        let elapsed = now_ms.saturating_sub(self.since_ms) as f32 / 1000.;
        self.speed <= 0. || self.speed * elapsed >= distance
    }

    /// realm-live 1211: when the drawn point has reached `to` and corners remain, the next segment, started at the
    /// point the walk is at by `now_ms` (corners passed since are skipped); None while the segment runs or for a
    /// straight travel.
    pub fn advance(&self, now_ms: u64) -> Option<MonsterPath> {
        if self.corners.is_empty() || self.speed <= 0. {
            return None;
        }
        let mut path = *self;
        let mut moved = false;
        loop {
            let length = (path.to[0] - path.from[0]).hypot(path.to[1] - path.from[1]);
            let arrival = path.since_ms.saturating_add((length / path.speed * 1000.).ceil() as u64);
            if arrival > now_ms || path.corners.is_empty() {
                break;
            }
            let corners = path.corners;
            let rest = corners.as_slice();
            path = MonsterPath { from: path.to, to: rest[0], since_ms: arrival, corners: Corners::of(&rest[1..])?, ..path };
            moved = true;
        }
        moved.then(|| MonsterPath { from: path.at(now_ms), since_ms: now_ms, ..path })
    }
}

/// What one update of a unit brings (`monster_view::ActorSync`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// Where the travel starts ([`start_point`]).
    pub from: [f32; 2],
    pub mode: u8,
    /// The walk target: the `0x67` destination, else the known point of the `0x68` target unit.
    pub target: Option<[f32; 2]>,
    /// [`subtiles_per_second`] when the class velocity and the stat 67 are known.
    pub speed: Option<f32>,
    /// A `0x68` chase whose sizes are known (its `aimed` is replaced by the target point): the travel ends within
    /// range.
    pub chase: Option<Chase>,
}

/// The drawn path after `step` at `now_ms`. None: the unit stands at `step.from`.
pub fn next(step: Step, now_ms: u64) -> Option<MonsterPath> {
    if !matches!(step.mode, mode::WALK | mode::RUN) {
        return None;
    }
    let (to, speed) = (step.target?, step.speed.filter(|s| *s > 0.)?);
    let from = step.from;
    let chase = step.chase.map(|c| Chase { aimed: to, ..c });
    let to = chase.as_ref().map_or(to, |c| chase_end(from, to, c));
    Some(MonsterPath { from, to, speed, since_ms: now_ms, chase, corners: Corners::NONE })
}

/// Drawn-versus-server samples (module note "Drift check").
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drift {
    pub samples: u64,
    /// Samples farther than one subtile.
    pub over: u64,
    pub max: f32,
}

impl Drift {
    /// One new server point of a unit that was travelling on `path`.
    pub fn sample(&mut self, path: &MonsterPath, server: [f32; 2], now_ms: u64, id: u32) {
        let at = path.at(now_ms);
        let d = (at[0] - server[0]).hypot(at[1] - server[1]);
        self.samples += 1;
        self.max = self.max.max(d);
        if d > 1. {
            self.over += 1;
        }
        if console() && (d > 1. && self.over <= 40 || self.samples % 50 == 0) {
            println!(
                "W monster drift samples {} over1 {} max {:.2} last unit {id} {d:.2} drawn {:.1},{:.1} server {:.1},{:.1} speed {:.2}",
                self.samples, self.over, self.max, at[0], at[1], server[0], server[1], path.speed
            );
        }
    }
}

/// The chase rule is on unless `D2R_MONSTER_CHASE=0` (module note "Chase").
pub fn chase_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_MONSTER_CHASE").map_or(true, |v| v.trim() != "0"))
}

fn console() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_WIRE_CONSOLE").is_ok_and(|v| v == "1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At 75 percent, Velocity 5 yields 960 path units (5.86 subtiles/s or 11.72 HD units/s)
    /// and Zombie Velocity 1 yields 192. The minimum percentage is 25.
    #[test]
    fn wire_monster_speed_scales_with_velocity_and_respects_floor() {
        assert!((subtiles_per_second(5, 75) - 960. * 25. / 4096.).abs() < 1e-4);
        assert!((subtiles_per_second(1, 75) * 2. - 2.34375).abs() < 1e-4);
        assert_eq!(subtiles_per_second(4, 0), subtiles_per_second(4, 25));
        assert!((subtiles_per_second(5, 150) - 2. * subtiles_per_second(5, 75)).abs() < 1e-4);
    }

    /// A walk travels from its start point and stops at the target; other modes and unknown targets or speeds
    /// stand.
    #[test]
    fn wire_monster_path_follows_the_others_rule() {
        let walk = Step { from: [12., 10.], mode: mode::WALK, target: Some([20., 10.]), speed: Some(5.), chase: None };
        let p = next(walk, 1000).unwrap();
        assert_eq!((p.from, p.to), ([12., 10.], [20., 10.]));
        assert_eq!(p.at(1000), [12., 10.]);
        assert_eq!(p.at(2000), [17., 10.]);
        assert_eq!(p.at(9000), [20., 10.]);
        for stand in [Step { mode: mode::NEUTRAL, ..walk }, Step { target: None, ..walk }, Step { speed: None, ..walk }, Step { mode: mode::KNOCKBACK, ..walk }] {
            assert_eq!(next(stand, 0), None, "{stand:?}");
        }
        let mut d = Drift::default();
        d.sample(&p, [17.5, 10.], 2000, 1);
        d.sample(&p, [19., 10.], 2000, 1);
        assert_eq!((d.samples, d.over), (2, 1));
        assert!((d.max - 2.).abs() < 1e-5);
    }

    /// The drift of a live console log replayed on the CPU (`WIRE_DRIFT_LINES=<A.lines.txt>`, the `S <ms> <hex>`
    /// lines of `live_motion.py`): every server frame is applied at its logged time and the actor sync runs
    /// after each one. Run it once with `D2R_MONSTER_CHASE=0` for the earlier rule.
    #[test]
    #[ignore = "needs WIRE_DRIFT_LINES (a live console log) and the installed monster tables (D2R_GAME_FILES)"]
    fn installed_wire_drift_replay() {
        let path = std::env::var("WIRE_DRIFT_LINES").expect("WIRE_DRIFT_LINES");
        let text = std::fs::read_to_string(&path).expect("console log");
        d2r_assets::gamefiles::require();
        let mut world = crate::world::ClientWorld::new("replay");
        assert!(world.monsters.catalog().is_some(), "installed monster catalog");
        let mut actors = crate::monster_view::ActorSync::new();
        let mut frames = 0;
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("S ") else { continue };
            let mut parts = rest.splitn(3, ' ');
            let (Some(Ok(ms)), Some(hex)) = (parts.next().map(str::parse::<u64>), parts.next()) else { continue };
            let Some(frame) = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()).collect::<Option<Vec<u8>>>() else { continue };
            let Ok(Some((event, _))) = d2_gs::d2gs::decode_world_typed(&frame) else { continue };
            world.apply(&event);
            actors.set_player(world.player_id, world.position);
            let _ = actors.sync(&world.monsters, ms);
            frames += 1;
        }
        let d = actors.drift;
        println!("replay {path}: chase {} frames {frames} drift samples {} over1 {} max {:.2}", chase_on(), d.samples, d.over, d.max);
        assert!(frames > 0);
    }

    /// Exercise the near-distance table, size adjustments, far-distance formula and chase step limits.
    #[test]
    fn wire_unit_range_accounts_for_size_and_distance() {
        assert_eq!(unit_range(3, 0, 2, 2), 0);
        assert_eq!(unit_range(-4, 0, 2, 2), 2);
        assert_eq!(unit_range(0, 0, 2, 2), -1);
        assert_eq!(unit_range(3, 0, 1, 2), 1, "a point-sized unit adds one");
        assert_eq!(unit_range(4, 0, 3, 2), 1, "a size-3 unit takes one off");
        assert_eq!(unit_range(8, 0, 2, 2), 12, "far: (8 - 2) x 2");
        assert_eq!(unit_range(9, 5, 2, 2), 3 + 2 * 7);
        assert_eq!((step_num(3), step_num(1), step_num(0), step_num(20)), (2, 0, 0, 0));
    }

    /// A chase stops at the first point within range of its target, re-aims only when the target moved more than
    /// five subtiles on an axis, and the re-aimed path starts at the drawn point.
    #[test]
    fn wire_chase_ends_within_range_and_reaims() {
        let chase = Chase { target: (1, 9), step_num: step_num(3), sizes: (2, 2), aimed: [0., 0.] };
        let end = chase_end([0., 0.], [20., 0.], &chase);
        assert!(within(end, [20., 0.], &chase) && !within([end[0] - 0.125, 0.], [20., 0.], &chase), "{end:?}");
        assert!((15.5..=17.).contains(&end[0]), "stops about four subtiles short: {end:?}");
        assert_eq!(chase_end([18., 0.], [20., 0.], &chase), [18., 0.], "already within range: stands");
        let walk = Step { from: [0., 0.], mode: mode::RUN, target: Some([20., 0.]), speed: Some(10.), chase: Some(chase) };
        let p = next(walk, 0).unwrap();
        assert_eq!((p.to, p.chase.unwrap().aimed), (end, [20., 0.]));
        assert_eq!(reaim(&p, [20., 0.], 500), None, "the target stands: the path stays");
        let near = reaim(&p, [17., 0.], 500).expect("moved 3 toward the chaser: the end moves");
        assert_eq!((near.from, near.chase.unwrap().aimed), ([5., 0.], [20., 0.]), "the line and its aim stay");
        assert!(within(near.to, [17., 0.], &chase) && near.to[0] < end[0], "{near:?}");
        assert_eq!(reaim(&p, [8., 0.], 500).map(|q| q.to), Some([5., 0.]), "already within range: stops at once");
        let again = reaim(&p, [26., 0.], 500).expect("moved 6: re-aimed");
        assert_eq!((again.from, again.since_ms, again.chase.unwrap().aimed), ([5., 0.], 500, [26., 0.]));
        assert!(within(again.to, [26., 0.], &chase));
        let plain = Step { chase: None, ..walk };
        assert_eq!(next(plain, 0).unwrap().to, [20., 0.], "without sizes the walk goes to the target");
        assert_eq!(reaim(&next(plain, 0).unwrap(), [40., 0.], 10), None);
    }

    /// realm-live 1211: a walk whose straight line crosses a wall follows the route around it, segment by segment,
    /// and ends on the destination; a free line stays straight.
    #[test]
    fn realm_live_monster_walk_routes_around_a_wall() {
        // 40 x 40 plan cells at act subtile (1000, 2000); a wall along x = 20 from y = 12 to y = 18.
        let (w, h) = (40u32, 40u32);
        let mut flags = vec![0u16; (w * h) as usize];
        for y in 12..19 {
            flags[(y * w + 20) as usize] = d2r_game::path::mask::WALL;
        }
        let grid = d2r_game::walkability::CollisionGrid { width: w, height: h, flags, known: vec![1; (w * h) as usize], sha256: String::new() };
        let planner = d2r_game::click_path::WalkPlanner { grid: std::sync::Arc::new(grid), origin: [1000, 2000] };
        let (from, to) = ([1015.5, 2015.5], [1025.5, 2015.5]);
        let (first, corners) = route(&planner, from, to, Some(2)).expect("the wall blocks the straight line");
        assert!(!corners.is_empty(), "a route around the wall has corners");
        assert_eq!(*corners.as_slice().last().unwrap(), to, "the route ends on the destination");
        let all: Vec<[f32; 2]> = std::iter::once(first).chain(corners.as_slice().iter().copied()).collect();
        for pair in std::iter::once(&[from, first][..]).chain(all.windows(2)) {
            let (a, b) = (pair[0], pair[1]);
            let n = ((b[0] - a[0]).hypot(b[1] - a[1]) * 4.).ceil().max(1.) as usize;
            for i in 0..=n {
                let t = i as f32 / n as f32;
                let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                assert!(!(p[0].floor() as i64 == 1020 && (2012..2019).contains(&(p[1].floor() as i64))), "segment {a:?} -> {b:?} crosses the wall at {p:?}");
            }
        }
        assert_eq!(route(&planner, [1015.5, 2035.5], [1025.5, 2035.5], Some(2)), None, "a free line stays straight");
        let step = Step { from, mode: mode::WALK, target: Some(to), speed: Some(10.), chase: None };
        let mut p = next(step, 0).unwrap();
        p.to = first;
        p.corners = corners;
        assert!(!p.done(1_000_000), "corners remain: not done");
        let mut now = 0;
        let mut segments = 0;
        while let Some(q) = p.advance(now) {
            p = q;
            segments += 1;
        }
        assert_eq!(segments, 0, "the first segment runs");
        for _ in 0..2000 {
            now += 50;
            if let Some(q) = p.advance(now) {
                p = q;
                segments += 1;
            }
            if p.done(now) {
                break;
            }
        }
        let end = p.at(now);
        assert!(p.done(now) && (end[0] - to[0]).abs() < 1e-3 && (end[1] - to[1]).abs() < 1e-3, "the walk ends on the destination: {end:?} at {now}");
        assert!(segments >= 1);
    }

    /// Check each placement rule and the arrival thresholds for the mode before the message.
    #[test]
    fn move_start_point_follows_the_classic_arrival_threshold() {
        use crate::monsters::PointRule as Rule;
        assert_eq!([mode::NEUTRAL, mode::WALK, mode::RUN, mode::KNOCKBACK, mode::DEATH].map(arrival_threshold), [15; 5]);
        assert_eq!([mode::GET_HIT, mode::ATTACK1, mode::ATTACK2].map(arrival_threshold), [5; 3]);
        assert_eq!([mode::BLOCK, mode::CAST, mode::SKILL1, mode::SKILL4].map(arrival_threshold), [7; 4]);
        let server = [100., 100.];
        // A walking unit 12 subtiles off on x stays where it is drawn; 16 off, it is moved.
        assert_eq!(start_point(Some([112.5, 99.]), server, Some(Rule::Tolerate), mode::WALK), [112.5, 99.]);
        assert_eq!(start_point(Some([116., 99.]), server, Some(Rule::Tolerate), mode::WALK), server);
        // An attacking unit keeps 5 only.
        assert_eq!(start_point(Some([105.9, 100.]), server, Some(Rule::Tolerate), mode::ATTACK1), [105.9, 100.]);
        assert_eq!(start_point(Some([106., 100.]), server, Some(Rule::Tolerate), mode::ATTACK1), server);
        // 0x69 never moves, a warp or a new spawn always places, an update without a point keeps the drawn point.
        assert_eq!(start_point(Some([140., 100.]), server, Some(Rule::Keep), mode::WALK), [140., 100.]);
        assert_eq!(start_point(Some([101., 100.]), server, Some(Rule::Place), mode::WALK), server);
        assert_eq!(start_point(Some([140., 100.]), server, None, mode::NEUTRAL), [140., 100.]);
        assert_eq!(start_point(None, server, Some(Rule::Tolerate), mode::WALK), server);
    }
}
