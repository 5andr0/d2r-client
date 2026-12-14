//! Original Frost Nova sources for the three installed monster cast slots.

use d2r_game::missile_collision::MissileRow;
use d2r_game::missile_unit_hit::eval_skill_calc;
use d2r_game::skills::Tsv;
use d2r_render::map_actor::ActorSet;
use d2r_render::map_particles::cast::{Creation, MISSILES_JSON, MISSILES_TXT, MissilePlan, int, tick_distances, missile_unit_plan};
use d2r_render::map_particles::castapi::monfx::ClipEvent;
use d2r_render::map_particles::diablo::{RING_X, ring_dir};
use d2r_render::map_units::UnitMode;

use super::shaman::{CastAction, CastClock, cast_action, cast_flash, hard_kill};
use super::{MONSTATS, Read, SKILLS_TXT, cell, find, installed_skill_clip, json_of, tsv_rows};

#[path = "bestiary_frost_nova_fx.rs"]
pub(in crate::bestiary_view) mod fx;

const SKILL: &str = "Frost Nova";
const ID: u16 = 44;
const MISSILE: &str = "frostnova";
const MODE: &str = "SC";

pub(in crate::bestiary_view) fn slot(monster: &str) -> Option<u8> {
    match monster {
        "summoner" => Some(2),
        "izual" | "uberizual" => Some(1),
        _ => None,
    }
}

pub(in crate::bestiary_view) fn supports(monster: &str, id: u16) -> bool {
    id == ID && slot(monster).is_some()
}

pub(in crate::bestiary_view) struct FrostNovaCast {
    pub slot: u8,
    pub flash: ClipEvent,
    pub flash_joint: usize,
    pub flash_life_s: f32,
    pub launch_s: f32,
    pub duration: f32,
    pub start_sound: String,
    pub row: MissileRow,
    pub ring: MissilePlan,
    pub distances: Vec<f32>,
}

