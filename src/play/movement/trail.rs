//! The duo's walk-out along another player's trail (HOST POLICY, a test driver, not a client
//! pathfinder).
//!
//! A straight run toward a point beyond the Rogue Encampment palisade stops at its face (clientsorc duo 23: B
//! stood at (5736..5738, 5598) for 150 s while the explorer's side steps restarted). Another player who walked out
//! (the watcher A takes the installed Camp/Moor route of `cast_script::follow_route`) leaves its server points
//! in this client: every 0x0F origin, 0x16 point and 0x15 point of that unit. Those points lie on the server's own
//! paths, so they pass the gate. The follower runs along them in short steps:
//! - the step target is the farthest trail point whose distance along the trail from the nearest point is at most
//!   [`STEP`] subtiles (no shortcut across a wall the trail goes around);
//! - the nearest point is searched only up to [`LOOKAHEAD`] subtiles along the trail ahead of the last one (a point
//!   beyond a thin wall is never the nearest);
//! - a step that makes no progress for [`STALL_MS`] skips to the next point; the walk ends at the trail's last point.

use std::collections::BTreeMap;

/// Trail points closer than this to the last one are not kept (subtiles).
const KEEP: f32 = 2.;
/// The longest step along the trail (subtiles; the cast script's route steps are 10).
pub const STEP: f32 = 10.;
/// How far along the trail ahead of the last nearest point the next nearest point may lie (subtiles).
pub const LOOKAHEAD: f32 = 30.;
/// At a point when this close (subtiles).
const AT: f32 = 2.;
/// Progress that counts (subtiles) and the time without it that skips a point.
const PROGRESS: f32 = 2.;
pub const STALL_MS: u64 = 3_000;

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// A trail whose points spread this far from its first point shows a unit that walks (subtiles).
pub const MOVED: f32 = 10.;

/// The server points of every other player unit, in arrival order, and when each trail last grew (lane ms).
#[derive(Debug, Default)]
pub struct Trails {
    pub per_unit: BTreeMap<u32, Vec<[f32; 2]>>,
    pub grew_ms: BTreeMap<u32, u64>,
}

impl Trails {
    pub fn record(&mut self, id: u32, p: [f32; 2], now: u64) {
        let t = self.per_unit.entry(id).or_default();
        if t.last().is_none_or(|l| distance(*l, p) >= KEEP) {
            t.push(p);
            self.grew_ms.insert(id, now);
        }
    }

    /// The longest trail of a unit `alive(id)` that walked ([`MOVED`]).
    pub fn leader(&self, alive: impl Fn(u32) -> bool) -> Option<(u32, &[[f32; 2]])> {
        self.per_unit
            .iter()
            .filter(|(id, t)| alive(**id) && t.iter().any(|p| distance(*p, t[0]) >= MOVED))
            .max_by_key(|(_, t)| t.len())
            .map(|(id, t)| (*id, t.as_slice()))
    }
}

/// One walk along a trail.
#[derive(Debug)]
pub struct TrailWalk {
    points: Vec<[f32; 2]>,
    /// The index of the last nearest point (the walk never goes back before it).
    done: Option<usize>,
    /// Where and when the follower last made progress.
    mark: Option<([f32; 2], u64)>,
    /// A skip floor after a stall: the nearest point is at least this index.
    floor: usize,
}

impl TrailWalk {
    pub fn new(points: &[[f32; 2]]) -> Self {
        Self { points: points.to_vec(), done: None, mark: None, floor: 0 }
    }

    /// Takes the points recorded since (the unit walked on); the walk keeps its place.
    pub fn extend(&mut self, points: &[[f32; 2]]) {
        if points.len() > self.points.len() && points.starts_with(&self.points) {
            self.points = points.to_vec();
        }
    }

    pub fn last(&self) -> Option<[f32; 2]> {
        self.points.last().copied()
    }

    /// The trail length from index `a` to index `b` (a <= b).
    fn along(&self, a: usize, b: usize) -> f32 {
        self.points[a..=b].windows(2).map(|w| distance(w[0], w[1])).sum()
    }

