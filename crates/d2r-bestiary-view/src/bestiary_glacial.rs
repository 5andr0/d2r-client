//! The installed Glacial Spike missile as cast by the Summoner and the ice Shaman.

use d2r_game::{missile_collision::{HitResult, MissileRow}, skills::Tsv};
use d2r_render::map_actor::ActorSet;
use d2r_render::map_monster_missile::{SkillRoute, Tables, plan_key, skill_route};
use d2r_render::map_particles::cast::{Creation, MISSILES_JSON, MISSILES_TXT, MissilePlan, json_of, missile_unit_plan};
use d2r_render::map_particles::castapi::monfx::{ClipEvent, end_subs, impact_plan};
use d2r_render::map_units::UnitMode;

use super::shaman::{CastAction, CastClock, cast_action, cast_flash, hard_kill};
use super::skull::SkullPlayback;
use super::{MONSTATS, Read, SKILLS_TXT, cell, find, tsv_rows};

#[path = "bestiary_glacial_fx.rs"]
pub(in crate::bestiary_view) mod fx;

const MISSILE: &str = "glacialspike";
const IMPACT: &str = "freezingarrowexp1";

fn original(monster: &str, id: u16) -> Option<(&'static str, &'static str, UnitMode)> {
    match (monster, id) {
        ("summoner", 55) => Some(("Glacial Spike", "SC", UnitMode::Cast)),
        ("fallenshaman6", 348) => Some(("ShamanIce", super::shaman::SEQUENCE, UnitMode::Attack2)),
        _ => None,
    }
}

pub(in crate::bestiary_view) fn supports(monster: &str, id: u16) -> bool {
    original(monster, id).is_some()
}

pub(super) fn source_clip(monster: &str, id: u16) -> Option<&'static str> {
    original(monster, id).map(|(_, _, mode)| mode.clip())
}

pub(in crate::bestiary_view) struct GlacialCast {
    pub slot: u8,
    mode: UnitMode,
    pub(super) row: MissileRow,
    flight: MissilePlan,
    impact: MissilePlan,
    flash: ClipEvent,
    start_sound: Option<String>,
    flash_joint: usize,
    flash_life_s: Option<f32>,
    launch_s: f32,
    duration: f32,
}

/// A planned cast with the classic action frames reported on preparation.
struct Planned { classic: (u32, u32), cast: GlacialCast }

impl std::ops::Deref for Planned {
    type Target = GlacialCast;
    fn deref(&self) -> &GlacialCast { &self.cast }
}

