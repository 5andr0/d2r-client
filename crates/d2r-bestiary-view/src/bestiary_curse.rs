//! Original monster curse sources and the isolated target/emitter contract.

use d2r_game::missile_unit_hit::eval_skill_calc;
use d2r_render::map_actor::ActorSet;
use d2r_render::map_monsters::kind_from_tables;
use d2r_render::map_particles::cast::{MISSILES_JSON, MISSILES_TXT, hd_missile, int};
use d2r_render::map_particles::castapi::{
    castoverlay::{OVERLAY_TXT, overlay_program},
    curse::STATES_TXT,
    curse_client::CurseClient,
    diabclip::{clip_fx, part_model},
    diabskills::{ANIMDATA, read_animdata, event_tick},
};
use d2r_render::map_particles::diablo::CLASSIC_HZ;
use d2r_render::map_units::UnitKind;

use super::{MONSTATS, MONSTATS2_TXT, Read, SKILLS_TXT, cell, find, installed_skill_clip, installed_state_machine, json_of, tsv_rows};

const DEFENSE: u16 = 309;
const BLOOD_MANA: u16 = 310;
const AMPLIFY: u16 = 66;
const WEAKEN: u16 = 72;
const DECREPIFY: u16 = 87;
pub(in crate::bestiary_view) const MON_CURSE: u16 = 212;
// Installed server do 112 selects one of these skills from its caster seed.
const KNIGHT_STATES: [u16; 5] = [AMPLIFY, WEAKEN, 82, DECREPIFY, 91];

fn knight_rig(monster: &str) -> bool {
    matches!(monster, "doomknight3" | "dkmag1" | "dkmag2" | "dkmag3")
}

#[path = "bestiary_curse/clock.rs"]
mod clock;
use clock::Clock;

#[path = "bestiary_curse_fx.rs"]
pub(in crate::bestiary_view) mod fx;

pub(in crate::bestiary_view) fn slot(monster: &str, id: u16) -> Option<u8> {
    if monster == "summoner" { return (id == WEAKEN).then_some(5); }
    if knight_rig(monster) {
        return match id { DECREPIFY => Some(4), MON_CURSE => Some(6), _ => None };
    }
    let (_, _, defense_slot) = rig(monster)?;
    match id {
        DEFENSE => Some(defense_slot),
        BLOOD_MANA => Some(defense_slot + 1),
        // Installed picker rows on the same caster mode as their Defense Curse: succubuswitch1-9
        // Skill1/Skill2 (S2) and baalthrone Skill1 (S3). load_variant checks name, mode and level.
        AMPLIFY if witch(monster) => Some(1),
        WEAKEN if witch(monster) => Some(2),
        DECREPIFY if monster == "baalthrone" => Some(1),
        _ => None,
    }
}

fn witch(monster: &str) -> bool {
    super::succubus::rig(monster) == Some("succubuswitch1")
}

/// Bound the generic S2 showcase to the two installed living-player curse routes.
pub(in crate::bestiary_view) fn generic_s2_slots(monster: &str) -> Option<[(u16, u8); 2]> {
    super::succubus::rig(monster)?;
    Some([(DEFENSE, slot(monster, DEFENSE)?), (BLOOD_MANA, slot(monster, BLOOD_MANA)?)])
}

fn rig(monster: &str) -> Option<(&'static str, &'static str, u8)> {
    match monster {
        "baalthrone" => Some(("baalthrone", "S3", 3)),
        "baalcrab" | "uberbaal" => Some(("baalcrab", "S3", 6)),
        "baalclone" => Some(("baalclone", "S3", 6)),
        _ => super::succubus::rig(monster).map(|hd| (hd, "S2", 3)),
    }
}

#[derive(Clone, Copy)]
pub(in crate::bestiary_view) struct CurseTarget {
    pub position_hd: [f32; 3],
    /// Current head mount minus its neutral reference, in the same world as the root.
    pub head_shift_hd: [f32; 3],
    pub yaw: f32,
    pub alive: bool,
    pub hostile: bool,
    pub can_be_attacked: bool,
    pub valid_target: bool,
    pub targetable: bool,
}

