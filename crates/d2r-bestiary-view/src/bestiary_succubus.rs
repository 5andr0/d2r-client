//! Original missile sources and cast timing for Succubus, Knight and Imp previews.

use d2r_game::{missile_collision::{EndKind, MissileRow, hit_result}, skills::Tsv};
use d2r_render::map_actor::ActorSet;
use d2r_render::map_monster_missile::{SkillRoute, Tables, plan_key, skill_route};
use d2r_render::map_monsters::kind_from_tables;
use d2r_render::map_particles::cast::{CasterPlan, Creation, MISSILES_JSON, MISSILES_TXT, MissilePlan, Release, explosion_plan, int, clip_release, missile_unit_plan};
use d2r_render::map_particles::castapi::bone_spirit::{BoneSpiritSource, KNIGHT_BONE_SPIRIT};
use d2r_render::map_particles::castapi::diabskills::{ANIMDATA, read_animdata};
use d2r_render::map_units::UnitKind;

use super::shaman::hard_kill;
use super::skull::SkullPlayback;
use super::{MONSTATS, MONSTATS2_TXT, Read, SKILLS_TXT, cell, find, installed_skill_clip, json_of, tsv_rows};

#[path = "bestiary_succubus_fx.rs"]
pub(in crate::bestiary_view) mod fx;

const IMP_FIREBALL: u16 = 283;
const IMPS: [&str; 8] = ["imp1", "imp2", "imp3", "imp4", "imp5", "imp6", "imp7", "imp8"];
const ID: u16 = 345;
const SLOT: u8 = 5;
const SKILL: &str = "SuccubusBolt";
const MODE: &str = "S2";
const MISSILE: &str = "succubusmiss";
const SUCCUBI: [&str; 8] = ["succubus1", "succubus2", "succubus3", "succubus4", "succubus5", "succubus6", "succubus7", "succubus8"];
const WITCHES: [&str; 9] = ["succubuswitch1", "succubuswitch2", "succubuswitch3", "succubuswitch4", "succubuswitch5",
    "succubuswitch6", "succubuswitch7", "succubuswitch8", "succubuswitch9"];
const KNIGHTS: [&str; 5] = ["doomknight2", "doomknight3", "dkmag1", "dkmag2", "dkmag3"];

pub(super) fn rig(monster: &str) -> Option<&'static str> {
    if SUCCUBI.contains(&monster) {
        Some("succubus1")
    } else if WITCHES.contains(&monster) {
        Some("succubuswitch1")
    } else {
        None
    }
}

pub(in crate::bestiary_view) fn slot(monster: &str, id: u16) -> Option<u8> {
    match u32::from(id) {
        _ if id == IMP_FIREBALL && IMPS.contains(&monster) => Some(3),
        KNIGHT_BONE_SPIRIT if KNIGHTS.contains(&monster) => Some(3),
        id if id == u32::from(ID) && rig(monster).is_some() => Some(SLOT),
        _ => None,
    }
}

pub(in crate::bestiary_view) struct ProjectileCast {
    pub slot: u8,
    source: ProjectileSource,
    pub clip: String,
    pub launch_s: f32,
    pub duration: f32,
    clip_duration: f32,
    clip_rate: f32,
}

enum ProjectileSource {
    Bolt { row: MissileRow, flight: MissilePlan, impact: MissilePlan, imp_cast: Option<ImpCast> },
    Spirit { source: BoneSpiritSource, release: Release },
}

struct ImpCast {
    sound: String,
    overlay: CasterPlan,
}

