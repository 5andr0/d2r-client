//! The input FIFO owns the press. This single-use value follows just its walk query.
use super::{MouseButton, MousePress, Snapshot};
use d2_gs::d2gs::Position;

pub(super) fn enabled() -> bool {
    std::env::var_os("D2R_WALK_PICK_TRACE").is_some_and(|v| v == "1")
}

pub(super) struct WalkQuery {
    pub(super) pixel: [f32; 2],
    pub(super) press: Option<QueryPress>,
}

pub(super) struct QueryPress {
    edge: u64,
    pixel: [f32; 2],
    window_extent: [u32; 2],
    frame: u64,
    confirmed: Option<Position>,
    route: Option<Position>,
    room: Option<(u8, [u16; 2])>,
}

fn confirmed_position(snapshot: &Snapshot) -> Option<Position> {
    if let Some([x, y]) = snapshot.movement.and_then(|m| m.confirmed) {
        let exact = |n: f32| (0.0..=f32::from(u16::MAX)).contains(&n) && n.fract() == 0.0;
        return (exact(x) && exact(y)).then(|| Position { x: x as u16, y: y as u16 });
    }
    snapshot.world_hero.filter(|h| Some(h.world) == snapshot.world_identity).map(|h| h.position)
}

impl QueryPress {
    pub(super) fn dequeued(
        pointer: Option<MousePress>, frame: Option<u64>, window_extent: [u32; 2],
        snapshot: &Snapshot, route: Option<Position>,
    ) -> Option<Self> {
        let frame = frame?;
        let p = pointer?;
        let edge = p.ground_edge?;
        if p.button != MouseButton::Left || p.trace?.id != edge {
            return None;
        }
        let confirmed = confirmed_position(snapshot);
        #[cfg(feature = "world")]
        let room = confirmed.and_then(|pos| super::world_host::cached_ground_room(snapshot, pos));
        #[cfg(not(feature = "world"))]
        let room = None;
        Some(Self { edge, pixel: p.cursor, window_extent, frame, confirmed, route, room })
    }

    pub(super) fn skipped(self, reason: &'static str) {
        use std::io::Write;
        let _ = writeln!(std::io::stderr().lock(),
            "move: ground query skipped button=Left edge={} window_frame={} original_pixel={:?} window_extent={:?} reason={reason}",
            self.edge, self.frame, self.pixel, self.window_extent);
    }
}

#[cfg(feature = "world")]
pub(super) fn query<T>(press: Option<QueryPress>, pick: impl FnOnce() -> T) -> T {
    use d2r_render::world_host::walk_pick_context::{Press, Room, with_press};
    let Some(p) = press else { return pick() };
    let cell = |p: Position| [p.x, p.y];
    let facts = Press {
        ground_edge: p.edge, original_pixel: p.pixel, window_extent: p.window_extent, window_frame: p.frame,
        confirmed_room: p.room.map(|(level, tile)| Room { level, tile }),
        confirmed_origin_act: p.confirmed.map(cell), route_origin_act: p.route.map(cell),
    };
    with_press(facts, pick)
}