impl CurseTarget {
    // AuraFilter 3 admits living players and monsters. Server do 30 checks
    // target flags and hostility for either type.
    fn eligible(self) -> bool {
        self.alive && self.hostile && self.can_be_attacked && self.valid_target && self.targetable
    }

    fn state_anchor(self) -> [f32; 3] {
        // The overlay programs already include their original height above the root.
        std::array::from_fn(|i| self.position_hd[i] + self.head_shift_hd[i])
    }
}

struct CurseEffect {
    program: String,
    offset: [f32; 3],
    hard_kill: bool,
}

struct CurseFlash {
    effect: CurseEffect,
    joint: usize,
    time_s: f64,
    life_s: f64,
}

struct ObjectPulse {
    program: String,
    model: String,
    time_s: f64,
    life_s: f64,
    hard_kill: bool,
}

fn summoner_pulse(timeline: &serde_json::Value, clip: &str, entity: &serde_json::Value, rate: f32) -> Result<ObjectPulse, String> {
    let (events, _) = clip_fx(timeline, clip)?;
    let [event] = events.as_slice() else { return Err("expected one original Summoner object effect".into()); };
    if event.kind != "SpawnObjectEffect" || event.bone != "torso" || event.withheld().is_some()
        || !event.time.is_finite() || event.time < 0.0 || !event.duration.is_finite() || event.duration <= 0.0
    {
        return Err("original Summoner object effect layout differs".into());
    }
    let model = part_model(entity, &event.bone).ok_or("missing original Summoner torso model")?;
    Ok(ObjectPulse { program: event.program.clone(), model, time_s: f64::from(event.time / rate),
        life_s: f64::from(event.duration / rate), hard_kill: event.hard_kill })
}

/// The Baal throne curse flash event of `clip`, its authored translation (in the `necklace` orientation bone's
/// frame) and its active clip seconds.
pub(in crate::bestiary_view) fn flash_event(timeline: &serde_json::Value, clip: &str)
    -> Result<(d2r_render::map_particles::castapi::diabclip::ClipFx, [f32; 3], f32), String>
{
    let (mut events, duration) = clip_fx(timeline, clip)?;
    let (Some(event), None) = (events.pop(), events.pop()) else { return Err("Baal throne curse requires its single original flash".into()); };
    let record = &timeline["timelines"][clip]["animationEvents"][0];
    let params: std::collections::BTreeMap<_, _> = record["eventParams"].as_array().into_iter().flatten()
        .filter_map(|p| Some((p["parameterName"].as_str()?, &p["value"]))).collect();
    // clip_fx reads a finite translationOffset into translation_offset; only the orientation bone stays unported.
    if event.kind != "SpawnVFX" || event.unported != ["orientationBoneName"]
        || event.bone != "necklace" || event.program.is_empty() || params.get("orientationBoneName").and_then(|p| p.as_str()) != Some(&event.bone)
        || params.get("attachToEntity").and_then(|p| p.as_bool()) != Some(true)
        || params.get("attachToDeadBody").and_then(|p| p.as_bool()) != Some(false)
    {
        return Err("original Baal throne curse attachment layout differs".into());
    }
    let authored = params.get("translationOffset").ok_or("missing original Baal throne curse translation")?;
    let offset = ["x", "y", "z"].map(|axis| authored[axis].as_f64().unwrap_or(f64::NAN) as f32);
    let active = if event.duration > 0.0 { event.duration } else { duration - event.time };
    if !active.is_finite() || active <= 0.0 || !offset.iter().all(|v| v.is_finite()) || event.translation_offset != offset {
        return Err("invalid original Baal throne curse flash duration or offset".into());
    }
    Ok((event, offset, active))
}

fn necklace_flash(timeline: &serde_json::Value, clip: &str, actor: &ActorSet, rate: f32) -> Result<CurseFlash, String> {
    let (event, offset, active) = flash_event(timeline, clip)?;
    let joint = actor.bone_index(&event.bone).ok_or("missing original Baal throne necklace joint")?;
    Ok(CurseFlash { effect: CurseEffect { program: event.program.clone(), offset, hard_kill: event.hard_kill }, joint,
        time_s: f64::from(event.time / rate), life_s: f64::from(active / rate) })
}