impl FrostNovaCast {
    pub(in crate::bestiary_view) fn load(read: Read<'_>, monster: &str, entity: &str, actor: &ActorSet) -> Result<Self, String> {
        let expected_slot = slot(monster).ok_or_else(|| format!("{monster}: no installed Frost Nova cast slot"))?;
        let monstats = read(MONSTATS)?;
        let monsters = tsv_rows(&monstats);
        let entry = find(&monsters, "Id", monster).ok_or("no installed Frost Nova caster")?;
        let level = int(entry, &format!("Sk{expected_slot}lvl")).ok_or("missing original Frost Nova skill level")?;
        let skills = read(SKILLS_TXT)?;
        let skill_rows = tsv_rows(&skills);
        let source = find(&skill_rows, "*Id", &ID.to_string()).ok_or("no installed Frost Nova row")?;
        if cell(source, "skill") != SKILL || int(source, "srvdofunc") != Some(22)
            || int(source, "cltdofunc") != Some(25) || cell(source, "cltmissilea") != MISSILE
            || ["srvmissilea", "srvmissileb", "srvmissilec"].into_iter().any(|col| cell(source, col) != MISSILE)
        {
            return Err("installed Frost Nova ring source differs".into());
        }
        let start_sound = cell(source, "stsound");
        if start_sound.is_empty() || !cell(source, "stsoundclass").is_empty()
            || !matches!(cell(source, "stsounddelay"), "" | "0") || !cell(source, "dosound").is_empty()
        {
            return Err("installed Frost Nova skill cue needs a different route".into());
        }
        let params = std::array::from_fn(|i| int(source, &format!("Param{}", i + 1)).unwrap_or(0));
        let extra_vel = eval_skill_calc(cell(source, "calc1"), &params, level, &|_| None)
            .map_err(|error| format!("{monster} Frost Nova velocity: {error}"))?;
        let missiles = read(MISSILES_TXT)?;
        let missile_rows = tsv_rows(&missiles);
        let missile = find(&missile_rows, "Missile", MISSILE).ok_or("no installed Frost Nova missile")?;
        if int(missile, "pSrvDoFunc") != Some(1) || int(missile, "VelLev").unwrap_or_default() != 0 {
            return Err("installed Frost Nova flight requires a different source route".into());
        }
        let map = json_of(read, MISSILES_JSON)?;
        let ring = missile_unit_plan(read, &map, missile, u32::from(ID), SKILL, Creation::Ring, extra_vel)?;
        if hard_kill(read, &ring)? || ring.track_transition.is_some() || ring.explosion.is_some() {
            return Err("installed Frost Nova owner lifecycle differs".into());
        }
        let row = MissileRow::find(&Tsv::parse(&missiles), MISSILE).ok_or("no original Frost Nova flight table")?;
        let distances = tick_distances(&ring);
        if row.travel_sound.is_empty() || distances.len() < 2 || distances.len() != row.range as usize + 1 {
            return Err("installed Frost Nova flight has no sound or complete source steps".into());
        }

        let folder = entity.strip_suffix(".json").ok_or("invalid Frost Nova caster entity path")?;
        let hd = folder.rsplit('/').next().ok_or("invalid Frost Nova caster HD directory")?;
        let action = UnitMode::Cast;
        let clip = action.clip();
        if installed_skill_clip(read, entity, ID, MODE)? != clip {
            return Err(format!("{monster}: installed Frost Nova state selects a different cast clip"));
        }
        let timelines = json_of(read, &format!("{folder}/animation/combined.timelines"))?;
        let (flash, flash_joint, flash_life_s) = cast_flash(&timelines, clip, actor)?;
        let duration = actor.duration(clip).map_err(|e| e.to_string())?;
        let clock = if monster == "summoner" { CastClock::ClassicCast } else { CastClock::ClipPhase };
        let (slot, frames, launch_s) = cast_action(read, CastAction { monster, hd, id: ID, mode: MODE, action },
            [&monstats, &skills, &missiles], duration, clock)?;
        if slot != expected_slot || flash.time >= launch_s {
            return Err(format!("{monster}: Frost Nova cast phase differs"));
        }
        println!("906 bestiary prepared {monster} {SKILL} slot={slot} classic={frames:?} launch={launch_s:.6} flash={} bone={} ring rays={}",
            flash.time, flash.bone, RING_X.len());
        Ok(Self { slot, flash, flash_joint, flash_life_s, launch_s, duration,
            start_sound: start_sound.into(), row, ring, distances })
    }

