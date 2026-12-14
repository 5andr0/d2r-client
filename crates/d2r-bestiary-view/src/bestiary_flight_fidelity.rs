//! Controlled original projectile comparison for the two monster flights and Fire Ball.

use std::{path::Path, sync::Arc};

use glam::{Mat4, Quat, Vec3};
use d2r_particles::pvm::{EffectInstance, InstanceConfig, runtime::ViewInput, set::root_word_policy};
use d2r_render::map_particles::{ParticleFrame,
    cast::{MISSILES_JSON, MISSILES_TXT, Creation, missile_instance_config, new_instance, missile_unit_plan},
    diablo::{CLASSIC_HZ, heading_quat}, live_skull::enabled};

use super::{json_of, tsv_rows, find, effect_preview::{DT, Live, Program, Sim}};

fn words<const N: usize>(frame: &ParticleFrame, first: usize) -> [f32; N] {
    std::array::from_fn(|i| {
        let at = (first + i) * 4;
        f32::from_le_bytes(frame.sample[at..at + 4].try_into().unwrap())
    })
}

#[test]
#[ignore = "requires the three original installed flight programs and translated packet cache"]
fn installed_retail_projectile_axes_and_material_comparison() {
    let game = d2r_assets::gamefiles::require();
    let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
    let repo = std::env::var_os("D2R_ROOT").unwrap();
    let repo = Path::new(&repo);
    let row_bytes = read(MISSILES_TXT).unwrap();
    let rows = tsv_rows(&row_bytes);
    let map = json_of(&read, MISSILES_JSON).unwrap();
    for (skill, name, missile) in [(160, "ShamanFire", "shafire1"), (345, "SuccubusBolt", "succubusmiss"),
        (47, "Fire Ball", "fireball"), (55, "Glacial Spike", "glacialspike")]
    {
        let row = find(&rows, "Missile", missile).unwrap();
        let plan = missile_unit_plan(&read, &map, row, skill, name, Creation::Single, 0).unwrap();
        let key = if skill == 160 { "bestiary-shaman" } else { "bestiary-fidelity" };
        let pack = Program::load_in(repo, key, name, "flight", &plan.program, Sim::native_missile(&plan)).unwrap();
        let sequence = 7;
        let native = missile_instance_config(root_word_policy(&plan.program, sequence), sequence, plan.range_frames);
        let same_seed_reference = InstanceConfig { native_axes: false, ..native.clone() };
        let legacy = InstanceConfig { missile_frames: (skill != 160).then_some((plan.range_frames, CLASSIC_HZ)), ..Default::default() };
        let view = Mat4::look_at_rh(Vec3::new(12.0, 19.0, 27.0), Vec3::Y * 5.0, Vec3::Y).to_cols_array();
        for (profile, config) in [("old-preview", legacy), ("same-seed-reference-axes", same_seed_reference), ("gameplay", native)] {
            for heading in [Vec3::Z, Vec3::X, -Vec3::Z] {
                let rotation = heading_quat(heading.to_array());
                let mut inst = if config.native_axes {
                    new_instance(Arc::clone(&pack.effect.program), config.clone()).unwrap()
                } else {
                    EffectInstance::new(Arc::clone(&pack.effect.program), config.clone()).unwrap()
                };
                let mut preview = Live::new_native(&pack, 0.0, sequence).unwrap();
                assert!(!inst.cfg.allow_reference_stubs && !preview.inst.cfg.allow_reference_stubs);
                let mut witnessed_plane = false;
                let mut witnessed_mesh = false;
                for frame in 0..=30 {
                    let age = frame as f32 / 60.0;
                    let step = |instance: &mut EffectInstance| {
                        instance.set_view(ViewInput { view });
                        instance.set_owner_pose((Vec3::from_array(plan.offset) + heading * plan.speed_world_per_s * age).to_array(), rotation);
                        instance.set_owner_velocity((heading * plan.speed_world_per_s).to_array());
                        instance.tick_frame(DT).unwrap();
                    };
                    step(&mut inst);
                    if config.native_axes {
                        step(&mut preview.inst);
                        pack.verify_capacity(&preview.inst).unwrap();
                    }
                    if ![2, 10, 20, 30].contains(&frame) { continue; }
                    let records = pack.effect.frames(&inst).unwrap();
                    if config.native_axes {
                        for (gameplay, bestiary) in records.iter().zip(pack.effect.frames(&preview.inst).unwrap()) {
                            assert_eq!(gameplay.sample, bestiary.sample);
                            assert_eq!(gameplay.side, bestiary.side);
                        }
                    }
                    let mut layers = std::collections::BTreeSet::new();
                    for (i, sample) in records.iter().enumerate() {
                        let src = &pack.effect.configs[i];
                        if !enabled(sample) || !layers.insert(src.layer) { continue }
                        let pos = words::<3>(sample, 0);
                        let scale = words::<3>(sample, 4);
                        let q = words::<4>(sample, 8);
                        let axes = q.iter().all(|v| v.is_finite()).then(|| {
                            let q = Quat::from_array(q);
                            [q * Vec3::X, q * Vec3::Y, q * Vec3::Z].map(|a| a.to_array())
                        });
                        let plane = sample.side.get("source-plane5.d12").map(|data| {
                            std::array::from_fn::<_, 7, _>(|i| f32::from_le_bytes(data[i*4..i*4+4].try_into().unwrap()))
                        });
                        let plane_layer = match skill { 160 | 55 => 6, 345 => 1, _ => 2 };
                        if frame == 10 && src.layer == plane_layer {
                            let a = plane.unwrap();
                            let axis = Vec3::new(a[0], a[1], a[2]);
                            let reference = if config.native_axes { -heading } else { Vec3::Y };
                            let expected = if skill == 55 { -reference } else { reference };
                            assert!(axis.distance(expected) < 1.0e-5, "{missile} {profile} {heading:?} {axis:?}");
                            witnessed_plane = true;
                        }
                        if frame == 10 && skill == 345 && src.layer == 3 {
                            let axis = Vec3::from_array(axes.unwrap()[1]);
                            let expected = if config.native_axes { -heading } else { Vec3::Y };
                            assert!(axis.distance(expected) < 1.0e-5, "{missile} {profile} {heading:?} {axis:?}");
                            witnessed_mesh = true;
                        }
                        println!("FIDELITY {missile} profile={profile} heading={heading:?} frame={frame} layer={} i={i} pos={pos:?} scale={scale:?} axes={axes:?} plane={plane:?}", src.layer);
                    }
                }
                assert!(witnessed_plane && (skill != 345 || witnessed_mesh));
            }
        }
    }
}
