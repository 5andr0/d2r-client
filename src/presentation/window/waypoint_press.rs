//! Joins the existing physical-edge decision to the copied world bounds and actual local queue.
use super::super::{Action, world_view::FrameBounds};
use crate::stash_pick::ObjectKey;

#[derive(Clone, Copy)]
pub(super) struct Capture {
    pub behind_edge: bool,
    pub down_at: std::time::Instant,
    pub modal: bool,
    pub stale: bool,
}

#[derive(Debug, PartialEq)]
enum Draw {
    NoFrame,
    Missing,
    Ambiguous,
    Invalid,
    Rect([f32; 4]),
}

fn drawn(frame: Option<&FrameBounds>, key: ObjectKey) -> Draw {
    let Some(frame) = frame.filter(|f| f.waypoint_frame.is_some()) else {
        return Draw::NoFrame;
    };
    let Some(supplier) = key.supplier_key() else {
        return Draw::Missing;
    };
    let mut matching = frame.objects.iter().filter(|(k, _)| *k == supplier);
    let Some((_, rect)) = matching.next() else {
        return Draw::Missing;
    };
    if matching.next().is_some() {
        return Draw::Ambiguous;
    }
    if rect.iter().any(|v| !v.is_finite()) || rect[2] <= 0. || rect[3] <= 0. {
        return Draw::Invalid;
    }
    Draw::Rect(*rect)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    Object(u32, u32),
    Npc(u32, u32),
    Player(u32, u32),
    Pickup,
    Drop,
    Cast,
    Move,
}

impl Request {
    // Only the ordinary world-pick slots of this press reach this projection.
    pub(super) fn pick(action: &Action) -> Option<Self> {
        match action {
            Action::OperateStash { object } => Some(Self::Object(object.guid, object.generation)),
            Action::InteractPlayer { player, generation } => {
                Some(Self::Player(*player, *generation))
            }
            Action::PickUpGroundItem { .. } => Some(Self::Pickup),
            Action::DropCursorItem { .. } | Action::DropCarriedItem { .. } => Some(Self::Drop),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Gate(&'static str),
    GroundItem(u32, u32),
    Npc(u32, u32),
    Object(u32, u32),
    Player(Option<u32>),
    Cast,
    Ground,
}

pub(super) struct Observation {
    pub owner: Option<Owner>,
    edge: u64,
    pub extent: [u32; 2],
    window: [u32; 2],
    pixel: [f32; 2],
    capture: Capture,
    queued_ms: u128,
    moved: bool,
    still_down: bool,
    modal: bool,
    ready: bool,
    pointer_published: bool,
    frame: Option<u64>,
    rows: Vec<(u32, u32, u8, Draw)>,
    pub queue: Vec<(Request, bool)>,
}

impl Observation {
    pub(super) fn new(
        edge: u64,
        extent: [u32; 2],
        window: [u32; 2],
        pixel: [f32; 2],
        capture: Capture,
        moved: bool,
        still_down: bool,
        modal: bool,
        ready: bool,
        bindings: Option<&[(ObjectKey, u8)]>,
        bounds: Option<&FrameBounds>,
    ) -> Self {
        let rows = bindings
            .unwrap_or_default()
            .iter()
            .filter(|_| !capture.stale)
            .map(|&(key, mode)| (key.guid, key.generation, mode, drawn(bounds, key)))
            .collect();
        Self {
            owner: None,
            edge,
            extent,
            window,
            pixel,
            queued_ms: capture.down_at.elapsed().as_millis(),
            capture,
            moved,
            still_down,
            modal,
            ready,
            pointer_published: bindings.is_some(),
            frame: bounds.and_then(|f| f.waypoint_frame),
            rows,
            queue: Vec::new(),
        }
    }

    pub(super) fn presented(self, covered: bool, current: bool) {
        let stale = self.capture.stale || !current;
        let bindings = (!stale && self.pointer_published).then_some(self.rows);
        // Keep this schema numeric or closed-enum only. Arbitrary Action, Snapshot and source Debug
        // output can contain private fields. Gate names come from the physical-edge arbitration code.
        eprintln!(
            "d2r-client waypoint-press-v1 edge={} frame={:?} extent={:?} window={:?} pixel={:?} queued_ms={} behind_edge={} moved={} still_down={} modal_down={} modal_frame={} input_ready={} covered={} stale={} class429_guid_gen_mode_draw={:?} owner={:?} world_request_channel_open={:?}",
            self.edge,
            self.frame,
            self.extent,
            self.window,
            self.pixel,
            self.queued_ms,
            self.capture.behind_edge,
            self.moved,
            self.still_down,
            self.capture.modal,
            self.modal,
            self.ready,
            covered,
            stale,
            bindings,
            self.owner,
            self.queue
        );
    }
}