fn missile_effect(read: Read<'_>, map: &serde_json::Value, missile: &str, source_filter: &str) -> Result<CurseEffect, String> {
    let entity = hd_missile(map, missile).ok_or_else(|| format!("missing original {missile} entity"))?;
    let key = format!("data/hd/missiles/{entity}.json");
    let mut def = json_of(read, &key)?;
    let entities = def.get_mut("entities").and_then(|v| v.as_array_mut()).ok_or_else(|| format!("{key}: missing entities"))?;
    // The empty string is the authored default, distinct from a missing filter.
    // These missile definitions have already been resolved by the curse profile,
    // so consume only the exact selector before the context-free overlay parser.
    entities.retain(|e| {
        let Some(parts) = e["components"].as_array() else { return false };
        parts.iter().any(|c| c["type"] == "VfxDefinitionComponent")
            && parts.iter().any(|c| c["type"] == "UnitSourceSkillFilterComponent" && c["sourceSkill"] == source_filter)
    });
    let [selected] = entities.as_mut_slice() else {
        return Err(format!("{key}: expected one curse missile entity for {source_filter:?}"));
    };
    let components = selected["components"].as_array_mut().ok_or_else(|| format!("{key}: missing components"))?;
    if components.iter().filter(|c| c["type"] == "UnitSourceSkillFilterComponent").count() != 1
        || components.iter().filter(|c| c["type"] == "VfxDefinitionComponent").count() != 1
    {
        return Err(format!("{key}: expected one source skill filter and one curse missile effect"));
    }
    components.retain(|c| c["type"] != "UnitSourceSkillFilterComponent");
    let (program, offset, hard_kill) = overlay_program(&def, &key)?;
    if hard_kill {
        return Err(format!("{key}: original soft missile owner lifecycle differs"));
    }
    Ok(CurseEffect { program, offset, hard_kill })
}

fn state_overlay(read: Read<'_>, overlays: &[std::collections::BTreeMap<String, String>], name: &str,
    id: i32) -> Result<CurseEffect, String>
{
    let row = find(overlays, "overlay", name).ok_or("missing original state overlay")?;
    let folder = cell(row, "Character").to_ascii_lowercase();
    if int(row, "*ID") != Some(id) || folder.is_empty() {
        return Err(format!("{name}: original overlay row differs"));
    }
    let path = format!("data/hd/overlays/{folder}/{name}.json");
    let (program, offset, hard_kill) = overlay_program(&json_of(read, &path)?, &path)?;
    Ok(CurseEffect { program, offset, hard_kill })
}

pub(in crate::bestiary_view) struct CurseCast {
    pub slot: u8,
    pub clip: String,
    id: u16,
    clock: Clock,
    action_s: f64,
    clip_duration: f32,
    clip_rate: f32,
    state_frames: u32,
    state_modifier: CurseState,
    client: CurseClient,
    cast: CurseEffect,
    area: CurseEffect,
    overlay: CurseEffect,
    application: Option<CurseEffect>,
    flash: Option<CurseFlash>,
    pulse: Option<ObjectPulse>,
    start_sound: Option<String>,
    state_sound: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CurseState {
    Defense { armor_percent: i32 },
    BloodMana { remove_below_life: i32 },
    Amplify { damage_resist: i32 },
    Weaken { damage_percent: i32 },
    Decrepify { velocity_percent: i32 },
    Knight { skill: u16 },
}

impl CurseCast {
    pub(in crate::bestiary_view) fn load(read: Read<'_>, monster: &str, id: u16, entity: &str, actor: &ActorSet) -> Result<Self, String> {
        Self::load_variant(read, monster, id, id, entity, actor)
    }

