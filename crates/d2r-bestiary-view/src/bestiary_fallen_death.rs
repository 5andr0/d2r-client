//! Source socket ownership for the Fallen Death timeline.
use d2r_render::map_actor::ActorSet;
use d2r_render::map_particles::{M4, castapi::diabclip::ClipFx};

const BLOOD_ARC: &str = "data/hd/vfx/particles/character/enemy/fallen1/death/vfx_fallen_bloodarc.particles";
const TIMELINE: &str = "data/hd/character/enemy/fallen1/animation/combined.timelines";

pub(super) fn detached(reference: &str, event: &ClipFx) -> bool {
    reference.eq_ignore_ascii_case(TIMELINE)
        && event.clip.eq_ignore_ascii_case("death")
        && event.kind == "SpawnVFX"
        && event.program.eq_ignore_ascii_case(BLOOD_ARC)
        && event.bone.eq_ignore_ascii_case("neck_bind_jnt")
        && event.unported == ["attachToEntity false"]
        && event.translation_offset == [0.; 3]
}

/// A detached effect (`attachToEntity` false) spawns in the unit world: the
/// preview actor's origin and frame, not its bone, and stays there. Orbit and
/// preview scale apply to the entire scene.
pub(super) enum Socket {
    Following(usize),
    AtEvent(M4),
}

impl Socket {
    pub(super) fn detached(actor: &ActorSet, clip: &str, time: f64) -> Result<Self, String> {
        let duration = f64::from(actor.duration(clip).map_err(|e| e.to_string())?);
        if !time.is_finite() || time < 0. || time >= duration {
            return Err(format!("{clip}: detached effect time {time} outside the animation"));
        }
        Ok(Self::AtEvent(glam::Mat4::IDENTITY.to_cols_array()))
    }

    pub(super) fn parent<'a>(&'a self, pose: &'a [M4]) -> &'a M4 {
        match self {
            Self::Following(index) => &pose[*index],
            Self::AtEvent(matrix) => matrix,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{fx::PreparedEffects, load_for, supported_skill};
    use d2r_bestiary::modifiers::{Rank, profile};
    use d2r_ui::bestiary::Bestiary;
    use std::path::PathBuf;

    #[test]
    #[ignore = "reads installed Fallen actor, picker, timelines and original effect packages"]
    fn installed_fallen_death_timed_effects() {
        let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let game = d2r_assets::gamefiles::require();
        let mut ui = Bestiary::default();
        ui.set_preview_skill_filter(supported_skill);
        ui.wait_loaded().unwrap();
        for difficulty in 0..3 {
            ui.difficulty = difficulty;
            for id in ["fallen1", "fallen2", "fallen3", "fallen4", "fallen5", "fallen6", "fallen7", "fallen8", "Rakanishu"] {
                assert!(ui.select_by_name(id) && ui.pick_anim("DT"), "{id}");
                let serial = ui.preview_serial();
                assert!(ui.pick_anim("DT"));
                assert_eq!(ui.preview_serial(), serial, "{id}: same selection");
                assert!(ui.pick_anim("NU") && ui.pick_anim("DT"));
                assert!(ui.preview_serial() > serial, "{id}: action re-entry");
                let catalogue = ui.catalogue().unwrap();
                let entry = catalogue.entries.iter().find(|row| row.id == id).unwrap();
                let modifiers = profile(&catalogue.tables, entry, difficulty);
                if id == "Rakanishu" {
                    assert_eq!(modifiers.default_rank, Rank::Unique);
                    assert!(!modifiers.fixed.is_empty());
                } else {
                    assert_eq!(modifiers.default_rank, Rank::Normal);
                    assert!(modifiers.fixed.is_empty());
                }
            }
        }

        let actor = load_for(&root, "fallen1", Some("fallen1"), None, None, &wgpu::Limits::default()).unwrap();
        let timeline = actor.timeline.as_ref().unwrap();
        let placements = timeline.placements("fallen1", "cpu/DT", "death");
        assert!(timeline.placements("fallen1", "cpu/NU", "neutral").is_empty());
        assert_eq!(placements.len(), 2);
        let expected = [
            ("vfx_fallen_bloodspray.particles", 0.105_f32, false),
            ("vfx_fallen_bloodarc.particles", 0.300000042_f32, true),
        ];
        for (event, (name, time, fixed)) in placements.iter().zip(expected) {
            assert!(event.program.ends_with(name));
            let bytes = game.read(&event.program).unwrap();
            assert!(game.holds_bytes(&event.program, &bytes));
            let program = d2r_particles::pvm::EffectProgram::bind(&bytes).unwrap();
            assert!(program.unresolved_functions.is_empty(), "{} has unresolved callbacks", event.program);
            assert!(program.layers.iter().any(|l| !l.renderers.is_empty()), "{} has no renderers", event.program);
            assert_eq!((event.time, event.bone.as_str()), (f64::from(time), "neck_bind_jnt"));
            assert_eq!(event.detached_clip.as_deref(), fixed.then_some("death"));
            assert!(event.connection.is_none() && event.end.is_none() && !event.hard_kill);
            assert_eq!((event.due(event.time.next_down()), event.due(event.time)), (None, Some(1)));
            let index = actor.set.bone_index(&event.bone).unwrap();
            let birth = actor.set.pose_matrices("death", time).unwrap().world[index];
            let later = actor.set.pose_matrices("death", time + 0.2).unwrap();
            assert_ne!(birth, later.world[index]);
            let socket = if fixed { Socket::detached(&actor.set, "death", event.time).unwrap() } else { Socket::Following(index) };
            let unit_origin = glam::Mat4::IDENTITY.to_cols_array();
            assert_eq!(*socket.parent(&later.world), if fixed { unit_origin } else { later.world[index] });
            assert!(!fixed || birth[12..15] != unit_origin[12..15], "the blood arc leaves the neck bone for the unit origin");
        }
        let effects = PreparedEffects::timed(&root, &actor.set, "fallen1", "cpu/DT", &placements, &Default::default());
        let bound: Vec<_> = effects.names().collect();
        println!("FALLEN Death ordinary picker=27 source_occurrences=2 native_package={bound:?}");
    }
}
