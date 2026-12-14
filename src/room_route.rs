//! Room-graph hops for the unattended BossNav level descent (test-driver navigation only).
//!
//! The greedy BossNav hop aims straight at the exit room and stalls behind maze walls (Catacombs 2/3 in the
//! andy runs: 120 tries without reaching the warp). This module routes over the MapPlan's rooms instead: a
//! breadth-first path from the hero's room to the exit room over rooms whose rectangles share an edge, and the hop
//! goes to the farthest room centre on that path within [`REACH`] subtiles. Teleport passes walls, so edge
//! adjacency (not door adjacency) is enough for a Teleport route. This is AUTHORED test navigation, not game
//! behaviour; `D2R_ROOM_ROUTE=0` restores the greedy hop.

use std::collections::VecDeque;

/// Farthest hop (Chebyshev subtiles) the route takes in one Teleport. AUTHORED, kept under the screen half-width.
pub const REACH: i32 = 30;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_ROOM_ROUTE").map_or(true, |v| v.trim() != "0"))
}

/// Room rectangles in absolute subtiles: `[x0, y0, x1, y1)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    pub r: [i32; 4],
}

impl Room {
    fn contains(&self, p: (i32, i32)) -> bool {
        p.0 >= self.r[0] && p.0 < self.r[2] && p.1 >= self.r[1] && p.1 < self.r[3]
    }
    fn centre(&self) -> (i32, i32) {
        ((self.r[0] + self.r[2]) / 2, (self.r[1] + self.r[3]) / 2)
    }
    fn gap(&self, p: (i32, i32)) -> i32 {
        let dx = (self.r[0] - p.0).max(p.0 - (self.r[2] - 1)).max(0);
        let dy = (self.r[1] - p.1).max(p.1 - (self.r[3] - 1)).max(0);
        dx.max(dy)
    }
    /// Shared edge of positive length (touching sides, overlapping span).
    fn adjacent(&self, o: &Room) -> bool {
        let ox = self.r[0].max(o.r[0]) < self.r[2].min(o.r[2]);
        let oy = self.r[1].max(o.r[1]) < self.r[3].min(o.r[3]);
        let tx = self.r[2] == o.r[0] || o.r[2] == self.r[0];
        let ty = self.r[3] == o.r[1] || o.r[3] == self.r[1];
        (tx && oy) || (ty && ox)
    }
}

/// Next hop from `here` toward `dest` over `rooms`, or None when either end lies outside every room or no path joins
/// them (the caller then keeps its greedy hop).
pub fn next_hop(rooms: &[Room], here: (i32, i32), dest: (i32, i32)) -> Option<(i32, i32)> {
    let nearest = |p: (i32, i32)| -> Option<usize> {
        rooms.iter().position(|r| r.contains(p)).or_else(|| {
            rooms.iter().enumerate().map(|(i, r)| (r.gap(p), i)).filter(|&(g, _)| g <= 3).min().map(|(_, i)| i)
        })
    };
    let (a, b) = (nearest(here)?, nearest(dest)?);
    if a == b {
        // One big room (Catacombs Level 4 is one 22 x 31 tile piece): the hop is still limited to the cast reach.
        return Some(clamp(here, dest));
    }
    let mut prev = vec![usize::MAX; rooms.len()];
    prev[a] = a;
    let mut q = VecDeque::from([a]);
    while let Some(i) = q.pop_front() {
        if i == b {
            break;
        }
        for j in 0..rooms.len() {
            if prev[j] == usize::MAX && rooms[i].adjacent(&rooms[j]) {
                prev[j] = i;
                q.push_back(j);
            }
        }
    }
    if prev[b] == usize::MAX {
        return None;
    }
    let mut path = vec![b];
    while *path.last()? != a {
        let p = prev[*path.last()?];
        path.push(p);
    }
    path.reverse(); // a .. b
    let cheb = |p: (i32, i32)| (p.0 - here.0).abs().max((p.1 - here.1).abs());
    let mut hop = rooms[path[1]].centre();
    for &k in &path[1..] {
        let c = if k == b { dest } else { rooms[k].centre() };
        if cheb(c) <= REACH {
            hop = c;
        } else {
            break;
        }
    }
    Some(clamp(here, hop))
}