    fn load_variant(read: Read<'_>, monster: &str, id: u16, selected: u16, entity: &str, actor: &ActorSet) -> Result<Self, String> {
        let slot = slot(monster, id).ok_or("no implemented monster curse slot")?;
        let (name, area_name, area_id, source_filter, start_sound) = match id {
            DEFENSE => ("Defense Curse", "curseeffectred", 142, "", ""),
            BLOOD_MANA => ("Blood Mana", "curseeffectred", 142, "Blood Mana", ""),
            AMPLIFY => ("Amplify Damage", "curseamplifydamage", 181, "", "necromancer_curse_cast"),
            WEAKEN => ("Weaken", "curseweaken", 183, "", "necromancer_curse_cast"),
            DECREPIFY => ("Decrepify", "cursedecrepify", 189, "", "necromancer_curse_cast"),
            MON_CURSE if KNIGHT_STATES.contains(&selected) => ("MonCurseCast", "curseeffectred", 142, "", ""),
            _ => return Err("no original curse profile".into()),
        };
        let (state_name, state_id, overlay_id, state_sound, hit) = match selected {
            DEFENSE => ("defense_curse", 113, 222, "", ""),
            BLOOD_MANA => ("blood_mana", 114, 223, "", ""),
            66 => ("amplifydamage", 9, 128, "necromancer_amplifydamage", "curse_hit"),
            WEAKEN => ("weaken", 19, 130, "necromancer_weaken", "curse_hit"),
            82 => ("lifetap", 58, 134, "necromancer_reversevampire", "curse_hit"),
            DECREPIFY => ("decrepify", 60, 136, "necromancer_decrepify", "curse_hit"),
            91 => ("lowerresist", 61, 137, "", "curse_hit"),
            _ => return Err("no original curse target state".into()),
        };
        let (hd, mode, _) = match id {
            WEAKEN if monster == "summoner" => ("summoner", "SC", slot),
            DECREPIFY | MON_CURSE if knight_rig(monster) => ("doomknight3", "S2", slot),
            _ => rig(monster).ok_or("missing original curse caster rig")?,
        };
        if entity.rsplit('/').next().and_then(|file| file.strip_suffix(".json")) != Some(hd) {
            return Err(format!("{monster}: expected original {hd} curse rig"));
        }
        let monstats = read(MONSTATS)?;
        let monsters = tsv_rows(&monstats);
        let caster = find(&monsters, "Id", monster).ok_or("missing original curse caster row")?;
        if cell(caster, &format!("Skill{slot}")) != name || cell(caster, &format!("Sk{slot}mode")) != mode {
            return Err(format!("{monster}: original {name} picker slot or mode differs"));
        }
        let level = int(caster, &format!("Sk{slot}lvl")).filter(|level| *level > 0).ok_or("missing original curse level")?;
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let skill = find(&skills, "skill", name).ok_or("missing original curse skill")?;
        let selected_skill = find(&skills, "*Id", &selected.to_string()).ok_or("missing selected original curse state skill")?;
        let missiles = tsv_rows(&read(MISSILES_TXT)?);
        let client = CurseClient::from_rows(skill, &missiles, level)?;
        let (server, filter) = if id == MON_CURSE { (112, 0) } else { (30, 3) };
        if int(skill, "*Id") != Some(i32::from(id)) || client.server_do != server || client.aura_filter != filter
            || client.area.name != area_name || client.area.id != area_id
            || cell(selected_skill, "auratargetstate") != state_name || cell(skill, "stsound") != start_sound
            || ["dosound", "stsoundclass"].into_iter().any(|column| !cell(skill, column).is_empty())
            || !matches!(cell(skill, "stsounddelay"), "" | "0")
        {
            return Err(format!("{name}: original client or server dispatch differs"));
        }
        let params = std::array::from_fn(|i| int(selected_skill, &format!("Param{}", i + 1)).unwrap_or_default());
        let formula = |key| eval_skill_calc(cell(selected_skill, key), &params, level, &|_| None);
        let state_frames = u32::try_from(formula("auralencalc")?).map_err(|_| "invalid original state lifetime")?;
        if state_frames == 0 {
            return Err("missing original state lifetime".into());
        }
        let states = tsv_rows(&read(STATES_TXT)?);
        let state = find(&states, "state", state_name).ok_or("missing original curse state")?;
        if int(state, "*ID") != Some(state_id) || int(state, "curse") != Some(1)
            || cell(state, "castoverlay") != hit || cell(state, "onsound") != state_sound
        {
            return Err(format!("{state_name}: original state layout differs"));
        }
        let state_modifier = match (id, cell(skill, "aurastat1"), cell(state, "stat")) {
            (DEFENSE, "skill_armor_percent", "skill_armor_percent") => {
                let armor_percent = formula("aurastatcalc1")?;
                if armor_percent >= 0 { return Err("expected original Defense Curse armor reduction".into()); }
                CurseState::Defense { armor_percent }
            }
            (BLOOD_MANA, "", "") if params[4] > 0 => CurseState::BloodMana { remove_below_life: params[4] },
            (AMPLIFY, "damageresist", "damageresist") => {
                let damage_resist = formula("aurastatcalc1")?;
                if damage_resist >= 0 { return Err("expected original Amplify Damage resistance reduction".into()); }
                CurseState::Amplify { damage_resist }
            }
            (WEAKEN, "damagepercent", "damagepercent") => {
                let damage_percent = formula("aurastatcalc1")?;
                if damage_percent >= 0 { return Err("expected original Weaken damage reduction".into()); }
                CurseState::Weaken { damage_percent }
            }
            (DECREPIFY, "velocitypercent", "skill_decrepify") => {
                let velocity_percent = formula("aurastatcalc1")?;
                if velocity_percent >= 0 { return Err("expected original Decrepify speed reduction".into()); }
                CurseState::Decrepify { velocity_percent }
            }
            (MON_CURSE, _, _) => CurseState::Knight { skill: selected },
            _ => return Err(format!("{state_name}: original curse stat route differs")),
        };
        let overlays = tsv_rows(&read(OVERLAY_TXT)?);
        let overlay = state_overlay(read, &overlays, cell(state, "overlay1"), overlay_id)?;
        let application = (!hit.is_empty()).then(|| state_overlay(read, &overlays, hit, 69)).transpose()?;
        let missile_map = json_of(read, MISSILES_JSON)?;
        let cast = missile_effect(read, &missile_map, &client.cast.name, source_filter)?;
        let area = missile_effect(read, &missile_map, &client.area.name, source_filter)?;

        let clip = installed_skill_clip(read, entity, id, mode)?;
        let states_path = installed_state_machine(read, entity)?;
        let (folder, _) = states_path.rsplit_once('/').ok_or("invalid curse caster state path")?;
        let timeline = json_of(read, &format!("{folder}/animation/combined.timelines"))?;
        if !matches!(monster, "baalthrone" | "summoner") && timeline["timelines"][&clip]["animationEvents"].as_array().is_some_and(|events| !events.is_empty()) {
            return Err(format!("{monster}: original {clip} has additional authored events"));
        }
        let clip_duration = actor.duration(&clip).map_err(|e| e.to_string())?;
        let monstats = std::str::from_utf8(&monstats).map_err(|e| e.to_string())?;
        let monstats2 = String::from_utf8(read(MONSTATS2_TXT)?).map_err(|e| e.to_string())?;
        let (kind, _) = kind_from_tables(UnitKind::blank(monster, hd), monstats, &monstats2);
        let cof = format!("{}{mode}{}", kind.code, kind.base_w);
        let anim = read_animdata(&read(ANIMDATA)?, &cof)?;
        // Both event tags mark the action frame for all four Baal S3 modes.
        let [(action, 1 | 2)] = anim.events.as_slice() else { return Err(format!("{monster}: expected one original curse action in {cof}")); };
        if anim.speed == 0 || anim.frames == 0 || *action >= anim.frames || clip_duration <= 0.0 {
            return Err(format!("{monster}: invalid original curse clip clock {cof}"));
        }
        let clip_rate = anim.speed as f32 / 256.0;
        let clock = if knight_rig(monster) { Clock::Knight } else { Clock::Clip };
        let action_s = if let Clock::Knight = clock {
            f64::from(event_tick(*action, anim.speed).ok_or("invalid original Knight cast tick")?) / f64::from(CLASSIC_HZ)
        } else {
            f64::from(clip_duration / clip_rate) * f64::from(*action) / f64::from(anim.frames)
        };
        let flash = (monster == "baalthrone").then(|| necklace_flash(&timeline, &clip, actor, clip_rate)).transpose()?;
        let pulse = (id == WEAKEN && monster == "summoner").then(|| summoner_pulse(&timeline, &clip, &json_of(read, entity)?, clip_rate)).transpose()?;
        Ok(Self { slot, clip, id, clock, action_s, clip_duration, clip_rate, state_frames, state_modifier, client, cast, area, overlay,
            application, flash, pulse, start_sound: (!start_sound.is_empty()).then(|| start_sound.into()),
            state_sound: (!state_sound.is_empty()).then(|| state_sound.into()) })
    }

