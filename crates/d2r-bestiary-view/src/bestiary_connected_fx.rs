use super::{ActorSet, EffectInstance, M4, Mat4, Placement, Vec3, ViewInput, mat};
use d2r_render::map_particles::castapi::diabclip::{NATIVE_FLOAT3, TARGET_BONE_ATTR};
use d2r_render::map_particles::diablo::heading_quat;

/// Actor-space origins at the VM's 60 Hz tick times, starting exactly at the
/// event. A late render frame can advance both sockets through the missed poses.
pub(super) struct SocketTrack {
    samples: Vec<[Vec3; 2]>,
    /// First zero-based VM tick at or after a soft timeout.
    stop_tick: Option<u64>,
}

impl SocketTrack {
    pub(super) fn sample(actor: &ActorSet, clip: &str, event: &Placement, source: usize, target: &str) -> Result<Self, String> {
        let target = actor.bone_names().iter().position(|name| name.eq_ignore_ascii_case(target))
            .ok_or_else(|| format!("unbound target socket {target}"))?;
        let duration = f64::from(actor.duration(clip).map_err(|e| e.to_string())?);
        let end = event.end.ok_or("missing connected event timeout")?;
        if event.time >= duration || end <= event.time { return Err("connected event outside the clip".into()); }
        let ticks = if event.hard_kill {
            ((end.min(duration) - event.time) * 60.).ceil() as usize
        } else {
            // The clip can be scrubbed directly to its endpoint while born particles are still alive.
            ((duration - event.time) * 60.).floor() as usize + 1
        };
        let mut samples = Vec::with_capacity(ticks);
        for tick in 0..ticks {
            let time = (event.time + tick as f64 / 60.) as f32;
            let pose = actor.pose_matrices(clip, time).map_err(|e| e.to_string())?;
            let pair = [source, target].map(|index| Mat4::from_cols_array(&pose.world[index]).w_axis.truncate());
            if !pair.iter().all(|v| v.is_finite()) { return Err("nonfinite connected socket pose".into()); }
            samples.push(pair);
        }
        let stop_tick = (!event.hard_kill).then(|| ((end - event.time) * 60.).ceil() as u64);
        Ok(Self { samples, stop_tick })
    }

    pub(super) fn check_binding(&self, inst: &EffectInstance) -> Result<(), String> {
        match inst.host_attribute_type(TARGET_BONE_ATTR) {
            Some(NATIVE_FLOAT3) => Ok(()),
            other => Err(format!("connected program needs float3 {TARGET_BONE_ATTR}, found {other:?}")),
        }
    }

