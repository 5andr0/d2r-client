//! The server's other units in the grid the hero's path is planned on.
//!
//! The server computes a player's walk, run and Charge path on its room collision, and that collision holds every
//! unit. A monster or a town NPC in the way turns the server's path around it or ends it short; a hero drawn
//! through the unit then stands somewhere the server's player is not, and the next disagreement is a reset.
//!
//! The 1.14d collision model has unverified retail D2R parity.
//! - Player and monster footprints use bits 0x80 and 0x100. The player's movement mask
//!   (0x1c09) tests unit presence (0x1000) instead. A small unit marks its cell and a large
//!   unit marks a cross. The player's cross must avoid these cells.
//! - monstats2 `SizeX` selects no footprint for 0, small for 1 or 2 and large for 3. Revived
//!   monsters and noninteractive units with monstats `npc` or `inTown` use pet presence
//!   (0x2000), which the player mask ignores. A dying monster uses the corpse bit 0x8000
//!   without a presence bit.
//! - Whirlwind plans with 0xc01, ignoring unit presence. Charge keeps the player's mask.
//!
//! [`ServerUnits`] tracks living blockers for the route planner via [`ServerUnits::presence`].
//! - A unit that does not walk stands on the last point the server sent.
//! - Prefer the drawn position for moving units ([`UnitFact::drawn`]). A 0x67 carries no current
//!   point, so restarting each leg at the last assignment can leave the estimate far behind.
//! - Without a drawn actor (CPU tests, a unit the presentation has not taken yet), **HOST POLICY:** a unit walking to
//!   a sent point (0x67) is placed along the line to that point at its installed speed since the lane first saw
//!   that walk, and a unit walking to a unit (0x68) is left out until its next message with a point.
//! - UNRESOLVED: other players (the same presence bit on the server) and revived monsters are not tracked.
//! - Off switch: `D2R_MOVE_UNITS=0` (the path ignores units, as before).

use std::collections::HashMap;

use d2_gs::d2gs::Position;

fn on() -> bool {
    std::env::var("D2R_MOVE_UNITS").map_or(true, |v| v.trim() != "0")
}

/// One living unit with a unit presence pattern, as the messages have it this pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnitFact {
    pub id: u32,
    /// The last point the server sent.
    pub at: Position,
    /// The unit walks: to this sent point, or (None) to a unit.
    pub walk: Option<Option<Position>>,
    /// Its walk speed (sub-tiles per second), when installed.
    pub speed: Option<f32>,
    /// monstats2 `SizeX` 3: the presence bit covers the cross around the unit.
    pub big: bool,
    /// monstats2 `SizeX`.
    pub size: i32,
    /// Where the presentation draws the unit (module note): its drawn travel, and where it stands without one.
    pub drawn: Option<(Option<crate::monster_motion::MonsterPath>, [f32; 2])>,
}

/// How [`ServerUnits::reach_place`] knows a unit's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    /// The unit stands on its last sent point.
    Stands,
    /// Where the presentation draws it.
    Drawn,
    /// Along its walk to a sent point.
    Walks,
    /// An estimate along its walk to a unit.
    Chases,
    /// The last sent point of a walking unit the lane cannot follow.
    LastPoint,
}

#[derive(Clone, Copy, Debug)]
struct Seen {
    fact: UnitFact,
    /// Play time (ms) the lane first saw this point and walk.
    since: u64,
    pass: u64,
}

/// The server's living units of the streamed rooms that block a player's path.
#[derive(Debug, Default)]
pub struct ServerUnits {
    seen: HashMap<u32, Seen>,
    pass: u64,
    off: bool,
}

impl ServerUnits {
    pub fn from_env() -> Self {
        Self { off: !on(), ..Self::default() }
    }

    /// Every pass before the requests: the units of this pass.
    pub fn set(&mut self, units: impl Iterator<Item = UnitFact>, now: u64) {
        if self.off {
            return;
        }
        self.pass += 1;
        let pass = self.pass;
        for fact in units {
            let since = match self.seen.get(&fact.id) {
                Some(s) if s.fact.at == fact.at && s.fact.walk == fact.walk => s.since,
                _ => now,
            };
            self.seen.insert(fact.id, Seen { fact, since, pass });
        }
        self.seen.retain(|_, s| s.pass == pass);
    }

    /// The act sub-tiles the units stand on at `now`, and whether each is big.
    pub fn presence(&self, now: u64) -> Vec<([u16; 2], bool)> {
        if self.off {
            return Vec::new();
        }
        self.seen.values().filter_map(|s| Some((place(s, now)?, s.fact.big))).collect()
    }

