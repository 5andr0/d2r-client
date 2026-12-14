//! Client test seam of the SpawnVFX translation offset callers (`clip_fx` reads a finite
//! offset into `ClipFx::translation_offset` and no longer lists it in `unported`). Plain data in and out for
//! the integration tests in `crates/d2r-bestiary-view/tests`, because the copied viewer test modules do not build in
//! this crate. Client only; not part of the viewer copy.
use d2r_render::map_particles::M4;
use serde_json::Value;

/// The Baal throne curse flash of `clip`: (program, bone, authored translation, active clip seconds), or why the
/// curse refuses it.
pub fn throne_flash(timeline: &Value, clip: &str) -> Result<(String, String, [f32; 3], f32), String> {
    super::skills::curse::flash_event(timeline, clip).map(|(event, offset, active)| (event.program, event.bone, offset, active))
}

/// One placement of the timed path (`timed_fx`).
#[derive(Clone, Debug, PartialEq)]
pub struct TimedPlacement {
    pub program: String,
    pub bone: String,
    pub time: f64,
    /// The offset the mount adds in the socket frame.
    pub offset: [f32; 3],
    pub detached: bool,
}

/// The timed path's placements of `clip` in the timeline read from `reference`.
pub fn timed_placements(reference: &str, timeline: &Value, clip: &str) -> Vec<TimedPlacement> {
    super::timed_fx::Timelines::read(reference.into(), timeline)
        .placements("clipfx-seam", "clipfx-seam", clip)
        .into_iter()
        .map(|p| TimedPlacement { program: p.program, bone: p.bone, time: p.time, offset: p.offset, detached: p.detached_clip.is_some() })
        .collect()
}

/// The actor-space shift the timed mount adds for `offset` on the actor-space socket `socket`.
pub fn socket_offset_in_actor_space(socket: &M4, offset: [f32; 3]) -> [f32; 3] {
    super::fx::socket_offset_in_actor_space(socket, offset)
}