    /// The cast route uses world space relative to the source socket at birth.
    /// Apply the same basis to both endpoints, the VM camera, draws and lights.
    pub(super) fn advance(&self, inst: &mut EffectInstance, world: &M4, view: &M4, due: u64) -> Result<M4, String> {
        let world = Mat4::from_cols_array(world);
        let origin = self.samples[0][0];
        let emitter = Mat4::from_translation(world.transform_point3(origin)).to_cols_array();
        inst.set_view(ViewInput { view: mat(&emitter, view) });
        let facing = heading_quat(world.z_axis.truncate().to_array());
        while inst.frame < due {
            if self.stop_tick == Some(inst.frame) {
                inst.stop_effect();
            }
            let pair = self.samples.get(inst.frame as usize).ok_or("connected effect advanced beyond its authored interval")?;
            let [owner, target] = pair.map(|p| world.transform_vector3(p - origin).to_array());
            inst.set_owner_pose(owner, facing);
            inst.set_host_float3(TARGET_BONE_ATTR, target, NATIVE_FLOAT3).map_err(|e| e.0)?;
            inst.tick_frame(1. / 60.).map_err(|e| e.0)?;
        }
        Ok(emitter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{PreparedEffects, enabled, timed_fx::FINGER_ATTACK};
    use super::super::super::{load_for, supported_skill};
    use d2r_ui::bestiary::{Bestiary, SelectedSkill};
    use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

    #[test]
    #[ignore = "reads installed Duriel timeline, poses and particle program"]
    fn installed_duriel_death_timed_effects() {
        use super::super::{capture, liquid::LiquidFrame, timed_fx::DURIEL_GUSH};
        let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let game = d2r_assets::gamefiles::require();
        let bytes = game.read(DURIEL_GUSH).unwrap();
        assert!(game.holds_bytes(DURIEL_GUSH, &bytes));
        assert!(!bytes.is_empty());
        let mut ui = Bestiary::default();
        ui.set_preview_skill_filter(supported_skill);
        ui.wait_loaded().unwrap();
        for id in ["duriel", "uberduriel"] {
            assert!(ui.select_by_name(id) && ui.pick_anim("DT"), "{id}");
            assert!(ui.pick_anim("NU") && ui.pick_anim("DT"), "{id} replay");
        }
        let unit = load_for(&root, "duriel", None, None, None, &wgpu::Limits::default()).unwrap();
        let timeline = unit.timeline.as_ref().unwrap();
        assert!(timeline.placements("duriel", "cpu/NU", "neutral").iter().all(|e| e.program != DURIEL_GUSH));
        assert!(unit.effects.as_ref().into_iter().flat_map(|fx| fx.names()).all(|p| !p.eq_ignore_ascii_case(DURIEL_GUSH)));
        let mut events: Vec<_> = timeline.placements("duriel", "cpu/DT", "death").into_iter()
            .filter(|e| e.program == DURIEL_GUSH).collect();
        let rows = [
            ("smintestine_05", "R_lintestine_b_04", 0.233333379_f32, 0.5_f32),
            ("smintestine_06", "legC_main_02_R_JNT", 0.100000016, 0.5333334),
            ("smintestine_01", "L_lintestine_a_03", 0.200000033, 0.4),
            ("smintestine_02", "L_lintestine_c_leaf_inner", 0.300000042, 0.45),
            ("smintestine_03", "L_lintestine_e_leaf_inner_01", 0.50000006, 0.33),
            ("smintestine_04", "R_lintestine_c_02", 0.366666734, 0.4),
        ];
        assert_eq!(events.len(), rows.len());
        let mut bad_source = events[0].clone();
        bad_source.bone = "missing-source".into();
        let mut bad_target = events[1].clone();
        bad_target.connection.as_mut().unwrap().target = "missing-target".into();
        events.extend([bad_source, bad_target]);
        let prepared = PreparedEffects::timed(&root, &unit.set, "duriel", "cpu/DT", &events, &Default::default());
        assert!(!prepared.is_empty() && prepared.sources.is_empty() && prepared.catalogue.effects.is_empty());
        let bank = prepared.liquid.as_ref().unwrap();
        assert_eq!(bank.events.len(), rows.len());
        let material = bank.material.sources.as_ref().unwrap().full_resolution_material(3).unwrap();
        let (packet_view, projection, _) = super::super::super::camera(
            &unit.clouds["death"].envelope, unit.stance.map(|v| -v), 1., 16. / 9.);
        let program = &bank.material.program;
        let plans = capture::plan(program).unwrap();
        assert!(program.unresolved_functions.is_empty());
        assert_eq!(program.layers.iter().map(|l| l.renderers.len()).collect::<Vec<_>>(), [0, 0, 1]);
        assert_eq!(plans[2].inputs.len(), 16);
        let duration = f64::from(unit.set.duration("death").unwrap());
        let world = Mat4::from_translation(-Vec3::from_array(unit.stance)) * Mat4::from_cols_array(&unit.world0);
        let view = Mat4::IDENTITY.to_cols_array();
        println!("DT clip_duration={duration}");
        for (i, (liquid, (source, target, start, interval))) in bank.events.iter().zip(rows).enumerate() {
            let event = &liquid.schedule;
            assert_eq!((event.program.as_str(), event.bone.as_str(), event.time), (DURIEL_GUSH, source, f64::from(start)));
            assert_eq!(event.connection.as_ref().map(|c| (c.clip.as_str(), c.target.as_str())), Some(("death", target)));
            let end = event.end.unwrap();
            assert!(!event.hard_kill && !event.expired(end));
            assert_eq!(end, event.time + f64::from(interval));
            assert_eq!(event.due(event.time.next_down()), None);
            let bones = unit.set.bone_names();
            let source_idx = bones.iter().position(|n| n.eq_ignore_ascii_case(source)).unwrap();
            let target_idx = bones.iter().position(|n| n.eq_ignore_ascii_case(target)).unwrap();
            let track = &liquid.sockets;
            let origin = Mat4::from_cols_array(&unit.set.pose_matrices("death", start).unwrap().world[source_idx]).w_axis.truncate();
            let new_instance = || bank.material.instance().unwrap();
            let mut inst = new_instance();
            track.check_binding(&inst).unwrap();
            let mut reference = new_instance();
            let mut late = new_instance();
            let mut peak = 0;
            let mut spans = [0.0_f32; 2];
            let mut first = [Vec3::ZERO; 2];
            let mut survivors = BTreeSet::new();
            let mut tail_ticks = 0;
            let mut packet = LiquidFrame::default();
            let mut at_timeout = None;
            let mut enabled = Vec::new();
            for tick in 0..event.due(duration).unwrap() {
                let at = event.time + tick as f64 / 60.;
                let pose = unit.set.pose_matrices("death", at as f32).unwrap();
                let pair = [source_idx, target_idx].map(|j|
                    world.transform_point3(Mat4::from_cols_array(&pose.world[j]).w_axis.truncate()));
                if tick == 0 { first = pair; }
                let display_time = (at + 0.5 / 60.).min(duration);
                packet.sample(&bank.material, liquid, &mut inst, display_time, &world.to_cols_array(), &view).unwrap();
                let quads: usize = super::super::liquid::packets(&packet.rows, &packet.world, &packet_view, &projection, &material)
                    .map(|encoded| {
                        let payload = encoded.unwrap();
                        let count = payload.material[32] as usize;
                        assert_eq!(payload.vertices.len(), count * 4);
                        count
                    }).sum();
                assert_eq!(quads, packet.rows.len(), "placement {i} tick {tick}");
                let emitter = packet.world;
                assert!(Mat4::from_cols_array(&emitter).w_axis.truncate().abs_diff_eq(first[0], 1e-5));
                for j in 0..2 { spans[j] = spans[j].max(first[j].distance(pair[j])); }
                if at >= end { reference.stop_effect(); }
                reference.set_view(ViewInput { view: mat(&emitter, &view) });
                // Use the model-space difference before the actor's linear transform to retain f32 rounding.
                let direct = [source_idx, target_idx].map(|j| world.transform_vector3(
                    Mat4::from_cols_array(&pose.world[j]).w_axis.truncate() - origin));
                assert!(direct[0].abs_diff_eq(pair[0] - first[0], 1e-4) && direct[1].abs_diff_eq(pair[1] - first[0], 1e-4));
                reference.set_owner_pose(direct[0].to_array(), heading_quat(world.z_axis.truncate().to_array()));
                reference.set_host_float3(TARGET_BONE_ATTR, direct[1].to_array(), NATIVE_FLOAT3).unwrap();
                reference.tick_frame(1. / 60.).unwrap();
                let frame = inst.frame_json(&plans, tick + 1, usize::MAX);
                assert_eq!(frame, reference.frame_json(&plans, tick + 1, usize::MAX));
                let expected: serde_json::Value = serde_json::from_str(&frame).unwrap();
                let mut rows = packet.rows.iter();
                for particle in expected["layers"][2]["particles"].as_array().unwrap() {
                    let inputs = particle["inputs"].as_array().unwrap();
                    let input = |semantic: u64| -> [u32; 4] {
                        let field = inputs.iter().find(|v| v["semantic"] == semantic).unwrap();
                        serde_json::from_value(field["words"].clone()).unwrap()
                    };
                    if input(2)[0] == 0 { continue; }
                    let row = rows.next().unwrap();
                    for (semantic, vec) in [(0, row.position), (4, row.axis0), (109, row.center_color), (110, row.edge_color)] {
                        assert_eq!(vec.map(f32::to_bits), input(semantic)[..3]);
                    }
                    assert_eq!(row.base_uv_scale_and_offset.map(f32::to_bits), input(100));
                    for (semantic, value) in [(1, row.size), (101, row.speckle_intensity), (102, row.normal_intensity),
                        (103, row.alpha_threshold), (104, row.liquid_hardness), (105, row.roughness),
                        (106, row.cubemap_intensity), (107, row.edge_hardness), (108, row.edge_control)] {
                        assert_eq!(value.to_bits(), input(semantic)[0]);
                    }
                }
                assert!(rows.next().is_none());
                enabled.push(packet.rows.len());
                assert_eq!(inst.is_stopped(), at >= end);
                if at >= end {
                    let born = inst.spawned_totals[2];
                    assert_eq!(*at_timeout.get_or_insert(born), born, "liquid birth after stop");
                }
                let ids: BTreeSet<_> = inst.pools[2].particles.iter().filter(|p| !p.is_dead()).map(|p| p.self_id).collect();
                if at < end { survivors = ids.clone(); }
                else if !ids.is_disjoint(&survivors) { tail_ticks += 1; }
                peak = peak.max(ids.len());
            }
            let due = event.due(duration).unwrap();
            track.advance(&mut late, &world.to_cols_array(), &view, due).unwrap();
            assert_eq!(late.frame_json(&plans, due, usize::MAX), inst.frame_json(&plans, due, usize::MAX));
            // Diagnostic negative control on the replay instance only. A live particle
            // whose renderer enable is cleared must disappear without reordering its siblings.
            let enable = usize::from(plans[2].inputs.iter().find(|p| p.semantic == 2).unwrap().slot.unwrap());
            let pool = &mut late.pools[2];
            let first_live = pool.particles.iter().position(|p| !p.is_dead()).unwrap();
            pool.ext[first_live * pool.ext_count + enable].l[0] = 0;
            let mut masked = LiquidFrame::default();
            masked.sample(&bank.material, liquid, &mut late, duration, &world.to_cols_array(), &view).unwrap();
            assert_eq!(masked.rows, packet.rows[1..]);
            assert_eq!(peak, [20, 22, 17, 18, 14, 17][i]);
            assert!(tail_ticks > 0 && inst.alive(2) == peak);
            // Independent tail control after the preview would start a fresh clip cycle.
            // Hold the final pose and let the original particle lifetime code retire the layer.
            for _ in 0..3600 {
                if inst.alive(2) == 0 { break; }
                inst.tick_frame(1. / 60.).unwrap();
            }
            println!("DT use={} first={first:?} span={spans:?} stop_tick={:?} peak={peak} tail_ticks_to_clip_end={tail_ticks} final_control_tick={} final_live={} drained={}",
                276 + i, track.stop_tick, inst.frame, inst.alive(2), inst.stopped_and_drained());
            println!("DT enabled use={} counts={enabled:?}", 276 + i);
            assert!(spans.iter().all(|span| *span > 0.));
            assert!(inst.stopped_and_drained());
            assert_eq!(inst.frame, [150, 153, 146, 147, 141, 146][i]);
        }
    }

    #[test]
    #[ignore = "reads installed Finger Mage animation, skeleton, program and original shader packages"]
    fn installed_finger_mage_timed_effects() {
        let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let game = d2r_assets::gamefiles::require();
        let bytes = game.read(FINGER_ATTACK).unwrap();
        assert!(game.holds_bytes(FINGER_ATTACK, &bytes));
        let program = d2r_particles::pvm::EffectProgram::bind(&bytes).unwrap();
        assert!(program.unresolved_functions.is_empty(), "{FINGER_ATTACK} has unresolved callbacks");
        let mut ui = Bestiary::default();
        ui.set_preview_skill_filter(supported_skill);
        ui.wait_loaded().unwrap();
        for row in ["fingermage1", "fingermage2", "fingermage3", "fingermage4", "fingermage5", "Grand Vizier of Chaos"] {
            assert!(ui.select_by_name(row) && ui.pick_anim("A1"), "{row}");
            assert!(!ui.pick_skill(1), "{row}: unexpected dedicated route");
            assert!(ui.pick_anim("S1") && ui.pick_anim("A1"), "{row}: replay via action change");
            assert!(!supported_skill("fingermage1", SelectedSkill { skill_id: 196, monstats_slot: 1 }));
        }
        let unit = load_for(&root, "fingermage1", None, None, None, &wgpu::Limits::default()).unwrap();
        let timeline = unit.timeline.as_ref().unwrap();
        assert!(timeline.placements("fingermage1", "cpu/S1", "skill1").iter().all(|e| e.program != FINGER_ATTACK));
        assert!(unit.effects.as_ref().into_iter().flat_map(|fx| fx.names()).all(|p| !p.eq_ignore_ascii_case(FINGER_ATTACK)));
        let mut events = timeline.placements("fingermage1", "cpu/A1", "attack1");
        let rows = [
            ("L_upperSideFinger_Wrist_END", "L_upper_target", 0.13333334_f32),
            ("L_midSideFinger_Wrist_END", "L_mid_target", 0.3),
            ("L_lowerSideFinger_Wrist_END", "L_low_target", 0.4666667),
            ("R_upperSideFinger_Wrist_END", "R_upper_target", 0.200000018),
            ("R_midSideFinger_Wrist_END", "R_mid_target", 0.400000036),
            ("R_lowerSideFinger_Wrist_END", "R_low_target", 0.6),
        ];
        assert_eq!(events.len(), rows.len());
        for (e, (source, target, time)) in events.iter().zip(rows) {
            assert_eq!((&*e.program, &*e.bone, e.time), (FINGER_ATTACK, source, f64::from(time)));
            assert_eq!(e.connection.as_ref().map(|c| (c.clip.as_str(),c.target.as_str())), Some(("attack1",target)));
            let end = e.end.unwrap();
            assert_eq!(end - e.time, f64::from(0.1_f32));
            assert!(e.hard_kill && e.expired(end));
            assert_eq!((e.due(e.time.next_down()), e.due(e.time), e.due(end)), (None, Some(1), None));
        }
        let mut bad_source = events[0].clone();
        bad_source.bone = "missing-source".into();
        let mut bad_target = events[1].clone();
        bad_target.connection.as_mut().unwrap().target = "missing-target".into();
        events.extend([bad_source, bad_target]);
        let effects = PreparedEffects::timed(&root, &unit.set, "fingermage1", "cpu/A1", &events, &Default::default());
        assert_eq!((effects.sources.len(), effects.catalogue.effects.len()), (6, 1));
        let world = Mat4::from_rotation_translation(glam::Quat::from_rotation_y(0.9), Vec3::new(19., 3., -7.));
        let view = Mat4::IDENTITY.to_cols_array();
        for (index, (effect, (source, target, time))) in effects.sources.iter().zip(rows).enumerate() {
            assert!(Arc::ptr_eq(&effects.sources[0].source, &effect.source));
            let placement = effect.schedule.as_ref().unwrap();
            assert_eq!(placement.bone, source);
            let track = effect.connected.as_ref().unwrap();
            let mut inst = effect.instance(Some(2)).unwrap();
            let mut reference = effect.instance(Some(2)).unwrap();
            let mut replay = effect.instance(Some(2)).unwrap();
            let owner_bone = unit.set.bone_index(source).unwrap();
            let target_bone = unit.set.bone_index(target).unwrap();
            let origin = Mat4::from_cols_array(&unit.set.pose_matrices("attack1", time).unwrap().world[owner_bone]).w_axis.truncate();
            let limit = placement.due(placement.end.unwrap().next_down()).unwrap();
            let mut live = BTreeSet::new();
            let mut lit = false;
            for tick in 0..limit {
                let pose = unit.set.pose_matrices("attack1", (placement.time + tick as f64 / 60.) as f32).unwrap();
                let expected = [owner_bone, target_bone].map(|i| world.transform_vector3(Mat4::from_cols_array(&pose.world[i]).w_axis.truncate() - origin));
                assert!(expected[0].distance(expected[1]) > 0.);
                let emitter = track.advance(&mut inst, &world.to_cols_array(), &view, tick + 1).unwrap();
                assert!(Mat4::from_cols_array(&emitter).w_axis.truncate().abs_diff_eq(world.transform_point3(origin), 1e-5));
                reference.set_view(ViewInput { view: mat(&emitter, &view) });
                reference.set_owner_pose(expected[0].to_array(), heading_quat(world.z_axis.truncate().to_array()));
                reference.set_host_float3(TARGET_BONE_ATTR, expected[1].to_array(), NATIVE_FLOAT3).unwrap();
                reference.tick_frame(1. / 60.).unwrap();
                let frames = effect.source.frames(&inst).unwrap();
                for layer in [1, 3, 10, 15, 17] {
                    let particles: Vec<_> = inst.pools[layer].particles.iter().filter(|p| !p.is_dead()).collect();
                    let needed = if layer == 3 {
                        let parents: BTreeSet<_> = particles.iter().map(|p| p.parent_self_id).collect();
                        particles.len() - parents.len()
                    } else { particles.len() };
                    let slots = effect.source.configs.iter().filter(|c| c.layer == layer).count();
                    assert!(needed <= slots, "{source}/{layer} tick {tick}: {needed} live slots exceed {slots} packaged");
                }
                lit |= super::super::light_samples(&inst, &effect.source.plans, &effect.lights, &emitter)
                    .iter().any(|sample| sample.record().is_some());
                for ((f, other), c) in frames.iter().zip(effect.source.frames(&reference).unwrap()).zip(&effect.source.configs) {
                    assert_eq!((&f.sample, &f.side), (&other.sample, &other.side));
                    if enabled(f) { live.insert(c.layer); }
                }
            }
            track.advance(&mut replay, &world.to_cols_array(), &view, limit).unwrap();
            let samples = |inst: &EffectInstance| effect.source.frames(inst).unwrap().into_iter().map(|f| (f.sample, f.side)).collect::<Vec<_>>();
            assert_eq!(samples(&inst), samples(&replay), "{source}: batched replay");
            assert_eq!(live, BTreeSet::from([1, 3, 10, 15, 17]));
            assert!(lit, "{source}: no admissible original light in the event window");
            assert_eq!(effect.lights.len(), 1);
            println!("A1 use={} socket={source}->{target} seconds={time:.9} ticks={limit} live_layers={live:?} slots={} lights={}",
                293 + index, effect.source.configs.len(), effect.lights.len());
        }
    }
}