    /// The units that stand, with their last sent point.
    pub fn standing(&self) -> impl Iterator<Item = (u32, [u16; 2])> + '_ {
        self.seen.values().filter(|s| !self.off && s.fact.walk.is_none()).map(|s| (s.fact.id, [s.fact.at.x, s.fact.at.y]))
    }

    /// [`Self::presence`] without the unit `id` (the target of a walk to a unit: its collision is off while the path
    /// to it is calculated).
    pub fn presence_without(&self, now: u64, id: Option<u32>) -> Vec<([u16; 2], bool)> {
        if self.off {
            return Vec::new();
        }
        self.seen.iter().filter(|(k, _)| Some(**k) != id).filter_map(|(_, s)| Some((place(s, now)?, s.fact.big))).collect()
    }

    /// The act sub-tile of the unit `id` at `now` and its monstats2 `SizeX`.
    pub fn find(&self, id: u32, now: u64) -> Option<([u16; 2], i32)> {
        let s = self.seen.get(&id)?;
        Some((place(s, now)?, s.fact.size))
    }

    /// The act sub-tile of unit `id` at `now` for a reach test, its
    /// monstats2 `SizeX` and how the place is known.
    /// - A unit that stands: its last sent point. A walking unit with a drawn actor: its drawn place at `now`.
    /// - Without a drawn actor, a unit walking to a sent point: [`Self::find`].
    /// - **HOST POLICY (estimate):** a unit walking to a unit (0x68), with `chased` the drawn place of that unit
    ///   (the caller knows it for the local player only): the straight line from its last sent point toward
    ///   `chased` at its installed speed since the lane saw that walk, ending where the unit range to a player is 0.
    ///   The server's chase ends by its step number, which the lane does not keep (UNRESOLVED).
    /// - Else the last sent point.
    pub fn reach_place(&self, id: u32, now: u64, chased: Option<[f32; 2]>) -> Option<([u16; 2], i32, PlaceKind)> {
        let s = self.seen.get(&id)?;
        let size = s.fact.size;
        let last = [s.fact.at.x, s.fact.at.y];
        if s.fact.drawn.is_some() && s.fact.walk.is_some() {
            return Some((place(s, now)?, size, PlaceKind::Drawn));
        }
        Some(match (s.fact.walk, chased, s.fact.speed) {
            (None, ..) => (last, size, PlaceKind::Stands),
            (Some(Some(_)), ..) => place(s, now).map_or((last, size, PlaceKind::LastPoint), |p| (p, size, PlaceKind::Walks)),
            (Some(None), Some(to), Some(speed)) => {
                let at = [f32::from(last[0]), f32::from(last[1])];
                let d = (to[0] - at[0]).hypot(to[1] - at[1]);
                let gone = (speed * now.saturating_sub(s.since) as f32 / 1000.).min(d);
                let cell = |p: [f32; 2]| [p[0].floor().clamp(0., 65_535.) as u16, p[1].floor().clamp(0., 65_535.) as u16];
                let target = cell(to);
                let mut here = last;
                // every eighth of a sub-tile, as the drawn chase is checked (`monster_motion::chase_end`)
                for i in 0..=(gone * 8.) as u32 {
                    here = if d > 0. { cell([at[0] + (to[0] - at[0]) * (i as f32 / 8.) / d, at[1] + (to[1] - at[1]) * (i as f32 / 8.) / d]) } else { last };
                    let (dx, dy) = (i32::from(here[0]) - i32::from(target[0]), i32::from(here[1]) - i32::from(target[1]));
                    if crate::monster_motion::unit_range(dx, dy, size, 2) <= 0 {
                        break;
                    }
                }
                (here, size, PlaceKind::Chases)
            }
            (Some(None), ..) => (last, size, PlaceKind::LastPoint),
        })
    }

    /// Exact floating-point drawn subtile of unit `id` at `now` (un-floored),
    /// preferring `s.fact.drawn` even after a walk ends so melee swing facing never snaps behind the hero due to
    /// integer `.floor()` truncation or stale `0x68` start coordinates.
    pub fn drawn_point(&self, id: u32, now: u64, chased: Option<[f32; 2]>) -> Option<([f32; 2], PlaceKind)> {
        let s = self.seen.get(&id)?;
        let last = [f32::from(s.fact.at.x), f32::from(s.fact.at.y)];
        if let Some((path, stand)) = s.fact.drawn {
            let p = path.map_or(stand, |p| p.at(now));
            return Some((p, PlaceKind::Drawn));
        }
        Some(match (s.fact.walk, chased, s.fact.speed) {
            (None, ..) => (last, PlaceKind::Stands),
            (Some(Some(to)), .., Some(speed)) => {
                let to = [f32::from(to.x), f32::from(to.y)];
                let d = (to[0] - last[0]).hypot(to[1] - last[1]);
                let gone = speed * now.saturating_sub(s.since) as f32 / 1000.;
                let p = if d <= 0. || gone >= d {
                    to
                } else {
                    [last[0] + (to[0] - last[0]) * gone / d, last[1] + (to[1] - last[1]) * gone / d]
                };
                (p, PlaceKind::Walks)
            }
            (Some(None), Some(to), Some(speed)) => {
                let d = (to[0] - last[0]).hypot(to[1] - last[1]);
                let gone = (speed * now.saturating_sub(s.since) as f32 / 1000.).min(d);
                let p = if d > 0. {
                    [last[0] + (to[0] - last[0]) * gone / d, last[1] + (to[1] - last[1]) * gone / d]
                } else {
                    last
                };
                (p, PlaceKind::Chases)
            }
            _ => (last, PlaceKind::LastPoint),
        })
    }

    /// The units count for the route (not `D2R_MOVE_UNITS=0`).
    pub fn enabled(&self) -> bool {
        !self.off
    }

    /// Whether a living unit is still actively walking at `now`.
    /// D2GS sends no neutral packet when a monster finishes a `0x67` walk, so `MonsterUnit::mode` stays `WALK`/`RUN`
    /// even after the monster has stopped on the server. Returning `Some(false)` once the `0x67` path has reached its
    /// destination prevents granting a false `+1` moving-target melee reach bonus to a stopped monster.
    pub fn actively_moving(&self, id: u32, now: u64) -> Option<bool> {
        let s = self.seen.get(&id)?;
        match s.fact.walk {
            None => Some(false),
            Some(_) if s.fact.drawn.is_some() => {
                let (path, _) = s.fact.drawn?;
                Some(path.is_some_and(|p| !p.done(now)))
            }
            Some(None) => Some(true),
            Some(Some(to)) => {
                let at = [f32::from(s.fact.at.x), f32::from(s.fact.at.y)];
                let to = [f32::from(to.x), f32::from(to.y)];
                let d = (to[0] - at[0]).hypot(to[1] - at[1]);
                let gone = s.fact.speed? * now.saturating_sub(s.since) as f32 / 1000.;
                Some(d > 0. && gone < d)
            }
        }
    }

    pub fn len(&self) -> usize {
        self.seen.len()
    }
}

