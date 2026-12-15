use super::*;
use super::super::{load_for, supported_skill};
use d2r_ui::bestiary::{Bestiary, SelectedSkill};

#[test]
#[ignore = "reads installed Willowisp source, picker, animation, sockets and original shader package"]
fn installed_willowisp_cast_timed_effects() {
    let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
    let game = d2r_assets::gamefiles::require();
    let bytes = game.read(WILLOWISP_CAST).unwrap();
    assert!(game.holds_bytes(WILLOWISP_CAST, &bytes));
    let program = EffectProgram::bind(&bytes).unwrap();
    assert!(program.unresolved_functions.is_empty(), "{WILLOWISP_CAST} has unresolved callbacks");
    let mut picker = Bestiary::default();
    picker.set_preview_skill_filter(supported_skill);
    picker.wait_loaded().unwrap();
    assert!(!picker.select_by_name("SOUL"));
    let unit = load_for(&root, "willowisp1", None, None, None, &wgpu::Limits::default()).unwrap();
    let timeline = unit.timeline.as_ref().unwrap();
    assert_eq!(unit.set.duration("cast").unwrap(), 0.6333334);
    for clip in ["neutral", "attack1", "skill1"] {
        assert!(timeline.placements("willowisp1", clip, clip).iter().all(|event| event.program != WILLOWISP_CAST));
    }
    assert!(unit.effects.as_ref().unwrap().names().all(|path| !path.eq_ignore_ascii_case(WILLOWISP_CAST)));
    let events = timeline.placements("willowisp1", "cpu/SC", "cast");
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!((event.program.as_str(), event.bone.as_str(), event.time),
        (WILLOWISP_CAST, "root", f64::from(0.0333333351_f32)));
    assert!(event.end.is_none() && !event.hard_kill && event.connection.is_none());
    assert_eq!(event.local, Mat4::IDENTITY.to_cols_array());
    assert_eq!((event.due(event.time.next_down()),event.due(event.time)), (None,Some(1)));
    let effects = PreparedEffects::timed(&root, &unit.set, "willowisp1", "cpu/SC", &events, &Default::default());
    assert_eq!(effects.sources.len(), 1);
    let source = &effects.sources[0];
    let mount = source.mount.as_ref().unwrap();
    let Socket::Following(root_bone) = &mount.socket else { panic!("cast must follow root"); };
    assert!(unit.set.bone_names()[*root_bone].eq_ignore_ascii_case("root"));
    assert_eq!(source.lights.len(), 1);
    let mut slots = BTreeMap::new();
    for cfg in &source.source.configs {
        *slots.entry(cfg.layer).or_insert(0) += 1;
    }
    assert_eq!(slots, BTreeMap::from([(3,1), (6,256)]));
    let run = |mut vm: EffectInstance| {
        let identity = Mat4::IDENTITY.to_cols_array();
        let mut previous = None;
        let mut emitter = identity;
        for tick in 1..=19 {
            let t = (event.time + (tick - 1) as f64 / 60.) as f32;
            let pose = unit.set.pose_matrices("cast", t).unwrap();
            emitter = advance_mounted(&mut vm, mount.in_actor_space(&pose), &identity, &identity, tick, &mut previous).unwrap();
        }
        assert!(light_samples(&vm, &source.source.plans, &source.lights, &emitter)
            .iter().any(|light| light.record().is_some()));
        let frames = source.source.frames(&vm).unwrap();
        let mut layers = BTreeSet::new();
        let mut bytes = Vec::new();
        for (cfg, frame) in source.source.configs.iter().zip(frames) {
            if enabled(&frame) {
                layers.insert(cfg.layer);
                bytes.extend(frame.sample);
                for (_, side) in frame.side { bytes.extend(side); }
            }
        }
        assert_eq!(layers, BTreeSet::from([3, 6]));
        prepared::sha256_hex(&bytes)
    };
    let default = run(source.instance(None).unwrap());
    let mut hashes = BTreeMap::new();
    for (id, class, selector) in [("willowisp1","willowisp1",2), ("willowisp2","willowisp2",3),
        ("willowisp3","willowisp3",4), ("willowisp4","willowisp4",5), ("willowisp5","willowisp5",2),
        ("willowisp6","willowisp6",5), ("willowisp7","willowisp7",2), ("willowisp8","willowisp8",2),
        ("The Tormentor","willowisp3",9)] {
        assert!(picker.select_by_name(id) && picker.pick_anim("SC"));
        assert!(!supported_skill(class, SelectedSkill { skill_id: 53, monstats_slot: 1 }));
        assert!(!picker.pick_skill(1));
        let serial = picker.preview_serial();
        assert!(picker.pick_anim("NU") && picker.pick_anim("SC"));
        assert!(picker.preview_serial() > serial);
        let tables = &picker.catalogue().unwrap().tables;
        if id == "The Tormentor" {
            let row = tables.superuniques.find("Superunique", id).unwrap();
            for col in ["Utrans","Utrans(N)","Utrans(H)"] {
                assert_eq!(tables.superuniques.get(row, col).parse::<i32>().unwrap(), selector);
            }
        } else {
            let row = tables.monstats.find("Id", class).unwrap();
            assert_eq!(tables.monstats.get(row,"TransLvl").parse::<i32>().unwrap() + 2, selector);
        }
        let actual = run(source.instance(Some(selector)).unwrap());
        let expected = run(EffectInstance::new(source.source.program.clone(), InstanceConfig {
            color_variant: Some(selector), native_axes: true, ..Default::default()
        }).unwrap());
        assert_eq!(actual, expected, "{id}: timed source instance must receive the actor selector");
        assert_ne!(actual, default, "{id}: unbound palette reached the mounted cast");
        if let Some(prior) = hashes.insert(selector, actual.clone()) { assert_eq!(actual, prior); }
        println!("WILLOWISP-SC use=483 picker={id} actor={class} selector={selector} socket=root tick=19 frame_sha256={actual}");
    }
    assert_eq!(hashes.keys().copied().collect::<Vec<_>>(), [2,3,4,5,9]);
}