    fn period(&self) -> f64 {
        self.action_s + f64::from(self.state_frames) / f64::from(CLASSIC_HZ)
    }

    pub(in crate::bestiary_view) fn actor_pose(&self, elapsed: f64) -> super::CastPose {
        super::CastPose::at(self.clock.fixed(elapsed, self.period()).1, self.clip_duration / self.clip_rate, self.clip_duration)
    }

    #[cfg(test)]
    pub(in crate::bestiary_view) fn pose_seconds(&self, elapsed: f64) -> f32 {
        (self.clock.fixed(elapsed, self.period()).1 as f32 * self.clip_rate).min((self.clip_duration - 0.0001).max(0.0))
    }

    pub(in crate::bestiary_view) fn necklace_mount(&self) -> Option<(usize, [f32; 3])> {
        self.flash.as_ref().map(|flash| (flash.joint, flash.effect.offset))
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path};

    use d2r_particles::pvm::EffectProgram;

    use super::*;

    #[test]
    fn curse_living_player_target_rejects_each_missing_source_flag() {
        let target = CurseTarget { position_hd: [0.0, 0.0, 14.0], head_shift_hd: [0.0; 3], yaw: 0.0, alive: true, hostile: true,
            can_be_attacked: true, valid_target: true, targetable: true };
        assert!(target.eligible());
        for rejected in [CurseTarget { alive: false, ..target }, CurseTarget { hostile: false, ..target },
            CurseTarget { can_be_attacked: false, ..target }, CurseTarget { valid_target: false, ..target },
            CurseTarget { targetable: false, ..target }]
        {
            assert!(!rejected.eligible());
        }
    }

