use super::*;
use super::super::{boss_appearance::Encounter, load_monster_preview_for, supported_skill};
use d2r_ui::bestiary::{Bestiary, SelectedSkill};

const CAST: &str = "data/hd/vfx/particles/character/enemy/vampire1/vfx_vampire1_cast.particles";

#[test]
#[ignore = "reads installed Vampire actors, skeleton, animation, skill slots and original shader package"]
fn installed_vampire_cast_timed_effects() {
    let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
    let game = d2r_assets::gamefiles::require();
    let bytes = game.read(CAST).unwrap();
    assert!(game.holds_bytes(CAST, &bytes));
    let program = EffectProgram::bind(&bytes).unwrap();
    assert!(program.unresolved_functions.is_empty(), "{CAST} has unresolved callbacks");
    let mut picker = Bestiary::default();
    picker.set_preview_skill_filter(supported_skill);
    picker.wait_loaded().unwrap();
    let identity = Mat4::IDENTITY.to_cols_array();
    for (index, selector) in [2, 3, 4, 5, 6, 5, 2, 5, 5].into_iter().enumerate() {
        let actor = format!("vampire{}", index + 1);
        assert!(picker.select_by_name(&actor) && picker.pick_anim("SC"), "{actor}: SC");
        let fireball = SelectedSkill { skill_id: 169, monstats_slot: 1 };
        assert!(supported_skill(&actor, fireball) && picker.pick_skill(1), "{actor}: Fireball");
        assert!(picker.pick_anim("SC"), "{actor}: return to raw cast");
        for (slot, id, offered) in [(2,170,true), (3,171,false), (4,333,true)] {
            assert_eq!(supported_skill(&actor, SelectedSkill { skill_id: id, monstats_slot: slot }), offered);
            assert_eq!(picker.pick_skill(slot), offered, "{actor}: skill {id}");
            assert!(picker.pick_anim("SC"));
        }
        let serial = picker.preview_serial();
        assert!(picker.pick_anim("SC"));
        assert_eq!(picker.preview_serial(), serial, "{actor}: raw SC re-selection");
        assert!(picker.pick_anim("NU") && picker.pick_anim("SC"));
        assert!(picker.preview_serial() > serial);
        let unit = load_monster_preview_for(&root, "vampire1", Some(&actor), None, None,
            Some(Encounter::SourceVariant(selector)), false, &wgpu::Limits::default()).unwrap();
        let timeline = unit.timeline.as_ref().unwrap();
        let events = timeline.placements(&actor, "cpu/SC", "cast");
        assert_eq!(events.len(), 1);
        assert!(timeline.placements(&actor, "cpu/NU", "neutral").is_empty());
        assert!(timeline.placements(&actor, "cpu/A1", "attack1").is_empty());
        assert!(unit.effects.as_ref().into_iter().flat_map(|fx| fx.names()).all(|p| p != CAST));
        let event = &events[0];
        assert_eq!((event.program.as_str(), event.bone.as_str(), event.time), (CAST,"L_Wrist",0.));
        assert_eq!(event.local, identity);
        assert_eq!(event.end, None);
        assert!(!event.hard_kill && event.connection.is_none());
        assert_eq!((event.due(-f64::EPSILON), event.due(0.)), (None, Some(1)));
        let duration = unit.set.duration("cast").unwrap();
        assert!((duration - 1.1666667).abs() < 0.000001, "{actor}: original GR2 clock");
        let effects = PreparedEffects::timed(&root, &unit.set, &actor, "cpu/SC", &events, &Default::default());
        assert_eq!(effects.sources.len(), 1, "{actor}: original timed package");
        let effect = &effects.sources[0];
        let mount = effect.mount.as_ref().unwrap();
        let Socket::Following(wrist) = &mount.socket else { panic!("{actor}: cast must follow the wrist"); };
        let wrist = *wrist;
        assert_eq!(unit.set.bone_names()[wrist], "L_Wrist");
        let mut vm = effect.instance(None).unwrap();
        let track = effect.cast_track.as_ref().expect("Vampire cast must have an original socket track");
        let mut slots = std::collections::BTreeMap::new();
        for config in &effect.source.configs {
            *slots.entry((config.layer, config.renderer)).or_insert(0_usize) += 1;
        }
        let mut reference = Vec::new();
        let mut peak = 0;
        let mut live_window = Vec::new();
        let mut lit = false;
        let initial = unit.set.pose_matrices("cast", 0.).unwrap().world[wrist];
        let mut moved = false;
        for tick in 1..=(f64::from(duration) * 60.).ceil() as u64 {
            let seconds = (tick - 1) as f32 / 60.;
            let pose = unit.set.pose_matrices("cast", seconds).unwrap();
            let bone = mount.in_actor_space(&pose);
            moved |= bone[12..15] != initial[12..15];
            let emitter = track.advance(&mut vm, &identity, &identity, tick).unwrap();
            for (&(layer, renderer), &capacity) in &slots {
                let live = vm.pools[layer].particles.iter().filter(|particle| !particle.is_dead()).count();
                assert!(live <= capacity, "{actor}: layer {layer}/{renderer} needs {live} records, package has {capacity} at tick {tick}");
            }
            let frames = effect.source.frames(&vm).unwrap();
            let records = frames.iter().filter(|frame| enabled(frame)).count();
            if records > 0 { live_window.push(tick); }
            peak = peak.max(records);
            let lights = light_samples(&vm, &effect.source.plans, &effect.lights, &emitter);
            lit |= lights.iter().any(|sample| sample.record().is_some());
            reference.push(frames.into_iter().map(|f| (f.sample, f.side)).collect::<Vec<_>>());
        }
        if index == 0 {
            // Independent restarted instances replay the same fixed source ticks at different UI rates.
            for hz in [15., 24., 25., 30., 50., 60., 90., 120., 144.] {
                let mut replay = effect.instance(None).unwrap();
                for frame in 0..(duration * hz).ceil() as u32 {
                    let seconds = frame as f32 / hz;
                    let due = event.due(f64::from(seconds)).unwrap();
                    track.advance(&mut replay, &identity, &identity, due).unwrap();
                    assert_eq!(replay.frame, due);
                    let sample: Vec<_> = effect.source.frames(&replay).unwrap().into_iter().map(|f| (f.sample, f.side)).collect();
                    assert_eq!(sample, reference[due as usize - 1], "{actor} replay at {hz} Hz, frame {frame}");
                }
            }
        }
        assert!(moved && lit && peak > 25 && live_window.contains(&30), "{actor}: no visible mounted cast at capture time");
        println!("VAMPIRE-SC actor={actor} selector={selector} duration={duration:.9} bone={} records={} live={live_window:?} peak={peak} lights={} admitted={lit}",
            wrist, effect.source.effect.records.len(), effect.lights.len());
    }
}