/// Pulls a hop farther than [`REACH`] (Chebyshev) back along the line from `here`; a next room centre one 12-tile
/// room away (60 subtiles) can exceed the cast range.
fn clamp(here: (i32, i32), hop: (i32, i32)) -> (i32, i32) {
    let (dx, dy) = (hop.0 - here.0, hop.1 - here.1);
    let d = dx.abs().max(dy.abs());
    if d <= REACH {
        return hop;
    }
    (here.0 + dx * REACH / d, here.1 + dy * REACH / d)
}

/// Rooms of the current MapPlan in absolute subtiles. A piece without `size_tiles` takes the plan's common grid step
/// (the most frequent origin spacing between pieces on one row/column), else 8 tiles.
#[cfg(feature = "world")]
pub fn plan_rooms() -> Option<Vec<Room>> {
    d2r_render::world_host::generated::with_plan(|plan| {
        let origins: Vec<[i32; 2]> = plan.pieces.iter().map(|p| p.tile_origin()).collect();
        let step = |axis: usize| -> i32 {
            let mut counts = std::collections::BTreeMap::<i32, u32>::new();
            for a in &origins {
                for b in &origins {
                    let d = b[axis] - a[axis];
                    if d > 0 && a[1 - axis] == b[1 - axis] {
                        *counts.entry(d).or_default() += 1;
                    }
                }
            }
            counts.into_iter().max_by_key(|&(d, n)| (n, -d)).map_or(8, |(d, _)| d)
        };
        let fallback = [step(0), step(1)];
        let [ox, oy] = plan.origin_tiles;
        plan.pieces
            .iter()
            .map(|p| {
                let [px, py] = p.tile_origin();
                let [sx, sy] = p.size_tiles.unwrap_or(fallback);
                Room { r: [(ox + px) * 5, (oy + py) * 5, (ox + px + sx) * 5, (oy + py + sy) * 5] }
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cells: &[(i32, i32)]) -> Vec<Room> {
        cells.iter().map(|&(x, y)| Room { r: [x * 40, y * 40, x * 40 + 40, y * 40 + 40] }).collect()
    }

    #[test]
    fn routes_around_a_missing_cell() {
        // L-shaped strip: (0,0) (1,0) (1,1) (1,2) (0,2); straight line (0,0)->(0,2) crosses the hole at (0,1).
        let rooms = grid(&[(0, 0), (1, 0), (1, 1), (1, 2), (0, 2)]);
        let hop = next_hop(&rooms, (20, 20), (20, 100)).unwrap();
        // 40-subtile cells: the centre 40 away is clamped to REACH (30) along the line.
        assert_eq!(hop, (50, 20), "first hop goes east into (1,0), not south into the hole");
        let hop = next_hop(&rooms, (60, 20), (20, 100)).unwrap();
        assert_eq!(hop, (60, 50));
    }

    #[test]
    fn same_room_goes_to_the_destination_and_unknown_is_none() {
        let rooms = grid(&[(0, 0), (1, 0)]);
        assert_eq!(next_hop(&rooms, (5, 5), (30, 30)), Some((30, 30)));
        assert_eq!(next_hop(&rooms, (5, 5), (500, 500)), None);
    }

    #[test]
    fn skips_rooms_within_reach() {
        // 10-subtile rooms in a row: the hop takes the farthest centre within REACH.
        let rooms: Vec<Room> = (0..8).map(|i| Room { r: [i * 10, 0, i * 10 + 10, 10] }).collect();
        let hop = next_hop(&rooms, (5, 5), (75, 5)).unwrap();
        assert_eq!(hop, (35, 5));
    }

    #[test]
    fn far_next_room_is_clamped_to_reach() {
        // 60-subtile rooms (12 tiles): the next centre is 60 away, the hop stops REACH along the line.
        let rooms: Vec<Room> = (0..3).map(|i| Room { r: [i * 60, 0, i * 60 + 60, 60] }).collect();
        let hop = next_hop(&rooms, (30, 30), (150, 30)).unwrap();
        assert_eq!(hop, (30 + REACH, 30));
    }

    #[test]
    fn one_big_room_is_clamped_to_reach() {
        // Catacombs Level 4 is one piece. A cast within the same room can still exceed the range.
        let rooms = vec![Room { r: [0, 0, 160, 160] }];
        assert_eq!(next_hop(&rooms, (5, 5), (95, 5)), Some((5 + REACH, 5)));
        assert_eq!(next_hop(&rooms, (5, 5), (20, 25)), Some((20, 25)));
    }
}
