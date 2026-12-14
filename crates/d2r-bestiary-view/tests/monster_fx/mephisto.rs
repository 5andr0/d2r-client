//! Prime Poison Nova CPU controls. Cue delivery here stops before the mixer.
use super::*;
use crate::bestiary_view::{PreparedSkill, monster_fx_seam::prepared};
use d2r_ui::bestiary::View;

pub fn poison_nova192(root: &Path, selection: &View) {
    let monster = &selection.monstats_id;
    let (actor, prepared) = prepared(root, selection);
    let PreparedSkill::Mephisto(cast, res, None) = prepared else {
        panic!("missing fresh 192 renderer")
    };
    let world = glam::Mat4::IDENTITY.to_cols_array();
    let target = PreviewTarget {
        position_hd: [1., 0., 9.],
        size: 2,
        alive: true,
        hostile: true,
        attackable: true,
    };
    assert_eq!(
        (
            cast.clip.as_str(),
            cast.launch,
            cast.row.id,
            cast.flight.range_frames,
            cast.hit.range_frames
        ),
        ("attack2", 0.4, 220, 114., 25.)
    );
    for (plan, source) in [
        (&cast.flight, "fx_poison_sparks.particles"),
        (&cast.hit, "fx_poison_smoke_puff.particles"),
    ] {
        assert!(plan.program.ends_with(source), "{}", plan.program);
        assert_eq!(plan.offset, [0., 4., 0.]);
    }
    let nova = cast.nova.as_ref().unwrap();
    let clouds = nova.clouds(&cast.row, [0.; 3], target, 0);
    assert_eq!(clouds.len(), 16);
    assert_eq!(nova.outer_reach(), 10.6875);
    let touches = clouds.iter().filter(|c| c.hit.is_some()).count();
    assert!(touches > 0 && touches < 16);
    let misses = nova.clouds(
        &cast.row,
        [0.; 3],
        PreviewTarget {
            position_hd: [70., 0., -45.],
            ..target
        },
        0,
    );
    for (i, (a, b)) in clouds.iter().zip(&misses).enumerate() {
        assert!(b.hit.is_none());
        assert_eq!(a.ray.start(), [1., 0., 1.]);
        assert_eq!(a.ray.position(&cast.flight, 3.), b.ray.position(&cast.flight, 3.));
        assert_eq!(a.ray.duration(), 4.56);
        let v = a.ray.movement(&cast.flight, 0.).1;
        assert!((v[0].hypot(v[2]) - if i < 8 { 1.171875 } else { 2.34375 }).abs() < 0.002);
        assert_eq!(a.puffs.last().unwrap().0, 114);
    }
    let mut play = Playback::new(&res).unwrap();
    let mut started = std::collections::BTreeSet::new();
    let mut ended = std::collections::BTreeSet::new();
    let mut hit_times = Vec::new();
    let mut drawn = [false; 3];
    let end = 45.;
    let mut t = 0.;
    let mut step = 0;
    loop {
        let (cycle, _) = play.repeat.sample(t, cast.ready_s);
        if cycle == 2 {
            break;
        }
        let pose = actor
            .set
            .pose_matrices(&cast.clip, cast.pose_seconds(play.repeat, t))
            .unwrap();
        let draws = play
            .advance(
                &cast,
                &res,
                &world,
                &pose.skin,
                t,
                target,
                &world,
                |cue| match cue {
                    SkullCue::Launch { cycle, name, .. } => {
                        assert_eq!(name, "object_poison_loop");
                        assert!(started.insert(cycle));
                    }
                    SkullCue::Contact {
                        cycle, receiver_hit, ..
                    } => {
                        assert!(receiver_hit.is_none());
                        assert!(ended.insert(cycle));
                    }
                    SkullCue::ReceiverHit(time) => hit_times.push(time),
                    _ => {}
                },
                |name, _| panic!("unexpected cast sound {name}"),
            )
            .unwrap();
        for d in draws {
            drawn[((d.instance - 1) % 3) as usize] = true;
        }
        assert!(t < end, "{monster} failed to finish two casts within {end}s");
        t = (t + [0.04, 0.087, 0.165][step % 3]).min(end);
        step += 1;
    }
    assert_eq!(hit_times.len(), 2 * touches);
    assert!(hit_times.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(started, ended);
    assert_eq!(started.iter().filter(|id| **id < 1 << 63).count(), 32);
    assert!(started.len() > 64);
    assert_eq!(drawn, [true; 3]);
    assert!(play.hits.is_empty());
    drop(play);
    let fresh = Playback::new(&res).unwrap();
    assert!(fresh.previous.is_none() && fresh.flights.is_empty() && fresh.puffs.is_empty() && fresh.arms.is_none());
    println!(
        "BE5 {monster} PrimePoisonNova192 over two loops: 32 clouds, {} moving puffs, {} non-removing receiver contacts; all travel cues paired, flight/puff/arms={drawn:?}",
        started.len() - 32,
        hit_times.len()
    );
}
