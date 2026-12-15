//! Maggot Baby Attack 2 has a FastLit spray followed by a collision-driven slime decal.

pub(super) const PROGRAM: &str =
    "data/hd/vfx/particles/character/enemy/maggotbaby1/vfx_maggotbaby1_attack2.particles";

pub(super) fn is_attack(program: &str) -> bool {
    program.eq_ignore_ascii_case(PROGRAM)
}

pub(super) const DECAL_OMISSION: &str =
    "Maggot Baby Attack 2 slime decal withheld: the stage collision query and projected decal receiver are unavailable";

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::super::super::{load_for, supported_skill};
    use super::PROGRAM;
    use d2r_ui::bestiary::Bestiary;

    #[test]
    #[ignore = "reads installed Bestiary, actor, effect, shader and material assets"]
    fn installed_maggot_attack_timed_effects() {
        let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let game = d2r_assets::gamefiles::require();
        let bytes = game.read(PROGRAM).unwrap();
        assert!(game.holds_bytes(PROGRAM, &bytes));
        let program = EffectProgram::bind(&bytes).unwrap();
        assert!(program.unresolved_functions.is_empty(), "{PROGRAM} has unresolved callbacks");
        let unit = load_for(&root, "maggotbaby1", None, None, None, &wgpu::Limits::default()).unwrap();
        let timeline = unit.timeline.as_ref().unwrap();
        let events = timeline.placements("maggotbaby1", "cpu/A2", "attack2");
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!((event.program.as_str(), event.bone.as_str(), event.time),
            (PROGRAM, "head", f64::from(0.22_f32)));
        assert_eq!(event.local, Mat4::IDENTITY.to_cols_array());
        assert!(!event.hard_kill && event.connection.is_none() && event.detached_clip.is_none());
        assert_eq!((event.due(event.time.next_down()), event.due(event.time)), (None, Some(1)));
        assert_eq!(unit.set.duration("attack2").unwrap(), 0.5);
        for (mode, clip) in [("A1", "attack1"), ("NU", "neutral")] {
            assert!(timeline.placements("maggotbaby1", mode, clip).is_empty());
        }
        let prepared_fx = PreparedEffects::timed(&root, &unit.set, "maggotbaby1", "cpu/A2", &events, &Default::default());
        assert_eq!(prepared_fx.sources.len(), 1);
        let effect = &prepared_fx.sources[0];
        let mount = effect.mount.as_ref().unwrap();
        let Socket::Following(index) = &mount.socket else { panic!("A2 must follow the moving head"); };
        assert!(unit.set.bone_names()[*index].eq_ignore_ascii_case("head"));
        let package = &effect.source.effect.bundle;
        let doc: Value = serde_json::from_slice(&read_file(&package.join("effect.json")).unwrap()).unwrap();
        let records = doc["records"].as_array().unwrap();
        assert_eq!(records.len(), 10);
        for record in records {
            assert_eq!(record["layer"], 2);
            assert_eq!(record["renderer"], 0);
            assert_eq!(record["shaders"][0]["sha256"], "b4ad3056044332eda0d51cee54df46f20f535aac4188cde206e52846100a46a7");
            assert_eq!(record["shaders"][1]["sha256"], "e2d7c3d6acc2e1701c7ecfaf39f60ecfa57e0f1497f5f0eb292911fd2fd19d61");
        }
        let sample_attack = || {
            let identity = Mat4::IDENTITY.to_cols_array();
            let mut vm = effect.instance(None).unwrap();
            let mut previous = None;
            let mut first_head = None;
            let mut visible = Vec::new();
            for tick in 1..=16 {
                let seconds = (event.time + (tick - 1) as f64 / 60.) as f32;
                let pose = unit.set.pose_matrices("attack2", seconds).unwrap();
                let head = mount.in_actor_space(&pose);
                let initial = *first_head.get_or_insert(head);
                if tick == 16 { assert_ne!(head, initial); }
                advance_mounted(&mut vm, head, &identity, &identity, tick, &mut previous).unwrap();
                let frames = effect.source.frames(&vm).unwrap();
                visible.push(frames.iter().filter(|frame| enabled(frame)).count());
                assert_eq!(vm.alive(4), 0, "no scene contact was supplied");
            }
            visible
        };
        let first = sample_attack();
        assert_eq!(first[0], 0);
        assert_eq!(&first[1..15], &[10; 14]);
        assert_eq!(sample_attack(), first);
        let mut picker = Bestiary::default();
        picker.set_preview_skill_filter(supported_skill);
        picker.wait_loaded().unwrap();
        for id in ["maggotbaby1", "maggotbaby2", "maggotbaby3", "maggotbaby4", "maggotbaby5", "maggotbaby6"] {
            assert!(picker.select_by_name(id) && picker.pick_anim("A2"));
            let serial = picker.preview_serial();
            assert!(picker.pick_anim("A1") && picker.pick_anim("A2"));
            assert!(picker.preview_serial() > serial);
        }
    }
}