impl ProjectileCast {
    pub(in crate::bestiary_view) fn load(read: Read<'_>, monster: &str, id: u16, entity: &str, actor: &ActorSet) -> Result<Self, String> {
        if u32::from(id) == KNIGHT_BONE_SPIRIT {
            return Self::load_spirit(read, monster, id, entity, actor);
        }
        let expected_slot = slot(monster, id).ok_or("no installed projectile preview for this caster")?;
        let (hd, skill, missile, explosion_name) = if id == IMP_FIREBALL {
            ("imp1", "Imp Fireball", "impfireball", "impfireballexplode")
        } else {
            (rig(monster).ok_or("missing Succubus cast rig")?, SKILL, MISSILE, "teethexplode")
        };
        if entity.rsplit('/').next().and_then(|part| part.strip_suffix(".json")) != Some(hd) {
            return Err(format!("{monster}: expected the installed {hd} cast rig"));
        }
        let monstats = read(MONSTATS)?;
        let monsters = tsv_rows(&monstats);
        let original = find(&monsters, "Id", monster).ok_or("missing original projectile caster row")?;
        if cell(original, &format!("Skill{expected_slot}")) != skill || cell(original, &format!("Sk{expected_slot}mode")) != MODE {
            return Err(format!("{monster}: installed slot {expected_slot} is not {skill} in {MODE}"));
        }
        let skills = read(SKILLS_TXT)?;
        let missiles = read(MISSILES_TXT)?;
        let tables = Tables::parse(&missiles, &monstats, &read("data/global/excel/monlvl.txt")?,
            &read("data/global/excel/difficultylevels.txt")?, &[])?.with_skills(&skills);
        let row = tables.skills.get(skill).ok_or("no installed projectile skill row")?;
        if row.id != i32::from(id) || skill_route(row) != SkillRoute::Generic || tables.skill_missile(monster, skill)? != missile {
            return Err(format!("{monster}: installed {skill} missile route differs"));
        }
        let skill_rows = tsv_rows(&skills);
        let sound_row = find(&skill_rows, "skill", skill).ok_or("no installed projectile sound row")?;
        let imp_cast = if id == IMP_FIREBALL {
            use d2r_render::map_particles::castapi::castoverlay::{OVERLAY_TXT, overlay_program};
            let overlay = cell(sound_row, "castoverlay");
            let sound = cell(sound_row, "stsound");
            if cell(sound_row, "cltmissilea") != missile || overlay.is_empty() || sound.is_empty() {
                return Err(format!("{monster}: missing original Imp Fireball client sources"));
            }
            let overlays = tsv_rows(&read(OVERLAY_TXT)?);
            let folder = cell(find(&overlays, "overlay", overlay).ok_or("missing cast overlay row")?, "Character").to_lowercase();
            let path = format!("data/hd/overlays/{folder}/{overlay}.json");
            let (program, offset, hard_kill) = overlay_program(&json_of(read, &path)?, &path)?;
            if offset != [0.; 3] || hard_kill { return Err(format!("{path}: unsupported mount or retirement")); }
            Some(ImpCast { sound: sound.to_owned(), overlay: CasterPlan {
                overlay: overlay.to_owned(), definition: path, program, offset, hard_kill_on_destroy: hard_kill,
            } })
        } else {
            if ["stsound", "dosound"].into_iter().any(|col| !cell(sound_row, col).is_empty()) {
                return Err(format!("{monster}: installed {skill} introduces an unhosted skill cue"));
            }
            None
        };

        let row = MissileRow::find(&Tsv::parse(&missiles), missile).ok_or("no installed projectile flight table")?;
        let missile_rows = tsv_rows(&missiles);
        let source = find(&missile_rows, "Missile", missile).ok_or("no installed projectile missile row")?;
        let map = json_of(read, MISSILES_JSON)?;
        let key = plan_key(row.id);
        let flight = missile_unit_plan(read, &map, source, key, skill, Creation::Single, 0)?;
        // CollideType 6 tests missile barriers only and ClientCol is 0, so the original Imp burst
        // comes from AlwaysExplode at the Range end. SuccubusBolt bursts on the showcase wall.
        let end = if id == IMP_FIREBALL { EndKind::RangeEnd } else { EndKind::Barrier };
        if id == IMP_FIREBALL && (row.collide_type != 6 || row.client_col || !row.always_explode) {
            return Err(format!("{monster}: original Imp Fireball collision or expiry rule differs"));
        }
        let hit = hit_result(&row, end);
        let explosion = hit.explosion.filter(|spawn| spawn.name == explosion_name)
            .ok_or("no installed projectile wall explosion")?;
        let impact = explosion_plan(read, &map, &missile_rows, &explosion.name, key, skill)?;
        if flight.track_transition.is_some() || flight.accel != 0 || hard_kill(read, &flight)? || hard_kill(read, &impact)?
            || hit.client_hit_func.is_some() || !hit.client_hit_sub_missiles.is_empty()
        {
            return Err(format!("{monster}: original projectile wall or owner lifecycle differs"));
        }

        let clip = installed_skill_clip(read, entity, id, MODE)?;
        let clip_duration = actor.duration(&clip).map_err(|e| e.to_string())?;
        let folder = entity.strip_suffix(".json").ok_or("invalid caster entity path")?;
        let timelines = json_of(read, &format!("{folder}/animation/combined.timelines"))?;
        if timelines["timelines"][&clip]["animationEvents"].as_array().is_some_and(|events| !events.is_empty()) {
            return Err(format!("{monster}: original {clip} has additional authored events"));
        }
        let monstats = std::str::from_utf8(&monstats).map_err(|error| error.to_string())?;
        let monstats2 = String::from_utf8(read(MONSTATS2_TXT)?).map_err(|error| error.to_string())?;
        let (kind, _) = kind_from_tables(UnitKind::blank(monster, hd), monstats, &monstats2);
        let cof = format!("{}{}{}", kind.code, MODE, kind.base_w);
        let anim = read_animdata(&read(ANIMDATA)?, &cof)?;
        let [(frame, 2)] = anim.events.as_slice() else { return Err(format!("{monster}: no single missile action in {cof}")); };
        if anim.speed == 0 || anim.frames == 0 {
            return Err(format!("{monster}: invalid installed animation clock {cof}"));
        }
        let clip_rate = anim.speed as f32 / 256.0;
        let duration = clip_duration / clip_rate;
        let launch_s = duration * *frame as f32 / anim.frames as f32;
        if !launch_s.is_finite() || launch_s < 0.0 || launch_s >= duration {
            return Err(format!("{monster}: classic missile action falls outside the installed {clip}"));
        }
        println!("906 bestiary prepared {monster} {skill} slot={expected_slot} skill={id} clip={clip} cof={cof} classic={frame}/{} speed={} launch={launch_s:.6} missile={} wall={}",
            anim.frames, anim.speed, flight.missile, impact.missile);
        Ok(Self { slot: expected_slot, source: ProjectileSource::Bolt { row, flight, impact, imp_cast }, clip, launch_s, duration, clip_duration, clip_rate })
    }