    #[test]
    fn curse_witch_and_throne_picker_slots() {
        for n in 1..=9 {
            let witch = format!("succubuswitch{n}");
            assert_eq!([AMPLIFY, WEAKEN, DEFENSE, BLOOD_MANA, DECREPIFY].map(|id| slot(&witch, id)),
                [Some(1), Some(2), Some(3), Some(4), None]);
            assert_eq!(generic_s2_slots(&witch), Some([(DEFENSE, 3), (BLOOD_MANA, 4)]));
        }
        for n in 1..=8 {
            assert_eq!([AMPLIFY, WEAKEN].map(|id| slot(&format!("succubus{n}"), id)), [None, None]);
        }
        assert_eq!([DECREPIFY, DEFENSE, BLOOD_MANA, AMPLIFY, WEAKEN].map(|id| slot("baalthrone", id)),
            [Some(1), Some(3), Some(4), None, None]);
        for baal in ["baalcrab", "baalclone", "uberbaal"] {
            assert_eq!(slot(baal, DECREPIFY), None);
        }
        assert_eq!([WEAKEN, AMPLIFY].map(|id| slot("summoner", id)), [Some(5), None]);
        for knight in ["doomknight3", "dkmag1", "dkmag2", "dkmag3"] {
            assert_eq!([DECREPIFY, MON_CURSE, AMPLIFY, WEAKEN].map(|id| slot(knight, id)), [Some(4), Some(6), None, None]);
        }
    }

