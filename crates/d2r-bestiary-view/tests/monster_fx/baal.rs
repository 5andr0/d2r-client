//! CPU controls from the view's Baal tests. Only the picker request crosses the public seam.
use super::*;
use crate::bestiary_view::{self as view, monster_fx_seam::prepared};
use d2r_ui::bestiary::View;

pub fn nova316(root: &Path, selection: &View) {
    let monster = &selection.monstats_id;
    let (rig, prepared) = prepared(root, selection);
    let view::PreparedSkill::Diablo(source) = prepared else {
        panic!("missing 316 renderer")
    };
    let (cast, resources) = (&source.cast, &source.resources);
    let world = glam::Mat4::IDENTITY.to_cols_array();
    assert_eq!((cast.clip(), cast.release, cast.plan.range_frames), ("skill3", 13, 40.));
    let range = cast.receiver_distance([0.; 3], [0.; 3], [0., 1.], 2, 14.);
    let target = PreviewTarget {
        position_hd: [0., 0., range],
        size: 2,
        alive: true,
        hostile: true,
        attackable: true,
    };
    let cycle = Cycle::prepare(cast, &rig.set, &world, [0., 1.], &target).unwrap();
    let Route::BaalNova(nova) = &cast.route else {
        unreachable!()
    };
    let rays: Vec<_> = cycle.units.iter().filter(|u| u.program == cast.plan.program).collect();
    assert_eq!(rays.len(), 64);
    assert!(rays.iter().all(|u| (u.delay_s - 0.52).abs() < 0.00001));
    let hits = cycle
        .cues
        .iter()
        .filter(|(_, cue)| matches!(cue, DiabloCue::Hit))
        .count();
    let impacts = cycle.units.iter().filter(|u| u.program == nova.impact.program).count();
    assert!(hits > 0 && impacts > 0);
    assert!(
        cycle
            .cues
            .iter()
            .any(|(t, c)| *t == 0. && matches!(c, DiabloCue::OneShot { name, .. } if name == "baal_novacast"))
    );
    assert!(
        cycle
            .cues
            .iter()
            .any(|(_, c)| matches!(c, DiabloCue::TravelStart { name, .. } if name == "baal_novacast"))
    );
    let friendly = Cycle::prepare(
        cast,
        &rig.set,
        &world,
        [0., 1.],
        &PreviewTarget {
            hostile: false,
            ..target
        },
    )
    .unwrap();
    assert!(!friendly.cues.iter().any(|(_, c)| matches!(c, DiabloCue::Hit)));
    assert!(!friendly.units.iter().any(|u| u.program == nova.impact.program));
    let mut play = Playback::new(resources).unwrap();
    let mut peak = 0;
    let mut delivered = 0;
    for frame in 0..=(cast.period * 2 * 60 / 25) {
        let draws = play
            .advance(
                cast,
                resources,
                &rig.set,
                &world,
                [0., 1.],
                &target,
                f64::from(frame) / 60.,
                &world,
                |_, c| delivered += usize::from(matches!(c, DiabloCue::Hit)),
            )
            .unwrap();
        peak = peak.max(draws.len());
    }
    assert!(peak > 0 && delivered >= 2 * hits);

    assert!(Playback::new(resources).unwrap().active.is_empty());
    println!(
        "BE5 {monster} Nova316 distance={range} hits={hits} explosions={impacts} peak={peak}, {}",
        rig.entity_path
    );
}

/// Reuse the installed Skeleton across all three Inferno selections in the batch.
pub fn inferno317() -> impl FnMut(&Path, &View) {
    let mut receiver = None;
    move |root, selection| {
        let receiver = receiver
            .get_or_insert_with(|| view::curse_target::Receiver::load(root, &wgpu::Limits::default()).unwrap());
        check_inferno(root, selection, receiver);
    }
}