    pub(super) fn directions(&self) -> impl Iterator<Item = [f32; 3]> {
        (0..RING_X.len()).map(ring_dir)
    }


}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::Path, sync::Arc};

    use d2r_particles::pvm::{EffectInstance, EffectProgram, InstanceConfig, runtime::ViewInput};
    use d2r_render::map_particles::diablo::heading_quat;

    use super::*;

    fn original_program(cache: &mut BTreeMap<String, Arc<EffectProgram>>, read: Read<'_>, path: &str) -> Arc<EffectProgram> {
        cache.entry(path.to_owned()).or_insert_with(|| {
            Arc::new(EffectProgram::bind(&read(path).unwrap()).unwrap_or_else(|error| panic!("{path}: {error}")))
        }).clone()
    }

    fn strict_peak(program: Arc<EffectProgram>, missile_frames: Option<(f32, f32)>, mut pose: impl FnMut(&mut EffectInstance, f32)) -> usize {
        let scene = program.reference_stubs == ["view.axisSide_int_SceneCtx"];
        let config = InstanceConfig { missile_frames, ..Default::default() };
        let mut inst = if scene {
            EffectInstance::new_with_source_scene_view(program, config)
        } else {
            EffectInstance::new(program, config)
        }.unwrap_or_else(|error| panic!("{}", error.0));
        assert!(!inst.cfg.allow_reference_stubs);
        let view = ViewInput::probe([10.0, 20.0, -35.0]);
        let mut peak = 0;
        for frame in 0..180 {
            pose(&mut inst, frame as f32 / 60.0);
            let tick = if scene {
                inst.tick_with_source_scene_view(1.0 / 60.0, view)
            } else {
                inst.set_view(view);
                inst.tick_frame(1.0 / 60.0)
            };
            tick.unwrap_or_else(|error| panic!("Frost Nova frame {frame}: {}", error.0));
            peak = peak.max((0..inst.layer_count()).map(|layer| inst.alive(layer)).sum());
        }
        peak
    }

    #[test]
    #[ignore = "requires the original installed Frost Nova monster rigs and tables"]
    fn installed_frost_nova_monster_sources() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        let mut programs = BTreeMap::new();
        for (hd, monsters, slot, bone) in [
            ("summoner", &["summoner"][..], 2, "staff_M_JNT"),
            ("izual", &["izual", "uberizual"][..], 1, "L_weapon_attach"),
        ] {
            let actor = crate::bestiary_view::load_preview_actor(repo, hd, None, None, &wgpu::Limits::default()).unwrap();
            for monster in monsters {
                let cast = FrostNovaCast::load(&read, monster, &actor.entity_path, &actor.set).unwrap();
                assert_eq!((cast.slot, cast.flash.bone.as_str()), (slot, bone));
                assert!(cast.flash_joint < actor.set.pose_matrices("cast", cast.flash.time).unwrap().world.len());
                assert!(cast.flash_life_s > 0.0);
                let expected = if *monster == "summoner" { 8.0 / 25.0 } else { cast.duration * 10.0 / 16.0 };
                assert!((cast.launch_s - expected).abs() < 1.0e-6);
                assert_eq!(cast.start_sound, "sorceress_cast_cold");
                assert_eq!((cast.row.id, cast.row.range, cast.ring.vel, cast.ring.accel), (119, 14, 24, -1000));
                assert_eq!(cast.row.travel_sound, "sorceress_frostnova");
                assert_eq!(cast.ring.offset, [0.0, 1.0, 0.0]);
                assert_eq!(cast.distances.len(), 15);
                assert_eq!(cast.distances.last(), Some(&24.17578125));
                let directions: Vec<_> = cast.directions().collect();
                assert_eq!(directions.len(), 64);
                for (a, b) in directions.iter().zip(directions.iter().cycle().skip(32)) {
                    assert!((a[0] + b[0]).abs() < 1.0e-6 && (a[2] + b[2]).abs() < 1.0e-6);
                }
                let flash = original_program(&mut programs, &read, &cast.flash.program);
                let ring = original_program(&mut programs, &read, &cast.ring.program);
                let flash_peak = strict_peak(flash, None, |inst, age| inst.set_effect_running(age < cast.flash_life_s));
                let mut ring_peaks = [0, usize::MAX];
                for dir in directions {
                    let peak = strict_peak(ring.clone(), Some((cast.ring.range_frames, 25.0)), |inst, age| {
                        let tick = age * 25.0;
                        let last = cast.distances.len() - 1;
                        let at = (tick.floor() as usize).min(last);
                        let from = cast.distances[at];
                        let step = cast.distances[(at + 1).min(last)] - from;
                        let distance = from + step * tick.fract();
                        inst.set_owner_pose(std::array::from_fn(|axis| cast.ring.offset[axis] + dir[axis] * distance), heading_quat(dir));
                        inst.set_owner_velocity(dir.map(|axis| axis * step * 25.0));
                        if at == last && !inst.is_stopped() { inst.stop_effect(); }
                    });
                    ring_peaks[0] = ring_peaks[0].max(peak);
                    ring_peaks[1] = ring_peaks[1].min(peak);
                }
                assert!(flash_peak > 0 && ring_peaks[1] > 0);
                println!("BE5 {monster} strict original Frost Nova flash peak={flash_peak} 64-ray particle peaks max/min={ring_peaks:?}");
            }
        }
    }
}
