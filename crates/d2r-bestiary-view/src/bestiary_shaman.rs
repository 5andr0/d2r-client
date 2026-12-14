//! Fallen Shaman fire casts use the gameplay sequence, flight row and impact dispatch.

use d2r_game::{missile_collision::{MissileRow, TICKS_PER_SECOND}, skills::Tsv};
use d2r_render::map_actor::ActorSet;
use d2r_render::map_monster_missile::{SkillRoute, Tables, plan_key, skill_route, speed_world_per_s};
use d2r_render::map_monsters::{kind_from_tables, kind_skills};
use d2r_render::map_particles::cast::{Creation, MISSILES_JSON, MISSILES_TXT, MissilePlan, json_of, clip_release, missile_unit_plan};
use d2r_render::map_particles::castapi::diabskills::ANIMDATA;
use d2r_render::map_particles::castapi::monfx::{ClipEvent, end_subs, impact_plan, kind_clips};
use d2r_render::map_units::{UnitKind, UnitMode, animdata_records, hit_frames_from_animdata};

use super::{DEFAULT_TARGET_HD, MONSEQ_TXT, MONSTATS, MONSTATS2_TXT, Read, SKILLS_TXT, tsv_rows};

#[path = "bestiary_shaman_fx.rs"]
pub(in crate::bestiary_view) mod fx;

pub(in crate::bestiary_view) const SEQUENCE: &str = "seq_shamanresurrect";
const CLIP: &str = "attack2";
const IMPACT: &str = "shamanexp";

pub(in crate::bestiary_view) fn supports(monster: &str, skill: &str, mode: &str) -> bool {
    mode == SEQUENCE && match skill {
        "ShamanFire" => matches!(monster, "fallenshaman1" | "fallenshaman2" | "fallenshaman3" | "fallenshaman4" | "fallenshaman5"),
        "ShamanFireEx" => matches!(monster, "fallenshaman7" | "fallenshaman8"),
        _ => false,
    }
}

pub(in crate::bestiary_view) fn skill_name(id: u16) -> Option<&'static str> {
    match id {
        160 => Some("ShamanFire"),
        355 => Some("ShamanFireEx"),
        _ => None,
    }
}

pub(in crate::bestiary_view) struct ShamanCast {
    pub slot: u8,
    pub target_hd: f32,
    pub(super) row: MissileRow,
    flight: MissilePlan,
    impact: MissilePlan,
    flash: ClipEvent,
    flash_joint: usize,
    flash_life_s: f32,
    launch_s: f32,
    duration: f32,
}

impl ShamanCast {
    /// The impact plan (shape_frame identity audit of the impact preview package).
    #[cfg(test)]
    pub(in crate::bestiary_view) fn impact_plan(&self) -> &MissilePlan {
        &self.impact
    }

    pub(in crate::bestiary_view) fn load(read: Read<'_>, monster: &str, id: u16, entity: &str, actor: &ActorSet) -> Result<Self, String> {
        let skill = skill_name(id).filter(|name| supports(monster, name, SEQUENCE)).ok_or("no Shaman fire route for this installed entry")?;
        let missiles = read(MISSILES_TXT)?;
        let monstats = read(MONSTATS)?;
        let skills = read(SKILLS_TXT)?;
        let tables = Tables::parse(&missiles, &monstats, &read("data/global/excel/monlvl.txt")?,
            &read("data/global/excel/difficultylevels.txt")?, &[])?.with_skills(&skills);
        let skill_row = tables.skills.get(skill).ok_or_else(|| format!("skills.txt has no {skill}"))?;
        let route = match id {
            160 => SkillRoute::ChainA,
            355 => SkillRoute::Generic,
            _ => unreachable!(),
        };
        if skill_row.id != i32::from(id) || skill_route(skill_row) != route {
            return Err(format!("{skill}: installed missile route differs"));
        }
        let missile = tables.skill_missile(monster, skill)?;
        let classic = Tsv::parse(&missiles);
        let row = MissileRow::find(&classic, &missile).ok_or_else(|| format!("missing {missile} missile"))?;
        let base = MissileRow::find(&classic, "shafire1").ok_or("missing base Shaman projectile")?;
        // Expiry has priority over a same-tick barrier. Keep the shared preview wall within the
        // slowest installed Shaman's pre-expiry reach, including two cells for snapped endpoints.
        let reach = speed_world_per_s(base.vel) * (base.range - 1) as f32 / TICKS_PER_SECOND as f32;
        let size = d2r_game::missile_collision::HD_UNITS_PER_CELL as f32;
        let target_hd = ((reach - size) / size).floor() * size;
        let target_hd = target_hd.min(DEFAULT_TARGET_HD);
        if !target_hd.is_finite() || target_hd <= 0.0 {
            return Err("base Shaman projectile does not reach a preview barrier".into());
        }
        let missile_rows = tsv_rows(&missiles);
        let source = super::find(&missile_rows, "Missile", &missile).ok_or("source missile row absent")?;
        let map = json_of(read, MISSILES_JSON)?;
        let key = plan_key(row.id);
        let mut flight = missile_unit_plan(read, &map, source, key, &missile, Creation::Single, 0)?;
        let (subs, notes) = end_subs(read, &map, &missile_rows, source, key, &missile);
        flight.subs = subs;
        let impact = impact_plan(&flight, IMPACT).cloned().ok_or_else(|| format!("{missile}: installed wall impact unavailable: {notes:?}"))?;
        if !hard_kill(read, &flight)? || hard_kill(read, &impact)? {
            return Err(format!("{missile}: original flight and impact retirement policies differ"));
        }

        let folder = entity.strip_suffix(".json").ok_or("invalid Shaman actor entity path")?;
        let timeline_path = format!("{folder}/animation/combined.timelines");
        let timelines = json_of(read, &timeline_path)?;
        let placement = clip_release(&timelines, CLIP)?;
        if flight.track_transition.is_some() || !placement.bone.is_empty() {
            return Err(format!("{missile}: unsupported release track or bone"));
        }
        let (flash, flash_joint, flash_life_s) = cast_flash(&timelines, CLIP, actor)?;
        let duration = actor.duration(CLIP).map_err(|e| e.to_string())?;
        let hd = folder.rsplit('/').next().ok_or("invalid Shaman HD directory")?;
        let (slot, frames, launch_s) = cast_action(read, CastAction { monster, hd, id, mode: SEQUENCE, action: UnitMode::Attack2 },
            [&monstats, &skills, &missiles], duration, CastClock::ClipPhase)?;
        if flash.time >= launch_s {
            return Err("Shaman cast flash life is invalid".into());
        }
        println!("906 bestiary prepared {monster} {skill} slot={slot} skill={id} classic={frames:?} launch={launch_s:.6} flash={} bone={} placement={:?} flight={} impact={} wall_hd={target_hd}",
            flash.time, flash.bone, placement.offset, flight.missile, impact.missile);
        Ok(Self { slot, target_hd, row, flight, impact, flash, flash_joint, flash_life_s, launch_s, duration })
    }