fn check_inferno(root: &Path, selection: &View, receiver: &view::curse_target::Receiver) {
    let monster = &selection.monstats_id;
    let (rig, prepared) = prepared(root, selection);
    let world = view::translate(&rig.world0, rig.stance.map(|v| -v));
    let heading = view::actor_forward(&world).unwrap();
    let placement = receiver.place_for_skill([0.; 3], heading, &world, &prepared).unwrap();
    let origin = [world[12], world[13], world[14]];
    let target = PreviewTarget {
        position_hd: placement.position,
        size: placement.size,
        alive: true,
        hostile: true,
        attackable: true,
    };
    let view::PreparedSkill::Diablo(source) = prepared else {
        panic!("missing 317 renderer")
    };
    let (cast, res) = (&source.cast, &source.resources);
    assert_eq!(
        (cast.clip(), cast.release, cast.plan.range_frames, cast.period),
        ("skill1", 11, 12., 175)
    );
    let cycle = Cycle::prepare(cast, &rig.set, &world, heading, &target).unwrap();
    let Route::BaalInferno(field) = &cast.route else {
        unreachable!()
    };
    assert_eq!(field.source_ticks, (11..=135).step_by(2).collect::<Vec<_>>());
    let flights: Vec<_> = cycle.units.iter().filter(|u| u.program == cast.plan.program).collect();
    let times: Vec<_> = flights.iter().map(|u| (u.delay_s * 25.).round() as u32).collect();
    assert_eq!(times, (11..=135).step_by(4).collect::<Vec<_>>());
    assert!(flights[0].motion.speed_at(0.) < flights[0].motion.speed_at(0.40));
    assert_eq!(
        cycle.units.iter().filter(|u| u.program == field.hand.program).count(),
        1
    );
    assert_eq!(cast.pose(0.), ("skill1", 0.));
    let end = cast.steps[0].clip_s;
    assert_eq!(cast.pose(f64::from(end * 0.9)), ("skill1", end * 0.9));
    assert_eq!(cast.pose(f64::from(end)), ("neutral", 0.));
    for t in [end + cast.neutral_s * 1.5, 4.8, 5.55, 6.] {
        assert_eq!(
            cast.pose(f64::from(t)),
            ("neutral", (t - end).rem_euclid(cast.neutral_s))
        );
    }
    assert_eq!(cast.pose(7.), ("skill1", 0.));
    let hits = field.contacts(origin, &target).unwrap();
    assert!(
        hits.len() >= 2 && hits.windows(2).all(|t| t[1] - t[0] >= 4),
        "{monster} actual placement={placement:?} origin={origin:?} hits={hits:?}"
    );
    for control in [
        PreviewTarget {
            hostile: false,
            ..target
        },
        PreviewTarget { alive: false, ..target },
        PreviewTarget {
            attackable: false,
            ..target
        },
        PreviewTarget {
            position_hd: [0., 0., 170.],
            ..target
        },
    ] {
        assert!(field.contacts(origin, &control).unwrap().is_empty());
    }
    let mut play = Playback::new(res).unwrap();
    let mut peaks = [0, 0];
    let mut delivered = 0;
    for frame in 0..=cast.period * 2 * 60 / 25 {
        let draws = play
            .advance(
                cast,
                res,
                &rig.set,
                &world,
                heading,
                &target,
                f64::from(frame) / 60.,
                &world,
                |_, cue| delivered += usize::from(matches!(cue, DiabloCue::Hit)),
            )
            .unwrap();
        for (peak, key) in peaks.iter_mut().zip([&field.hand.program, &cast.plan.program]) {
            let count = draws
                .iter()
                .filter(|d| play.stream.instances.get(&d.instance).is_some_and(|u| u.key == *key))
                .count();
            *peak = (*peak).max(count);
        }
    }
    assert!(
        peaks.iter().all(|&p| p > 0) && delivered == hits.len() * 2,
        "{monster} peaks={peaks:?} hits={hits:?} delivered={delivered}"
    );

    println!(
        "BE5 {monster} Inferno317 release={} server={} visible={} hits={hits:?} wrist/flight peaks={peaks:?}",
        cast.release,
        field.source_ticks.len(),
        times.len()
    );
}
