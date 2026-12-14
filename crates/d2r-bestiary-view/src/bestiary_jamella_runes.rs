//! Jamella Skill2 writing runes.
//!
//! The installed `skill2` timeline has a single SpawnVFX event. It places the
//! rune program on the `root` socket at 2.1 s for 5.6 s, with zero offsets,
//! no orientation socket, `attachToEntity` false and no hard kill. Admitting
//! this exact detached event is the only change. Everything else uses the
//! timed path's detached socket (`Socket::AtEvent` at the unit origin) and soft stop.
use d2r_render::map_particles::castapi::diabclip::ClipFx;

pub(crate) const TIMELINE: &str = "data/hd/character/npc/jamella/animation/combined.timelines";
pub(crate) const RUNES: &str = "data/hd/vfx/particles/character/npc/jamella/vfx_jamella_writing_runes.particles";

pub(super) fn detached(reference: &str, event: &ClipFx) -> bool {
    reference.eq_ignore_ascii_case(TIMELINE)
        && event.clip.eq_ignore_ascii_case("skill2")
        && event.kind == "SpawnVFX"
        && event.program.eq_ignore_ascii_case(RUNES)
        && event.bone.eq_ignore_ascii_case("root")
        && event.unported == ["attachToEntity false"]
        && event.translation_offset == [0.; 3]
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Timelines;
    use serde_json::json;

    fn timeline(params: serde_json::Value) -> serde_json::Value {
        json!({"timelines":{"skill2":{"duration":8.3,"animationEvents":[
            {"type":"LockUnitRotation","eventTimestamp":0.0,"duration":-1.0,"eventParams":[]},
            {"type":"SpawnVFX","eventTimestamp":2.1,"duration":5.6,"eventParams":params}
        ]},"neutral":{"duration":1.0,"animationEvents":[]}}})
    }

    fn params(attach: bool, bone: &str, offset: f64) -> serde_json::Value {
        json!([
            {"parameterName":"filename","value":RUNES},
            {"parameterName":"attachToEntity","value":attach},
            {"parameterName":"boneName","value":bone},
            {"parameterName":"orientationBoneName","value":""},
            {"parameterName":"translationOffset","value":{"x":offset,"y":0.0,"z":0.0}},
            {"parameterName":"rotationOffset","value":{"x":0.0,"y":0.0,"z":0.0}},
            {"parameterName":"hardKillOnTimeout","value":false}
        ])
    }

    #[test]
    fn jamella_runes_admits_only_the_exact_detached_skill2_event() {
        let source = Timelines::read(TIMELINE.into(), &timeline(params(false, "root", 0.)));
        let events = source.placements("jamella", "compact/S2", "skill2");
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!((event.program.as_str(), event.bone.as_str(), event.time), (RUNES, "root", f64::from(2.1_f32)));
        assert_eq!(event.end, Some(f64::from(2.1_f32) + f64::from(5.6_f32)));
        assert_eq!(event.detached_clip.as_deref(), Some("skill2"));
        assert!(!event.hard_kill && event.connection.is_none() && !event.expired(100.));
        assert!(source.placements("jamella", "compact/NU", "neutral").is_empty());

        // Another owner, socket or an unported offset keeps the existing refusal.
        let other = Timelines::read("data/hd/character/npc/other/animation/combined.timelines".into(),
            &timeline(params(false, "root", 0.)));
        assert!(other.placements("other", "compact/S2", "skill2").is_empty());
        let socket = Timelines::read(TIMELINE.into(), &timeline(params(false, "head", 0.)));
        assert!(socket.placements("jamella", "compact/S2", "skill2").is_empty());
        let offset = Timelines::read(TIMELINE.into(), &timeline(params(false, "root", 1.)));
        assert!(offset.placements("jamella", "compact/S2", "skill2").is_empty());
        // An attached event needs no admission and stays a following socket.
        let attached = Timelines::read(TIMELINE.into(), &timeline(params(true, "root", 0.)));
        let attached = attached.placements("jamella", "compact/S2", "skill2");
        assert_eq!(attached.len(), 1);
        assert!(attached[0].detached_clip.is_none());
    }
}