    pub(in crate::bestiary_view) fn clip(&self) -> &'static str { CLIP }


}

pub(super) fn hard_kill(read: Read<'_>, plan: &MissilePlan) -> Result<bool, String> {
    let unit = json_of(read, &format!("data/hd/missiles/{}.json", plan.entity))?;
    unit["entities"].as_array().into_iter().flatten()
        .flat_map(|entity| entity["components"].as_array().into_iter().flatten())
        .find(|component| component["type"] == "VfxDefinitionComponent" && component["filename"].as_str() == Some(plan.program.as_str()))
        .and_then(|component| component["hardKillOnDestroy"].as_bool())
        .ok_or_else(|| format!("{}: original hardKillOnDestroy missing", plan.entity))
}

pub(super) fn cast_flash(timelines: &serde_json::Value, clip: &str, actor: &ActorSet) -> Result<(ClipEvent, usize, f32), String> {
    let (mut clips, notes) = kind_clips(timelines);
    let (mut events, timeline_duration) = clips.remove(clip).ok_or_else(|| format!("{clip}: no original cast flash: {notes:?}"))?;
    if events.len() != 1 || !events[0].attach {
        return Err(format!("{clip}: expected one bone-attached cast flash"));
    }
    let flash = events.remove(0);
    let joint = actor.bone_index(&flash.bone).ok_or_else(|| format!("{clip}: absent source flash joint {:?}", flash.bone))?;
    let life_s = if flash.duration > 0.0 { flash.duration } else { timeline_duration - flash.time };
    if !life_s.is_finite() || life_s <= 0.0 { return Err(format!("{clip}: cast flash lifetime is invalid")); }
    Ok((flash, joint, life_s))
}

pub(super) struct CastAction<'a> {
    pub monster: &'a str,
    pub hd: &'a str,
    pub id: u16,
    pub mode: &'a str,
    pub action: UnitMode,
}

#[derive(Clone, Copy)]
pub(super) enum CastClock {
    ClipPhase,
    ClassicCast,
}

pub(super) fn cast_action(read: Read<'_>, request: CastAction<'_>, tables: [&[u8]; 3], duration: f32,
    clock: CastClock) -> Result<(u8, (u32, u32), f32), String>
{
    use d2r_render::map_particles::castapi::diabskills::{read_animdata, event_tick};
    use d2r_render::{map_particles::diablo::CLASSIC_HZ, map_units::animdata_key};
    let [monstats, skills, missiles] = tables.map(|b| std::str::from_utf8(b).map_err(|e| format!("source table: {e}")));
    let monstats = monstats?;
    let monstats2 = String::from_utf8(read(MONSTATS2_TXT)?).map_err(|e| e.to_string())?;
    let monseq = String::from_utf8(read(MONSEQ_TXT)?).map_err(|e| e.to_string())?;
    let (mut kind, _) = kind_from_tables(UnitKind::blank(request.monster, request.hd), monstats, &monstats2);
    let anim_bytes = read(ANIMDATA)?;
    let animdata = animdata_records(&anim_bytes)?;
    kind.hit_frames = hit_frames_from_animdata(&kind, &animdata).0;
    kind.clip_seconds.push((request.action.clip().into(), duration));
    kind_skills(&mut kind, monstats, skills?, &monseq, missiles?);
    let action = kind.skills.iter().find(|s| s.skill_id == i32::from(request.id) && s.mode_cell == request.mode && s.mode == Some(request.action))
        .ok_or_else(|| format!("{} skill {}: action and source mode do not resolve", request.monster, request.id))?;
    let frames = action.action.ok_or("source cast is missing its action frame")?;
    let release = match clock {
        CastClock::ClipPhase => kind.cast_action_seconds(action),
        CastClock::ClassicCast => {
            if request.mode != "SC" || request.action != UnitMode::Cast {
                return Err("the original base cast clock requires the SC mode".into());
            }
            let cof = animdata_key(&kind.code, request.action, &kind.base_w);
            let original = read_animdata(&anim_bytes, &cof)?;
            if original.frames != frames.1 || original.events.as_slice() != [(frames.0, 2)] {
                return Err(format!("{cof}: expected one classic cast action event"));
            }
            event_tick(frames.0, original.speed).map(|tick| tick as f32 / CLASSIC_HZ)
        }
    };
    let launch_s = release.filter(|t| t.is_finite() && *t >= 0.0 && *t < duration)
        .ok_or("source cast action falls outside its authored clip")?;
    Ok((action.slot, frames, launch_s))
}