    #[test]
    #[ignore = "requires the original succubuswitch and Baal throne rigs, timelines and tables"]
    fn installed_curse_witch_and_throne_extension_sources() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        let witch = crate::bestiary_view::load_preview_actor(repo, "succubuswitch1", None, None, &wgpu::Limits::default()).unwrap();
        for n in 1..=9 {
            let monster = format!("succubuswitch{n}");
            // Level 3 on every row: ln34 = Param3 + 2 * Param4; Amplify -par5, Weaken ln56.
            for (id, slot, area, frames, state) in [(AMPLIFY, 1, 181, 350, CurseState::Amplify { damage_resist: -100 }),
                (WEAKEN, 2, 183, 470, CurseState::Weaken { damage_percent: -35 })]
            {
                let cast = CurseCast::load(&read, &monster, id, &witch.entity_path, &witch.set).unwrap();
                assert_eq!((cast.slot, cast.clip.as_str(), cast.clip_rate, cast.state_frames, cast.state_modifier),
                    (slot, "skill2", 0.5, frames, state));
                assert_eq!((cast.client.area.id, cast.client.cast.lifetime_ticks, cast.client.area.lifetime_ticks), (area, 20, 20));
                assert!(cast.flash.is_none() && cast.pulse.is_none() && cast.application.is_some());
                assert!((cast.action_s / f64::from(cast.clip_duration / cast.clip_rate) - 5.0 / 8.0).abs() < 1e-6);
                assert_eq!(cast.start_sound.as_deref(), Some("necromancer_curse_cast"));
                println!("BE1 curse witch {monster} id={id} slot={slot} action={:.6} state_ticks={frames}", cast.action_s);
            }
        }
        let throne = crate::bestiary_view::load_preview_actor(repo, "baalthrone", None, None, &wgpu::Limits::default()).unwrap();
        let cast = CurseCast::load(&read, "baalthrone", DECREPIFY, &throne.entity_path, &throne.set).unwrap();
        // Level 5: ln34 = 100 + 4 * 15; velocity par5.
        assert_eq!((cast.slot, cast.clip.as_str(), cast.clip_duration, cast.clip_rate, cast.state_frames, cast.state_modifier),
            (1, "skill3", 1.0, 1.0, 160, CurseState::Decrepify { velocity_percent: -50 }));
        assert_eq!(cast.client.area.id, 189);
        assert!((cast.action_s - 14.0 / 23.0).abs() < 1.0e-6 && cast.pulse.is_none());
        let flash = cast.flash.as_ref().unwrap();
        assert_eq!(flash.effect.offset, [1.0, 2.0, 0.0]);
        assert!(!flash.effect.hard_kill && (flash.time_s - 0.466666758).abs() < 1.0e-6);
        println!("BE1 curse throne Decrepify slot=1 action={:.6} necklace={}", cast.action_s, flash.effect.program);
    }

