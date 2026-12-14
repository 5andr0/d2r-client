use super::*;
use super::super::{load_for, supported_skill};
use super::super::timed_fx::jamella_runes::{RUNES, TIMELINE};
use d2r_ui::bestiary::Bestiary;

/// Installed Jamella Skill2: picker reachability, the single source event,
/// the detached root socket and the original rune program from birth through
/// its soft stop at 7.7 s to the clip's 8.3 s end.
#[test]
#[ignore = "reads installed Jamella picker, actor, timeline, socket and original rune package"]
fn installed_jamella_skill2_writing_runes() {
    let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
    let game = d2r_assets::gamefiles::require();
    let sha = prepared::sha256_hex(&game.read(RUNES).unwrap());
    println!("JAMELLA source program={RUNES} sha256={sha}");

    let mut picker = Bestiary::default();
    picker.set_preview_skill_filter(supported_skill);
    picker.wait_loaded().unwrap();
    assert!(picker.select_by_name("Jamella"));
    assert!(picker.pick_anim("NU"));
    let neutral = picker.preview_serial();
    assert!(picker.pick_anim("S2"));
    let first = picker.preview_serial();
    assert!(first > neutral, "S2 starts a new preview");
    assert!(picker.pick_anim("S2"));
    assert_eq!(picker.preview_serial(), first, "repeat S2 keeps the running preview");
    assert!(picker.pick_anim("NU") && picker.pick_anim("S2"));
    assert!(picker.preview_serial() > first, "NU then S2 restarts the action");
    assert!(picker.pick_anim("NU"));

    let unit = load_for(&root, "jamella", None, None, None, &wgpu::Limits::default()).unwrap();
    let timeline = unit.timeline.as_ref().unwrap();
    assert!(timeline.reference.eq_ignore_ascii_case(TIMELINE), "{}", timeline.reference);
    let duration = unit.set.duration("skill2").unwrap();
    println!("JAMELLA actor clip=skill2 duration={duration} aliases={:?}", unit.clip_aliases);
    for clip in ["neutral", "walk", "skill1", "death", "attack1", "cast"] {
        assert!(timeline.placements("jamella", "cpu/other", clip).is_empty(), "{clip}");
    }
    let events = timeline.placements("jamella", "cpu/S2", "skill2");
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!((event.program.as_str(), event.bone.as_str(), event.time), (RUNES, "root", f64::from(2.1_f32)));
    let end = f64::from(2.1_f32) + f64::from(5.6_f32);
    assert_eq!(event.end, Some(end));
    assert_eq!(event.detached_clip.as_deref(), Some("skill2"));
    assert!(!event.hard_kill && event.connection.is_none());
    assert_eq!(event.local, Mat4::IDENTITY.to_cols_array());
    assert_eq!((event.due(event.time.next_down()), event.due(event.time)), (None, Some(1)));
    assert!(!event.expired(f64::from(duration)), "soft stop: no hard kill at the timeout");

    let effects = PreparedEffects::timed(&root, &unit.set, "jamella", "cpu/S2", &events, &Default::default());
    assert_eq!(effects.sources.len(), 1, "rune program must bind");
    let source = &effects.sources[0];
    let mount = source.mount.as_ref().unwrap();
    let Socket::AtEvent(birth) = &mount.socket else { panic!("runes must stay where they spawn") };
    assert_eq!(*birth, Mat4::IDENTITY.to_cols_array(), "detached: the unit origin");
    let mut slots = BTreeMap::new();
    for cfg in &source.source.configs {
        *slots.entry(cfg.layer).or_insert(0) += 1;
    }
    let records: Vec<_> = source.source.effect.records.iter().map(|r| (r.part, r.additive, r.vs.2.clone(), r.ps.2.clone())).collect();
    println!("JAMELLA package records={} slots={slots:?} lights={} record_detail={records:?}",
        source.source.effect.records.len(), source.lights.len());

    let identity = Mat4::IDENTITY.to_cols_array();
    let mut vm = source.instance(None).unwrap();
    let mut previous = None;
    let (mut peak, mut first_live, mut last_live, mut stopped_at) = (0, None, None, None);
    let mut samples = Vec::new();
    let ticks = ((f64::from(duration) - event.time) * 60.).floor() as u64;
    for tick in 1..=ticks {
        let elapsed = event.time + (tick - 1) as f64 / 60.;
        if elapsed >= end && !vm.is_stopped() {
            vm.stop_effect();
            stopped_at = Some(tick);
        }
        let pose = unit.set.pose_matrices("skill2", elapsed as f32).unwrap();
        let emitter = advance_mounted(&mut vm, mount.in_actor_space(&pose), &identity, &identity, tick, &mut previous).unwrap();
        let frames = source.source.frames(&vm).unwrap();
        let mut layers = BTreeMap::new();
        for (cfg, frame) in source.source.configs.iter().zip(&frames) {
            if enabled(frame) {
                *layers.entry(cfg.layer).or_insert(0) += 1;
            }
        }
        let live: usize = layers.values().sum();
        let lit = light_samples(&vm, &source.source.plans, &source.lights, &emitter)
            .iter().filter(|light| light.record().is_some()).count();
        if live > 0 {
            first_live.get_or_insert(tick);
            last_live = Some(tick);
        }
        peak = peak.max(live);
        if tick % 30 == 1 || stopped_at == Some(tick) || tick == ticks {
            samples.push(format!("t={elapsed:.3}s tick={tick} live={live} layers={layers:?} lights={lit} stopped={} drained={}",
                vm.is_stopped(), vm.stopped_and_drained()));
        }
    }
    for line in &samples { println!("JAMELLA vm {line}"); }
    println!("JAMELLA summary peak={peak} first_live_tick={first_live:?} last_live_tick={last_live:?} stopped_tick={stopped_at:?} ticks={ticks} drained_at_clip_end={}",
        vm.stopped_and_drained());
    assert!(peak > 0, "the rune program produced no enabled records");
    assert!(stopped_at.is_some(), "soft stop at 7.7 s must fall inside the clip");
}
