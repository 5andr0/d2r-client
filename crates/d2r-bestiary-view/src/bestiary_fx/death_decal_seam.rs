//! Exercise the view's dedicated Death receiver without creating a graphics device.
use super::super::super::{camera, load_for};
use super::super::Package;
use super::{activity, death};
use d2r_render::{map_particle_decals as pd, terrain_decals::FrameDecals};
use glam::{Mat4, Vec3};
use std::{collections::BTreeSet, path::Path};

#[derive(Debug)]
pub struct Run {
    pub key: String,
    pub before: String,
    pub first: f64,
    pub state: Option<i32>,
    pub layers: Vec<usize>,
    pub live: BTreeSet<usize>,
    pub counts: Vec<usize>,
}

pub fn records(root: &Path, id: &str) -> Result<Run, String> {
    let row = (id == d2r_bestiary::page::SUICIDE_MINION_HD).then_some(id);
    let mut unit = load_for(root, id, row, None, None, &wgpu::Limits::default())?;
    let timeline = unit.timeline.as_ref().map_err(|(a, b)| format!("{a}: {b}"))?;
    let spec = death::for_timeline(&timeline.reference).ok_or("missing Death receiver")?;
    assert_eq!(spec.actor, id);
    assert_eq!(activity(&timeline.reference), Some(("DT", "death")));
    let key = spec.key;
    assert!(super::projected(key));
    let events: Vec<_> = timeline.death_events().iter().filter(|e| spec.accepts(e)).collect();
    assert_eq!(events.len(), 1);
    let e = events[0];
    assert!(timeline.placements(id, "cinematic/DT", "death").iter().all(|p| p.program != key));
    assert!(timeline.placements(id, "NU", "neutral").iter().all(|p| p.program != key));
    let reject = |change: fn(&mut d2r_render::map_particles::castapi::diabclip::ClipFx)| {
        let mut other = e.clone();
        change(&mut other);
        assert!(!spec.accepts(&other), "{other:?}");
    };
    reject(|v| v.clip = "dead".into());
    reject(|v| v.program.push_str(".other"));
    reject(|v| v.bone.push_str("_other"));
    reject(|v| v.orientation_bone.push_str("_other"));
    reject(|v| {
        if v.unported == ["attachToEntity false"] { v.unported.clear(); }
        else { v.unported.push("attachToEntity false".into()); }
    });
    reject(|v| v.rotation_offset[2] = 90.);
    reject(|v| v.translation_offset[0] += 1.);
    reject(|v| v.time = -1.);
    reject(|v| v.time = f32::NAN);
    reject(|v| v.duration = 0.1);
    reject(|v| v.hard_kill = true);

    let generic = Package { program: key, context: None, context_override: false, authored: true, timed: true };
    let before = generic.bind_direct(&root.join(".local/extracted")).err().ok_or("geometry now present")?;
    let decals = &mut unit.fallen_decals;
    assert_eq!(decals.entries.len(), 1);
    let source = decals.entries[0].0.clone();
    assert_eq!(source.key, key);
    assert_eq!(source.first, f64::from(e.time));
    let duration = f64::from(unit.set.duration("death").map_err(|err| err.to_string())?);
    assert_eq!(source.duration, duration);
    let ticks = ((duration - source.first) * 60.).ceil() as usize;
    if e.unported == ["attachToEntity false"] {
        assert_eq!(source.sockets, [Mat4::IDENTITY.to_cols_array()]);
    } else {
        use d2r_render::map_particles::castapi::spawn_offset::{Orient, spawn_matrix};
        let index = unit.set.bone_index(&e.bone).ok_or("missing attached bone")?;
        let birth = unit.set.pose_matrices("death", e.time).map_err(|err| err.to_string())?;
        let orient = if e.orientation_bone.is_empty() { None } else {
            let at = unit.set.bone_index(&e.orientation_bone).ok_or("missing orientation bone")?;
            Some(Orient { attach: Some(&birth.world[index]), orient: &birth.world[at] })
        };
        let local = spawn_matrix(&Mat4::IDENTITY.to_cols_array(), orient, e.translation_offset, e.rotation_offset);
        assert_eq!(source.sockets.len(), ((duration - source.first) * 60.).floor() as usize + 1);
        for i in [0, ticks / 2, ticks - 1] {
            let t = ((source.first + i as f64 / 60.) as f32).min((duration as f32).next_down());
            let pose = unit.set.pose_matrices("death", t).map_err(|err| err.to_string())?;
            let expected = d2r_animation::multiply(&local, &pose.world[index]);
            assert!(Mat4::from_cols_array(&source.sockets[i]).abs_diff_eq(Mat4::from_cols_array(&expected), 1e-4));
        }
    }

    let bounds = unit.clouds.get("death").ok_or("missing Death clip")?;
    let (view, _, _) = camera(&bounds.envelope, unit.stance.map(|v| -v), 1., 16. / 9.);
    let world = (Mat4::from_translation(-Vec3::from_array(unit.stance)) * Mat4::from_cols_array(&unit.world0)).to_cols_array();
    let renderers = pd::decal_renderers(&source.program, &source.plans)?;
    assert!(renderers.iter().all(|r| r.renderer == 0));
    let layers = renderers.iter().map(|r| r.layer).collect();
    let mut packed = FrameDecals::default();
    let mut result = Run { key: key.into(), before, first: source.first, state: source.monster_state,
        layers, live: BTreeSet::new(), counts: Vec::new() };
    assert!(decals.frames(Some(((1, 0), source.first - 0.001)), &world, &view)?.is_empty());
    for replay in [(1, 0), (1, 1), (2, 0)] {
        let mut counts = Vec::new();
        let mut live = BTreeSet::new();
        for tick in 0..ticks {
            let seconds = if tick == 0 { source.first } else { (source.first + (tick as f64 + 0.5) / 60.).min(duration) };
            let frames = decals.frames(Some((replay, seconds)), &world, &view)?;
            assert_eq!(frames.len(), 1);
            let f = &frames[0];
            assert_eq!(f.instance.frame, tick as u64 + 1);
            let samples = pd::decal_samples(f.instance, &source.plans, &renderers);
            live.extend(samples.iter().map(|s| s.layer));
            packed.begin();
            assert_eq!(packed.add(key, &renderers, &samples, &f.world, &view), samples.len());
            assert_eq!(packed.withheld, 0);
            assert_eq!(packed.records().len(), samples.len());
            counts.push(packed.records().len());
        }
        if replay == (1, 0) {
            result.live = live;
            result.counts = counts;
        } else {
            assert_eq!(live, result.live);
            assert_eq!(counts, result.counts);
        }
    }
    assert!(decals.frames(None, &world, &view)?.is_empty());
    assert_eq!(decals.frames(Some(((3, 0), source.first)), &world, &view)?[0].instance.frame, 1);
    assert!(decals.frames(Some(((3, 0), duration + 0.001)), &world, &view)?.is_empty());
    Ok(result)
}