    fn load_spirit(read: Read<'_>, monster: &str, id: u16, entity: &str, actor: &ActorSet) -> Result<Self, String> {
        let slot = slot(monster, id).ok_or("no installed Knight Bone Spirit slot")?;
        let hd = if monster == "doomknight2" { "doomknight2" } else { "doomknight3" };
        if entity.rsplit('/').next().and_then(|part| part.strip_suffix(".json")) != Some(hd) {
            return Err(format!("{monster}: expected the original {hd} Bone Spirit rig"));
        }
        let monsters = tsv_rows(&read(MONSTATS)?);
        let row = find(&monsters, "Id", monster).ok_or("missing original Knight")?;
        if cell(row, "Skill3") != "MonBoneSpirit" || cell(row, "Sk3mode") != "S1"
            || !int(row, "Sk3lvl").is_some_and(|rank| rank > 0)
        {
            return Err(format!("{monster}: installed slot does not select Bone Spirit"));
        }
        let source = BoneSpiritSource::load(read, u32::from(id))?;
        if source.flight.track_transition.is_some() || hard_kill(read, &source.flight)? || hard_kill(read, &source.impact)? {
            return Err("original Knight Bone Spirit mount or retirement differs".into());
        }
        let clip = installed_skill_clip(read, entity, id, "S1")?;
        let duration = actor.duration(&clip).map_err(|error| error.to_string())?;
        let folder = entity.strip_suffix(".json").ok_or("invalid original Knight entity path")?;
        let release = clip_release(&json_of(read, &format!("{folder}/animation/combined.timelines"))?, &clip)?;
        if !release.time.is_finite() || release.time < 0.0 || release.time >= duration || actor.bone_index(&release.bone).is_none() {
            return Err("original Knight Bone Spirit release has no posed clip sample".into());
        }
        let launch_s = release.time;
        Ok(Self { slot, source: ProjectileSource::Spirit { source, release }, clip, launch_s, duration,
            clip_duration: duration, clip_rate: 1.0 })
    }