impl GlacialCast {
    pub(in crate::bestiary_view) fn load(read: Read<'_>, monster: &str, id: u16, entity: &str, actor: &ActorSet) -> Result<Self, String> {
        let (name, source_mode, mode) = original(monster, id).ok_or("no installed Glacial Spike preview for this slot")?;
        let missiles = read(MISSILES_TXT)?;
        let monstats = read(MONSTATS)?;
        let skills = read(SKILLS_TXT)?;
        let monlvl = read("data/global/excel/monlvl.txt")?;
        let levels = read("data/global/excel/difficultylevels.txt")?;
        // The route tables need only the bytes above and dominate the source
        // CPU. Parse them beside the reader-bound plans and the cast clock, then
        // check the route first so the same source fault is reported.
        std::thread::scope(|scope| {
            let tables = scope.spawn(|| Tables::parse(&missiles, &monstats, &monlvl, &levels, &[])
                .map(|tables| tables.with_skills(&skills)));
            let plan = Self::plan(read, monster, id, name, source_mode, mode, entity, actor, [&monstats, &skills, &missiles]);
            let tables = tables.join().map_err(|_| "Glacial Spike source tables stopped".to_owned())??;
            let row = tables.skills.get(name).ok_or_else(|| format!("skills.txt has no {name}"))?;
            if row.id != i32::from(id) || skill_route(row) != SkillRoute::Generic || tables.skill_missile(monster, name)? != MISSILE {
                return Err(format!("{monster} {name}: installed Glacial Spike route differs"));
            }
            let (cast, withheld) = plan?;
            if withheld {
                println!("906 bestiary {monster} {name} start sound withheld for unresolved class or delay");
            }
            println!("906 bestiary prepared {monster} {name} slot={} skill={id} clip={} classic={:?} launch={:.6} flash={} bone={} flight={} impact={}",
                cast.slot, mode.clip(), cast.classic, cast.launch_s, cast.flash.time, cast.flash.bone, cast.flight.missile, cast.impact.missile);
            Ok(cast.cast)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn plan(read: Read<'_>, monster: &str, id: u16, name: &str, source_mode: &str, mode: UnitMode,
        entity: &str, actor: &ActorSet, [monstats, skills, missiles]: [&[u8]; 3]) -> Result<(Planned, bool), String>
    {
        let skill_rows = tsv_rows(skills);
        let audio = find(&skill_rows, "skill", name).ok_or("no installed Glacial Spike skill sound row")?;
        if monster == "summoner" && (cell(audio, "cltmissile") != MISSILE || !matches!(cell(audio, "cltdofunc"), "" | "0")) {
            return Err("original Summoner Glacial Spike needs the direct client missile route".into());
        }
        let start_sound = cell(audio, "stsound");
        let restricted = !cell(audio, "stsoundclass").is_empty() || !matches!(cell(audio, "stsounddelay"), "" | "0");
        let withheld = restricted && !start_sound.is_empty();
        let start_sound = (!restricted && !start_sound.is_empty()).then(|| start_sound.to_owned());
        let row = MissileRow::find(&Tsv::parse(missiles), MISSILE).ok_or("no classic Glacial Spike flight row")?;
        let missile_rows = tsv_rows(missiles);
        let source = find(&missile_rows, "Missile", MISSILE).ok_or("no installed Glacial Spike flight row")?;
        let map = json_of(read, MISSILES_JSON)?;
        let key = plan_key(row.id);
        let mut flight = missile_unit_plan(read, &map, source, key, MISSILE, Creation::Single, 0)?;
        let (subs, notes) = end_subs(read, &map, &missile_rows, source, key, MISSILE);
        flight.subs = subs;
        let impact = impact_plan(&flight, IMPACT).cloned().ok_or_else(|| format!("no source Glacial Spike wall centre: {notes:?}"))?;
        if flight.track_transition.is_some() || hard_kill(read, &flight)? || hard_kill(read, &impact)? {
            return Err("Glacial Spike's installed soft owner stop or flight placement differs".into());
        }

        let folder = entity.strip_suffix(".json").ok_or("invalid caster entity path")?;
        let hd = folder.rsplit('/').next().ok_or("invalid caster HD directory")?;
        let timelines = json_of(read, &format!("{folder}/animation/combined.timelines"))?;
        let clip = mode.clip();
        let (flash, flash_joint, flash_life_s) = cast_flash(&timelines, clip, actor)?;
        let duration = actor.duration(clip).map_err(|e| e.to_string())?;
        let clock = if monster == "summoner" { CastClock::ClassicCast } else { CastClock::ClipPhase };
        let (slot, frames, launch_s) = cast_action(read, CastAction { monster, hd, id, mode: source_mode, action: mode },
            [monstats, skills, missiles], duration, clock)?;
        if flash.time >= launch_s { return Err("Glacial Spike cast flash is outside its authored phase".into()); }
        // Let the Summoner's zero-duration SpawnVFX flash finish naturally.
        let flash_life_s = (monster != "summoner" || flash.duration != 0.0).then_some(flash_life_s);
        let cast = Self { slot, mode, row, flight, impact, flash, start_sound, flash_joint, flash_life_s, launch_s, duration };
        Ok((Planned { classic: frames, cast }, withheld))
    }

    pub(in crate::bestiary_view) fn clip(&self) -> &'static str { self.mode.clip() }

    #[cfg(test)]
    fn pose_seconds(&self, elapsed: f64) -> f32 {
        (elapsed as f32).min((self.duration - 0.0001).max(0.0))
    }

    fn impact_at(&self, hit: &HitResult) -> Option<&MissilePlan> {
        (hit.client_hit_func == Some(14) && hit.client_hit_sub_missiles.first().is_some_and(|part| part.name == self.impact.missile))
            .then_some(&self.impact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{DEFAULT_TARGET_HD, skull::SkullSpawn};
    use d2r_game::missile_collision::EndKind;
    use std::path::Path;

    fn cast_signature(cast: &GlacialCast) -> String {
        format!("{:?}", (cast.slot, cast.mode, &cast.row, &cast.flight, &cast.impact, &cast.flash, &cast.start_sound,
            cast.flash_joint, cast.flash_life_s, cast.launch_s.to_bits(), cast.duration.to_bits()))
    }

    #[test]
    #[ignore = "requires the installed Summoner actor and Glacial Spike source files"]
    fn installed_glacial_cast_source_overlap_parity() {
        use std::time::Instant;
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let read: Read<'_> = &read;
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        let actor = crate::bestiary_view::load_preview_actor(Path::new(&repo), "summoner", None, None, &wgpu::Limits::default()).unwrap();
        let entity = actor.entity_path.as_str();
        // The previous sequential order: route tables, then the reader-bound plan.
        let sequential = || {
            let (name, source_mode, mode) = original("summoner", 55).unwrap();
            let bytes = [MISSILES_TXT, MONSTATS, SKILLS_TXT, "data/global/excel/monlvl.txt",
                "data/global/excel/difficultylevels.txt"].map(|path| read(path).unwrap());
            let [missiles, monstats, skills, monlvl, levels] = &bytes;
            let tables = Tables::parse(missiles, monstats, monlvl, levels, &[]).unwrap().with_skills(skills);
            let row = tables.skills.get(name).unwrap();
            assert!(row.id == 55 && skill_route(row) == SkillRoute::Generic);
            assert_eq!(tables.skill_missile("summoner", name).unwrap(), MISSILE);
            GlacialCast::plan(read, "summoner", 55, name, source_mode, mode, entity, &actor.set,
                [monstats, skills, missiles]).unwrap().0.cast
        };
        let mut arms = [Vec::new(), Vec::new()];
        let mut signatures = [Vec::new(), Vec::new()];
        for case in 0..8 {
            for arm in [case % 2, 1 - case % 2] {
                let start = Instant::now();
                let cast = if arm == 0 { sequential() }
                    else { GlacialCast::load(read, "summoner", 55, entity, &actor.set).unwrap() };
                arms[arm].push(start.elapsed().as_secs_f64() * 1000.0);
                signatures[arm].push(cast_signature(&cast));
            }
        }
        assert!(signatures.iter().flatten().all(|signature| *signature == signatures[0][0]));
        println!("BE1 Glacial cast source parity sha256={}", d2r_assets::prepared::sha256_hex(signatures[0][0].as_bytes()));
        println!("BE1 Glacial cast source CPU sample {}", serde_json::json!({
            "sequential_ms": arms[0], "overlapped_ms": arms[1],
        }));
    }

    #[test]
    #[ignore = "requires the installed Summoner actor and Glacial Spike source files"]
    fn installed_glacial_cast_source_breakdown() {
        use std::time::Instant;
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let read: Read<'_> = &read;
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        let actor = crate::bestiary_view::load_preview_actor(Path::new(&repo), "summoner", None, None, &wgpu::Limits::default()).unwrap();
        let folder = actor.entity_path.strip_suffix(".json").unwrap().to_owned();
        let mut samples = Vec::new();
        for case in 0..6 {
            let mut at = Instant::now();
            let mut lap = |name: &'static str, out: &mut Vec<(&'static str, f64)>| {
                out.push((name, at.elapsed().as_secs_f64() * 1000.0));
                at = Instant::now();
            };
            let mut row = Vec::new();
            let missiles = read(MISSILES_TXT).unwrap();
            let monstats = read(MONSTATS).unwrap();
            let skills = read(SKILLS_TXT).unwrap();
            let monlvl = read("data/global/excel/monlvl.txt").unwrap();
            let levels = read("data/global/excel/difficultylevels.txt").unwrap();
            lap("read_txt", &mut row);
            let tables = Tables::parse(&missiles, &monstats, &monlvl, &levels, &[]).unwrap().with_skills(&skills);
            lap("tables", &mut row);
            let _skill_rows = tsv_rows(&skills);
            let flight_row = MissileRow::find(&Tsv::parse(&missiles), MISSILE).unwrap();
            let missile_rows = tsv_rows(&missiles);
            lap("tsv", &mut row);
            let map = json_of(read, MISSILES_JSON).unwrap();
            lap("missiles_json", &mut row);
            let source = find(&missile_rows, "Missile", MISSILE).unwrap();
            let key = plan_key(flight_row.id);
            let _flight = missile_unit_plan(read, &map, source, key, MISSILE, Creation::Single, 0).unwrap();
            let _subs = end_subs(read, &map, &missile_rows, source, key, MISSILE);
            lap("missile_plans", &mut row);
            let _timelines = json_of(read, &format!("{folder}/animation/combined.timelines")).unwrap();
            lap("timelines", &mut row);
            drop(tables);
            let _cast = GlacialCast::load(read, "summoner", 55, &actor.entity_path, &actor.set).unwrap();
            lap("full_load", &mut row);
            println!("BE1 Glacial cast source breakdown case={case} {row:?}");
            samples.push(row);
        }
        assert_eq!(samples.len(), 6);
    }

    #[test]
    #[ignore = "requires the original installed actors and Glacial Spike files"]
    fn installed_glacial_routes_and_contact() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        let repo = Path::new(&repo);
        for (monster, hd, skill, slot, clip, bone) in [
            ("summoner", "summoner", 55, 1, "cast", "staff_M_JNT"),
            ("fallenshaman6", "fallenshaman1", 348, 2, "attack2", "L_weapon_attach"),
        ] {
            let loaded = crate::bestiary_view::load_preview_actor(repo, hd, None, None, &wgpu::Limits::default()).unwrap();
            let cast = GlacialCast::load(&read, monster, skill, &loaded.entity_path, &loaded.set).unwrap();
            assert_eq!((cast.slot, cast.clip(), cast.flash.bone.as_str()), (slot, clip, bone));
            let expected = if monster == "summoner" { 8.0 / 25.0 } else { cast.duration * 12.0 / 17.0 };
            assert!((cast.launch_s - expected).abs() < 1.0e-6);
            assert_eq!((cast.row.id, cast.row.vel, cast.row.range), (96, 16, 40));
            assert_eq!(cast.flight.offset, [0.0, 4.0, 0.0]);
            assert_eq!(cast.impact.range_frames, 16.0);
            assert_eq!(cast.row.travel_sound, "sorceress_glacialspike_1");
            assert_eq!(cast.start_sound.as_deref(), Some("sorceress_cast_cold"));
            assert_eq!(cast.pose_seconds(0.0), 0.0);
            for target in [[0.0, DEFAULT_TARGET_HD], [-24.0, 18.0]] {
                let mut playback = SkullPlayback::new(1, [0.0; 2], target, &cast.row).unwrap();
                let time = f64::from(cast.launch_s);
                let origin = || Ok(SkullSpawn { origin: [0.0; 3], release: None });
                assert!(playback.update(time, cast.launch_s, cast.duration, &cast.row, origin).unwrap().started);
                let result = playback.update(time + 1.5, cast.launch_s, cast.duration, &cast.row, origin).unwrap();
                let hit = &result.end.unwrap().hit;
                assert!(result.ended && hit.owner_stop_end_event);
                assert_eq!(hit.kind, EndKind::Barrier);
                assert_eq!(cast.impact_at(hit).unwrap().missile, IMPACT);
                assert_eq!(hit.hit_sound.as_deref(), Some("sorceress_iceblast_impact_1"));
            }
        }
    }
}