    /// The step target from `here` at lane ms `now`; None when the trail's last point is reached.
    pub fn target(&mut self, here: [f32; 2], now: u64) -> Option<[f32; 2]> {
        let n = self.points.len();
        if n == 0 {
            return None;
        }
        let start = self.done.unwrap_or(0).max(self.floor).min(n - 1);
        let window = match self.done {
            // the first nearest point: anywhere on the trail
            None => n,
            Some(_) => (start..n).take_while(|&j| self.along(start, j) <= LOOKAHEAD).count().max(1),
        };
        let nearest = (start..start + window).min_by(|&a, &b| distance(here, self.points[a]).total_cmp(&distance(here, self.points[b])))?;
        self.done = Some(nearest);
        let mut pick = nearest;
        while pick + 1 < n && self.along(nearest, pick + 1) <= STEP {
            pick += 1;
        }
        if distance(here, self.points[pick]) <= AT {
            if pick + 1 == n {
                return None;
            }
            pick += 1;
        }
        // a stall skips the nearest point
        match self.mark {
            Some((m, _)) if distance(m, here) >= PROGRESS => self.mark = Some((here, now)),
            Some((_, since)) if now.saturating_sub(since) >= STALL_MS => {
                self.mark = Some((here, now));
                self.floor = (nearest + 1).min(n - 1);
                if nearest + 1 >= n {
                    return None;
                }
            }
            Some(_) => {}
            None => self.mark = Some((here, now)),
        }
        Some(self.points[pick])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camp palisade along y = 50 (x 0..100) with one gate at x 80..86. A run stops at the wall's face (the
    /// server path of a straight run, duo 23); a run through the gate passes.
    fn blocked(from: [f32; 2], to: [f32; 2]) -> [f32; 2] {
        let crosses = (from[1] < 50.) != (to[1] < 50.);
        if !crosses {
            return to;
        }
        let k = (50. - from[1]) / (to[1] - from[1]);
        let x = from[0] + (to[0] - from[0]) * k;
        if (80. ..=86.).contains(&x) {
            to
        } else {
            [from[0] + (to[0] - from[0]) * (k - 0.02), from[1] + (to[1] - from[1]) * (k - 0.02)]
        }
    }

    /// Runs at most `max` subtiles per 500 ms step toward the target.
    fn run(from: [f32; 2], to: [f32; 2], max: f32) -> [f32; 2] {
        let d = distance(from, to);
        let to = if d > max { [from[0] + (to[0] - from[0]) * max / d, from[1] + (to[1] - from[1]) * max / d] } else { to };
        blocked(from, to)
    }

    /// The leader's server points from its start (20, 20) to the gate and out to (40, 90).
    fn leader() -> Vec<[f32; 2]> {
        let mut t = Trails::default();
        t.record(2, [20., 20.], 0);
        assert!(t.leader(|_| true).is_none(), "standing: no leader");
        let mut p = [20., 20.];
        for target in [[83., 40.], [83., 60.], [40., 90.]] {
            while distance(p, target) > 0.5 {
                p = run(p, target, 4.);
                t.record(2, p, 1000);
            }
        }
        assert!(t.leader(|id| id != 2).is_none(), "a unit that is gone does not lead");
        assert_eq!(t.leader(|_| true).map(|(id, _)| id), Some(2));
        assert_eq!(t.grew_ms[&2], 1000);
        t.per_unit[&2].clone()
    }

    #[test]
    fn the_trail_leads_through_the_gate_where_a_straight_run_stops() {
        let trail = leader();
        assert!(trail.iter().any(|p| p[1] > 50.), "the leader got out");
        // a straight run toward the leader's last point from (30, 30) stops at the wall
        let mut me = [30., 30.];
        for _ in 0..200 {
            me = run(me, [40., 90.], 6.);
        }
        assert!(me[1] < 50., "straight: stuck at {me:?}");
        // along the trail: out through the gate to the end
        let mut walk = TrailWalk::new(&trail);
        let mut me = [30., 30.];
        let mut t = 0;
        while let Some(target) = walk.target(me, t) {
            me = run(me, target, 6.);
            t += 500;
            assert!(t < 120_000, "did not finish: at {me:?}");
        }
        assert!(me[1] > 50. && distance(me, [40., 90.]) <= 3., "out at {me:?} after {t} ms");
    }

    #[test]
    fn steps_follow_the_trail_not_a_shortcut_across_the_wall() {
        // the trail runs up to the gate along the inside and back along the outside of the wall
        let trail: Vec<[f32; 2]> = (0..=20).map(|i| [20. + i as f32 * 3., 46.]).chain((0..=20).map(|i| [80. - i as f32 * 3., 54.])).collect();
        let mut walk = TrailWalk::new(&trail);
        // at the start the nearest point is the inside one; the step stays within STEP along the trail
        let target = walk.target([20., 46.], 0).unwrap();
        assert!(target[1] < 50. && target[0] <= 30. + 1e-3, "{target:?}");
        // halfway along the inside, the outside point next to it is not taken
        let target = walk.target([50., 46.], 500).unwrap();
        assert!(target[1] < 50., "no jump across the wall: {target:?}");
        // a stall skips a point
        let mut walk = TrailWalk::new(&[[0., 0.], [5., 0.], [10., 0.], [40., 0.]]);
        let first = walk.target([0., 0.], 0).unwrap();
        assert_eq!(first, [10., 0.]);
        walk.target([0.5, 0.], 1000);
        let skipped = walk.target([0.5, 0.], 1000 + STALL_MS).unwrap();
        assert_eq!(skipped, [10., 0.], "the floor moved past the nearest point");
        assert_eq!(walk.target([10., 0.], 9000), Some([40., 0.]), "at a point: the next one");
        assert!(walk.target([40., 0.], 9500).is_none(), "the end");
        // extend keeps the place; a different trail is not taken
        let mut walk = TrailWalk::new(&[[0., 0.], [5., 0.]]);
        walk.extend(&[[0., 0.], [5., 0.], [9., 0.]]);
        assert_eq!(walk.last(), Some([9., 0.]));
        walk.extend(&[[1., 1.]]);
        assert_eq!(walk.last(), Some([9., 0.]));
    }
}