    pub(in crate::bestiary_view) fn name(&self) -> &'static str {
        match self.source { ProjectileSource::Bolt { imp_cast: Some(_), .. } => "Imp Fireball", ProjectileSource::Bolt { .. } => "SuccubusBolt", ProjectileSource::Spirit { .. } => "Bone Spirit" }
    }

    pub(super) fn row(&self) -> &MissileRow {
        match &self.source { ProjectileSource::Bolt { row, .. } => row, ProjectileSource::Spirit { source, .. } => &source.row }
    }

    fn flight(&self) -> &MissilePlan {
        match &self.source { ProjectileSource::Bolt { flight, .. } => flight, ProjectileSource::Spirit { source, .. } => &source.flight }
    }

    fn impact(&self) -> &MissilePlan {
        match &self.source { ProjectileSource::Bolt { impact, .. } => impact, ProjectileSource::Spirit { source, .. } => &source.impact }
    }

    #[cfg(test)]
    fn pose_seconds(&self, elapsed: f64) -> f32 {
        (elapsed as f32 * self.clip_rate).min((self.clip_duration - 0.0001).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use glam::{Mat4, Vec3};
    use d2r_particles::pvm::{EffectInstance, EffectProgram, InstanceConfig, runtime::ViewInput};
    use d2r_render::map_particles::diablo::heading_quat;

    use super::*;
    use super::super::{DEFAULT_TARGET_HD, skull::{SkullFlight, SkullSpawn}};

    fn assert_strict_program(program: &Arc<EffectProgram>, plan: &MissilePlan, path: &SkullFlight, moving: bool) {
        let cfg = InstanceConfig { missile_frames: Some((plan.range_frames, 25.0)), ..Default::default() };
        let scene = program.reference_stubs == ["view.axisSide_int_SceneCtx"];
        let mut inst = if scene {
            EffectInstance::new_with_source_scene_view(program.clone(), cfg)
        } else {
            EffectInstance::new(program.clone(), cfg)
        }.unwrap_or_else(|error| panic!("{}: {}", plan.program, error.0));
        let view = ViewInput { view: Mat4::look_at_rh(Vec3::new(10.0, 20.0, -35.0), Vec3::ZERO, Vec3::Y).to_cols_array() };
        let dir = path.heading();
        let stop_at = if moving { path.contact.time_s() } else { f64::from(plan.range_s()) };
        let start = path.start();
        let mut peak = 0;
        for frame in 0..180 {
            let age = f64::from(frame) / 60.0;
            let moving_now = moving && age < stop_at;
            let at = if moving { path.tracked_position(plan.offset, None, age) } else { plan.offset };
            let local = if moving { std::array::from_fn(|axis| at[axis] - start[axis]) } else { at };
            inst.set_owner_pose(local, heading_quat(dir));
            let speed = if moving_now { plan.speed_world_per_s } else { 0.0 };
            inst.set_owner_velocity(dir.map(|axis| axis * speed));
            if age >= stop_at && !inst.is_stopped() { inst.stop_effect(); }
            let tick = if scene {
                inst.tick_with_source_scene_view(1.0 / 60.0, view)
            } else {
                inst.set_view(view);
                inst.tick_frame(1.0 / 60.0)
            };
            tick.unwrap_or_else(|error| panic!("{} frame {frame}: {}", plan.program, error.0));
            peak = peak.max((0..inst.layer_count()).map(|layer| inst.alive(layer)).sum());
        }
        assert!(inst.is_stopped() && !inst.cfg.allow_reference_stubs && peak > 0);
        println!("BE5 {} strict original updates={} stop_s={stop_at:.6} peak={peak} explicit_scene={scene}",
            plan.missile, inst.frame);
    }

    #[test]
    #[ignore = "requires the original installed Succubus rigs and missile tables"]
    fn installed_succubus_actions_and_wall_source() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        for (hd, monsters, expected_rate) in [
            ("succubus1", &SUCCUBI[..], 1.0),
            ("succubuswitch1", &WITCHES[..], 0.5),
        ] {
            let actor = crate::bestiary_view::load_preview_actor(Path::new(&repo), hd, None, None, &wgpu::Limits::default()).unwrap();
            for monster in monsters {
                assert_eq!(super::slot(monster, ID), Some(SLOT));
                let cast = ProjectileCast::load(&read, monster, ID, &actor.entity_path, &actor.set).unwrap();
                assert_eq!((cast.slot, cast.clip.as_str()), (SLOT, "skill2"));
                assert_eq!((cast.row().id, cast.row().vel, cast.row().range), (665, 10, 80));
                assert_eq!(cast.flight().offset, [0.0, 4.0, 2.3]);
                assert_eq!(cast.flight().speed_world_per_s, 23.4375);
                assert_eq!(cast.impact().offset, [0.0, 4.75, 1.0]);
                assert_eq!(cast.impact().range_frames, 13.0);
                assert_eq!(cast.row().travel_sound, "succubus_msissile_1");
                assert_eq!(cast.clip_rate, expected_rate);
                assert!((cast.launch_s / cast.duration - 5.0 / 8.0).abs() < 1.0e-6);
                assert_eq!(cast.pose_seconds(0.0), 0.0);
                assert!((cast.pose_seconds(f64::from(cast.launch_s)) / cast.clip_duration - 5.0 / 8.0).abs() < 1.0e-6);
                for target in [[0.0, DEFAULT_TARGET_HD], [-18.0, 24.0]] {
                    let mut playback = SkullPlayback::new(1, [0.0; 2], target, cast.row()).unwrap();
                    let time = f64::from(cast.launch_s);
                    let spawn = || Ok(SkullSpawn { origin: [0.0; 3], release: None });
                    let start = playback.update(time, cast.launch_s, cast.duration, cast.row(), spawn).unwrap();
                    assert!(start.started);
                    assert_eq!(start.flight.unwrap().tracked_position(cast.flight().offset, None, 0.0), cast.flight().offset);
                    let frame = playback.update(time + 2.0, cast.launch_s, cast.duration, cast.row(), spawn).unwrap();
                    let flight = frame.end.unwrap();
                    assert!(frame.ended && flight.hit.owner_stop_end_event);
                    assert_eq!(flight.hit.kind, EndKind::Barrier);
                    assert_eq!(flight.hit.hit_sound.as_deref(), Some("succubus_msissile_impact"));
                    assert_eq!(flight.hit.explosion.as_ref().unwrap().name, cast.impact().missile);
                    assert!(flight.hit.client_hit_sub_missiles.is_empty());
                }
            }
        }
    }

    #[test]
    #[ignore = "requires the installed original flight and teeth explosion programs"]
    fn installed_succubus_strict_flight_and_wall_programs() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        let mut programs = std::collections::BTreeMap::new();
        for (hd, target) in [("succubus1", [0.0, DEFAULT_TARGET_HD]), ("succubuswitch1", [-18.0, 24.0])] {
            let actor = crate::bestiary_view::load_preview_actor(Path::new(&repo), hd, None, None, &wgpu::Limits::default()).unwrap();
            let cast = ProjectileCast::load(&read, hd, ID, &actor.entity_path, &actor.set).unwrap();
            let playback = SkullPlayback::new(1, [0.0; 2], target, cast.row()).unwrap();
            let path = playback.trace(cast.row(), [0.0; 3]).unwrap();
            assert_eq!(path.hit.explosion.as_ref().unwrap().name, cast.impact().missile);
            for (plan, moving) in [(cast.flight(), true), (cast.impact(), false)] {
                let program = programs.entry(plan.program.clone()).or_insert_with(|| {
                    Arc::new(EffectProgram::bind(&read(&plan.program).unwrap())
                        .unwrap_or_else(|error| panic!("{}: {error}", plan.program)))
                });
                assert_strict_program(program, plan, &path, moving);
            }
        }
    }
    #[test]
    #[ignore = "requires installed Imp actor, missile and overlay assets"]
    fn installed_imp_fireball_family() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|err| format!("{path}: {err}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let actor = crate::bestiary_view::load_preview_actor(Path::new(&repo), "imp1", None, None, &wgpu::Limits::default()).unwrap();
        // Every Imp row resolves to the one installed imp1 rig (monsters.json), so variants share it.
        assert_eq!(actor.entity_path.rsplit('/').next(), Some("imp1.json"));
        // Shared caster overlay: the Sorceress Fire Ball player plan and the gameplay monster overlay
        // resolve to the same definition, program, offset and retirement as the Bestiary Imp plan.
        let skill_rows = tsv_rows(&read(SKILLS_TXT).unwrap());
        let fire_ball = find(&skill_rows, "skill", "Fire Ball").unwrap();
        let sorceress = d2r_render::map_particles::cast::caster_plan(&read, fire_ball).unwrap().unwrap();
        let (monster_overlays, _) = d2r_render::map_particles::castapi::castoverlay::load_overlays(&read).unwrap();
        let gameplay = monster_overlays.iter().find(|row| row.skill_id == i32::from(IMP_FIREBALL)).unwrap();
        let mut seen = Vec::new();
        for monster in IMPS {
            assert_eq!(slot(monster, IMP_FIREBALL), Some(3));
            let cast = ProjectileCast::load(&read, monster, IMP_FIREBALL, &actor.entity_path, &actor.set).unwrap();
            assert_eq!(cast.name(), "Imp Fireball");
            assert_eq!((cast.slot, cast.clip.as_str()), (3, "skill2"));
            assert_eq!((cast.row().id, cast.row().vel, cast.row().range), (404, 18, 50));
            assert_eq!(cast.flight().missile, "impfireball");
            assert_eq!(cast.impact().missile, "impfireballexplode");
            assert_eq!(cast.row().travel_sound, "imp_missile_1");
            assert!((cast.launch_s / cast.duration - 11.0 / 14.0).abs() < 1.0e-6);
            assert_eq!(slot(monster, ID), None);
            let ProjectileSource::Bolt { imp_cast: Some(imp), .. } = &cast.source else { panic!("{monster}: expected the Imp cast sources") };
            assert_eq!(imp.overlay, sorceress, "{monster}: shared Sorceress overlay");
            assert_eq!((imp.overlay.overlay.as_str(), imp.overlay.offset, imp.overlay.hard_kill_on_destroy), ("fire_cast_2", [0.0; 3], false));
            assert_eq!((&gameplay.definition, &gameplay.program, gameplay.offset, gameplay.hard_kill_on_destroy),
                (&imp.overlay.definition, &imp.overlay.program, imp.overlay.offset, imp.overlay.hard_kill_on_destroy));
            assert_eq!(imp.sound, cell(fire_ball, "stsound"));
            assert_eq!(imp.sound, "sorceress_cast_fire");
            // CollideType 6 / ClientCol 0 / AlwaysExplode 1: the burst and impact cue come from the
            // Range end; a host wall (missile barrier) end must not fabricate either.
            for yaw in [0.0f32, 0.7, -2.1] {
                let world = Mat4::from_rotation_y(yaw).to_cols_array();
                let receiver = super::super::skull::PreviewTarget { position_hd: [DEFAULT_TARGET_HD * world[8], 0.0, DEFAULT_TARGET_HD * world[10]],
                    size: 2, alive: true, hostile: true, attackable: true };
                let base = super::super::skull::PreviewAim::from_actor_world(&world, DEFAULT_TARGET_HD).unwrap();
                let aim = base.with_receiver(Some(receiver)).unwrap();
                let path = fx::imp_trace(cast.row(), [0.0; 3], aim).unwrap();
                assert_eq!(path.hit.kind, EndKind::RangeEnd, "{monster} yaw {yaw}");
                assert_eq!(path.contact.tick, 50);
                assert!(!path.hits_receiver() && path.hit.owner_stop_end_event);
                assert_eq!(path.hit.explosion.as_ref().map(|child| child.name.as_str()), Some("impfireballexplode"));
                assert_eq!(path.hit.hit_sound.as_deref(), Some("sorceress_fireball_impact_1"));
                assert!(path.hit.client_hit_func.is_none() && path.hit.client_hit_sub_missiles.is_empty());
                assert_eq!(path.tracked_position(cast.flight().offset, None, 0.0), cast.flight().offset);
                // No receiver here: the shared unit probe ignores the CollideType mask (reported).
                let wall = SkullFlight::trace_aim(cast.row(), [0.0; 3], base).unwrap();
                assert_eq!(wall.hit.kind, EndKind::Barrier, "{monster} wall control");
                assert!(wall.hit.explosion.is_none() && wall.hit.hit_sound.is_none(), "{monster}: barrier end fabricated a contact effect");
                assert!(wall.contact.tick < path.contact.tick);
            }
            seen.push((cast.launch_s, cast.duration, cast.flight().offset, cast.impact().offset, cast.flight().program.clone(), cast.impact().program.clone()));
            println!("BE5 {monster} Imp Fireball slot=3 clip={} launch={:.6} duration={:.6} flight={} offset={:?} speed={} impact={} offset={:?} range_frames={} overlay={} sound={}",
                cast.clip, cast.launch_s, cast.duration, cast.flight().program, cast.flight().offset, cast.flight().speed_world_per_s,
                cast.impact().program, cast.impact().offset, cast.impact().range_frames, imp.overlay.program, imp.sound);
        }
        // Skill levels differ between rows (Sk3lvl 1..3); none of them changes the visual sources.
        assert!(seen.windows(2).all(|pair| pair[0] == pair[1]), "{seen:?}");
        assert_eq!(slot("zombie1", IMP_FIREBALL), None);
        assert_eq!(slot("imp9", IMP_FIREBALL), None);
        assert!(ProjectileCast::load(&read, "imp1", 322, &actor.entity_path, &actor.set).is_err(), "ImpBolt has no route here");
    }

    #[test]
    fn imp_fireball_picker_uses_the_installed_slot() {
        use crate::bestiary_view::{SelectedSkill, supported_skill};
        let fireball = SelectedSkill { skill_id: IMP_FIREBALL, monstats_slot: 3 };
        for monster in IMPS {
            assert!(supported_skill(monster, fireball), "{monster}");
            for other in [1, 2, 4, 5] {
                assert!(!supported_skill(monster, SelectedSkill { monstats_slot: other, ..fireball }), "{monster} slot {other}");
            }
            assert!(!supported_skill(monster, SelectedSkill { skill_id: ID, monstats_slot: SLOT }));
        }
        for other in ["imp9", "succubus1", "fallenshaman1", "doomknight3"] {
            assert!(!supported_skill(other, fireball), "{other}");
        }
    }

    #[test]
    #[ignore = "requires installed Bestiary catalogue, layout and fonts"]
    fn installed_imp_fireball_uses_normal_picker_clicks() {
        use crate::bestiary_view::supported_skill;
        use d2r_ui::{assets::{Assets, GameReader}, bestiary::{Bestiary, LAYOUT, draw},
            jsonc::rect_of, text::Fonts, ui::{Input, Ui, UiState}};

        let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
        let mut fonts = Fonts::new(&assets).unwrap();
        let mut b = Bestiary::default();
        b.set_preview_skill_filter(supported_skill);
        b.wait_loaded().unwrap();
        let mut state = UiState::default();
        let mut frame = |b: &mut Bestiary, input: Input| {
            let mut ui = Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080);
            draw(&mut ui, b, &[]);
        };
        let click = |frame: &mut dyn FnMut(&mut Bestiary, Input), b: &mut Bestiary, cursor| {
            frame(b, Input { cursor, down: true, pressed: true, ..Default::default() });
            frame(b, Input { cursor, released: true, ..Default::default() });
        };
        for monster in IMPS {
            assert!(b.select_by_name(monster), "{monster}");
            frame(&mut b, Input::default());
            let view = b.view().unwrap();
            assert_eq!((view.monstats_id.as_str(), view.hd_dir.as_str()), (monster, "imp1"));
            let original = view.serial;
            let anchor = rect_of(Some(&assets.var("SettingsPanelAnchorRect")));
            let bounds = rect_of(assets.fields(LAYOUT, "AnimDropdown").get("rect"));
            let x = 960.0 + 0.5 * (anchor.x + bounds.x + bounds.w * 0.5);
            let y = 540.0 + 0.5 * (anchor.y + bounds.y + bounds.h * 0.5);
            let bottom = y + bounds.h * 0.25;
            let row = assets.fields(LAYOUT, "FilterDropdown")["itemHeight"].as_f64().unwrap_or(43.0) as f32 * 0.5;
            let mut hits = std::collections::BTreeSet::new();
            for index in 0..20 {
                click(&mut frame, &mut b, [x, y]);
                click(&mut frame, &mut b, [x, bottom + (index as f32 + 0.5) * row]);
                if let Some(view) = b.view() && let Some(skill) = view.selected_skill {
                    assert_eq!(view.monstats_id, monster);
                    assert_ne!(view.serial, original);
                    hits.insert((skill.skill_id, skill.monstats_slot));
                }
                click(&mut frame, &mut b, [1340.0, 285.0]);
            }
            assert!(hits.contains(&(IMP_FIREBALL, 3)), "{monster}: {hits:?}");
            assert!(!hits.iter().any(|&(id, slot)| id == IMP_FIREBALL && slot != 3), "{monster}: {hits:?}");
            println!("BE5 {monster} original widget actions={hits:?}");
        }
        b.close();
        assert!(b.preview_request().is_none());
    }
}