fn place(s: &Seen, now: u64) -> Option<[u16; 2]> {
    let at = [f32::from(s.fact.at.x), f32::from(s.fact.at.y)];
    let p = match s.fact.walk {
        None => at,
        Some(_) if s.fact.drawn.is_some() => {
            let (path, stand) = s.fact.drawn?;
            path.map_or(stand, |p| p.at(now))
        }
        Some(None) => return None,
        Some(Some(to)) => {
            let to = [f32::from(to.x), f32::from(to.y)];
            let d = (to[0] - at[0]).hypot(to[1] - at[1]);
            let gone = s.fact.speed? * now.saturating_sub(s.since) as f32 / 1000.;
            if d <= 0. || gone >= d { to } else { [at[0] + (to[0] - at[0]) * gone / d, at[1] + (to[1] - at[1]) * gone / d] }
        }
    };
    Some([p[0].floor().clamp(0., 65_535.) as u16, p[1].floor().clamp(0., 65_535.) as u16])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: u16, y: u16) -> Position {
        Position { x, y }
    }

    #[test]
    fn a_standing_unit_is_on_its_point_and_a_walker_moves_along_its_line() {
        let mut u = ServerUnits::default();
        let stand = UnitFact { id: 1, at: at(5000, 5000), walk: None, speed: Some(4.), big: false, size: 2, drawn: None };
        let walk = UnitFact { id: 2, at: at(5010, 5000), walk: Some(Some(at(5020, 5000))), speed: Some(4.), big: true, size: 3, drawn: None };
        let chase = UnitFact { id: 3, at: at(5030, 5000), walk: Some(None), speed: Some(4.), big: false, size: 2, drawn: None };
        u.set([stand, walk, chase].into_iter(), 1000);
        let mut p = u.presence(1000);
        p.sort();
        assert_eq!(p, vec![([5000, 5000], false), ([5010, 5000], true)], "the chaser has no point to follow");
        // the same walk a second later: 4 sub-tiles along; the clock starts at the first sight of that walk
        u.set([stand, walk, chase].into_iter(), 2000);
        assert!(u.presence(2000).contains(&([5014, 5000], true)), "{:?}", u.presence(2000));
        assert!(u.presence(9000).contains(&([5020, 5000], true)), "the walk ends on its point");
        // a new point restarts the clock; a unit that left the pass is gone
        let walk2 = UnitFact { at: at(5016, 5000), ..walk };
        u.set([walk2].into_iter(), 2500);
        assert_eq!(u.presence(2500), vec![([5016, 5000], true)]);
        assert_eq!(u.len(), 1);
    }

    #[test]
    fn the_reach_place_follows_a_walker_and_estimates_a_chaser() {
        let mut u = ServerUnits::default();
        let stand = UnitFact { id: 1, at: at(5000, 5000), walk: None, speed: Some(4.), big: false, size: 2, drawn: None };
        let walk = UnitFact { id: 2, at: at(5010, 5000), walk: Some(Some(at(5020, 5000))), speed: Some(4.), big: false, size: 2, drawn: None };
        let chase = UnitFact { id: 3, at: at(5030, 5000), walk: Some(None), speed: Some(4.), big: false, size: 2, drawn: None };
        let slow = UnitFact { id: 4, at: at(5030, 5010), walk: Some(None), speed: None, big: false, size: 2, drawn: None };
        u.set([stand, walk, chase, slow].into_iter(), 1000);
        assert_eq!(u.reach_place(1, 3000, None), Some(([5000, 5000], 2, PlaceKind::Stands)));
        assert_eq!(u.reach_place(2, 2000, None), Some(([5014, 5000], 2, PlaceKind::Walks)));
        // the chaser walks to the hero at (5010, 5000): 4 sub-tiles per second along the line
        let hero = Some([5010., 5000.]);
        assert_eq!(u.reach_place(3, 1000, hero), Some(([5030, 5000], 2, PlaceKind::Chases)));
        assert_eq!(u.reach_place(3, 2000, hero), Some(([5026, 5000], 2, PlaceKind::Chases)));
        // it ends where the unit range to the player is 0 (offset 3 on the axis), not on the hero
        assert_eq!(u.reach_place(3, 60_000, hero), Some(([5013, 5000], 2, PlaceKind::Chases)));
        // without the chased place or a speed: the last sent point
        assert_eq!(u.reach_place(3, 2000, None), Some(([5030, 5000], 2, PlaceKind::LastPoint)));
        assert_eq!(u.reach_place(4, 2000, hero), Some(([5030, 5010], 2, PlaceKind::LastPoint)));
        assert_eq!(u.reach_place(9, 2000, hero), None);
        // a drawn actor: a walker is on its drawn travel, whatever point the server sent last, and at its end after it
        let path = crate::monster_motion::MonsterPath { from: [5016.5, 5000.], to: [5026.5, 5000.], speed: 4., since_ms: 1000, chase: None, corners: crate::monster_motion::Corners::NONE };
        let drawn = UnitFact { id: 5, drawn: Some((Some(path), [5016.5, 5000.])), ..walk };
        let chaser = UnitFact { id: 6, drawn: Some((Some(path), [5016.5, 5000.])), ..chase };
        let ended = UnitFact { id: 7, drawn: Some((None, [5026.5, 5000.])), ..walk };
        // a standing unit keeps the server's point
        let stood = UnitFact { id: 8, drawn: Some((None, [4990., 5000.])), ..stand };
        u.set([drawn, chaser, ended, stood].into_iter(), 1000);
        assert_eq!(u.reach_place(5, 2000, None), Some(([5020, 5000], 2, PlaceKind::Drawn)));
        assert_eq!(u.reach_place(6, 2000, hero), Some(([5020, 5000], 2, PlaceKind::Drawn)));
        assert_eq!((u.find(5, 9000), u.find(6, 1000)), (Some(([5026, 5000], 2)), Some(([5016, 5000], 2))));
        assert_eq!(u.reach_place(7, 2000, None), Some(([5026, 5000], 2, PlaceKind::Drawn)));
        assert_eq!(u.reach_place(8, 2000, None), Some(([5000, 5000], 2, PlaceKind::Stands)));
        assert_eq!(u.presence(2000).len(), 4, "a drawn chaser is in the route's grid");
    }

    #[test]
    fn the_off_switch_keeps_no_unit() {
        let mut u = ServerUnits { off: true, ..ServerUnits::default() };
        u.set([UnitFact { id: 1, at: at(5000, 5000), walk: None, speed: None, big: false, size: 2, drawn: None }].into_iter(), 0);
        assert!(u.presence(0).is_empty());
    }
}