    #[test]
    #[ignore = "requires the original installed monster curse programs, rigs and tables"]
    fn installed_curse_monster_sources() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let mut programs = BTreeSet::new();
        for (hd, aliases, rate) in [("succubus1", "succubus", 1.0), ("succubuswitch1", "succubuswitch", 0.5)] {
            let actor = crate::bestiary_view::load_preview_actor(Path::new(&repo), hd, None, None, &wgpu::Limits::default()).unwrap();
            for n in 1..=if aliases == "succubus" { 8 } else { 9 } {
                let monster = format!("{aliases}{n}");
                for (id, slot, hard) in [(DEFENSE, 3, false), (BLOOD_MANA, 4, true)] {
                    let cast = CurseCast::load(&read, &monster, id, &actor.entity_path, &actor.set).unwrap();
                    let (lifetime, armor) = match n { 1 | 2 => (200, -50), 3 | 4 => (275, -55), _ => (350, -60) };
                    assert_eq!((cast.slot, cast.clip_rate, cast.state_frames, cast.client.cast.lifetime_ticks, cast.client.area.lifetime_ticks), (slot, rate, lifetime, 20, 20));
                    assert_eq!(cast.state_modifier, if id == DEFENSE { CurseState::Defense { armor_percent: armor } }
                        else { CurseState::BloodMana { remove_below_life: 40 } });
                    assert_eq!(cast.clip, "skill2");
                    assert!((cast.action_s / f64::from(cast.clip_duration / rate) - 5.0 / 8.0).abs() < 1e-6);
                    assert_eq!(cast.client.wave_ticks().collect::<Vec<_>>(), [0, 3, 6]);
                    assert_eq!((cast.client.drop_radius_subtiles(), cast.overlay.hard_kill), (2, hard));
                    assert_eq!([cast.cast.offset, cast.area.offset, cast.overlay.offset], [[0.0, 4.0, 0.5], [0.0, 3.0, 0.0], [0.0; 3]]);
                    assert_eq!(cast.client.cast_velocity, 3);
                    if monster == "succubus1" && id == DEFENSE {
                        let mut seed = d2r_render::map_units::D2Seed { lo: 1, hi: 666 };
                        assert_eq!(cast.client.drop_cells(&mut seed), [[0, -1], [0, 0], [1, 0], [0, 1], [0, 2]]);
                        assert_eq!(cast.client.drop_cells(&mut seed), [[0, -1], [-2, 0], [0, 0], [2, 0], [0, 2]]);
                    }
                    println!("BE5 curse source {monster} skill={id} slot={slot} action={:.6} state_ticks={lifetime} hard={hard}", cast.action_s);
                    for effect in [&cast.cast, &cast.area, &cast.overlay] {
                        if programs.insert(effect.program.clone()) {
                            let program = EffectProgram::bind(&read(&effect.program).unwrap()).unwrap();
                            assert!(program.reference_stubs.is_empty());
                            println!("BE5 curse source program={} stubs={:?}", effect.program, program.reference_stubs);
                        }
                    }
                }
            }
        }
        assert_eq!(programs.len(), 6);
    }

    #[test]
    #[ignore = "requires the original Baal enemy state machines, rigs and alternate mappings"]
    fn installed_curse_baal_route_evidence() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        for (monster, hd, slots, action) in [("baalthrone", "baalthrone", [3, 4], 14), ("baalcrab", "baalcrab", [6, 7], 13),
            ("baalclone", "baalclone", [6, 7], 13), ("uberbaal", "baalcrab", [6, 7], 13)]
        {
            let actor = crate::bestiary_view::load_preview_actor(repo, hd, None, None, &wgpu::Limits::default()).unwrap();
            for (slot, id) in [(slots[0], DEFENSE), (slots[1], BLOOD_MANA)] {
                let cast = CurseCast::load(&read, monster, id, &actor.entity_path, &actor.set).unwrap();
                assert_eq!(cast.slot, slot);
                assert_eq!(cast.clip, "skill3");
                assert_eq!((cast.clip_duration, cast.clip_rate, cast.state_frames), (1.0, 1.0, 350));
                assert!((cast.action_s - f64::from(action) / 23.0).abs() < 1.0e-6);
                assert_eq!(cast.flash.is_some(), monster == "baalthrone");
                if let Some(flash) = &cast.flash {
                    let program = EffectProgram::bind(&read(&flash.effect.program).unwrap()).unwrap();
                    assert!(program.reference_stubs.is_empty());
                    assert_eq!(flash.effect.offset, [1.0, 2.0, 0.0]);
                    assert!(!flash.effect.hard_kill && (flash.time_s - 0.466666758).abs() < 1.0e-6);
                    assert_ne!(actor.set.pose_matrices(&cast.clip, flash.time_s as f32).unwrap().world[flash.joint],
                        actor.set.pose_matrices(&cast.clip, (flash.time_s + flash.life_s - 0.02) as f32).unwrap().world[flash.joint]);
                    println!("BE5 curse Baal necklace id={id} path={} profile={:?}", flash.effect.program, program.probe_host_functions);
                }
                println!("BE5 curse Baal source {monster} id={id} slot={slot} clip={} action={:.6}", cast.clip, cast.action_s);
            }
        }
    }
}
