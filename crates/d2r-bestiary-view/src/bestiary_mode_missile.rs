//! Plain monster missile attacks (monster-fx3, 2026-12-11): an attack mode whose monstats column
//! names a missile (`MissA1` for A1, `MissA2` for A2) launches that missiles.txt row at the mode's
//! action frame. The skill census never lists these attacks because no skill slot carries them,
//! so the Bestiary played the attack clip with no missile.
//!
//! As in `map_monster_missile`, aim the missile from the monster toward its target.
//! A mode without a missile uses a melee hit. D2R parity remains unverified.
//!
//! The Bestiary hosts each family through an accepted preview of the same rig or missile shape:
//! - a model-only HD entity (the arrow and javelin models) plays through the Quick Strike / MonBow
//!   arrow preview (`bestiary_arrow`): the model leaves at the clip's AnimationReleasePoint;
//! - an entity with a particle program plays through the reused missile preview
//!   (`bestiary_reuse`): the program, its model (if any) and the contact children of the row.
//!
//! The program of a plain monster missile is selected as the gameplay monster missile plans
//! (`plans`) select it: the row name stands for the source skill, so an entity entry passes
//! only without a source-skill filter or with the default (empty) filter.
//!
//! Families: the corrupt rogue archers (cr_archer1..5), the skeleton archers (sk_archer1..6, 8,
//! 10, 11), the four skeleton mage families, the sand maggots and their queens, the fetish
//! blowgunners and the slingers (javelin rows).
//!
//! mode-missile (2026-12-12) adds the families withheld at monster-fx3:
//! - the ice_arrow archers sk_archer7 and 9: the entity has no TrackReleasePoint, so the flight
//!   and its model start at the unit origin plus the entity offset (the gameplay cast and
//!   modelmissile rule for a flight without one) at the attack1 AnimationReleasePoint time;
//! - Quill Rats quillrat1..8 (spike1..6) fire one spike per attack. All three extra-spike
//!   counts in monstats (`aip3`, `aip3(N)` and `aip3(H)`) are empty for every row.
//! - the clips with one bone-attached SpawnVFX event: the Afflicted family bighead1..10 A2
//!   (fx_bighead1_attack2 on nose_M_JNT) and the Hollow Ones unraveler1..9 A2
//!   (fx_poison_greater_mummy_breath on tongue_main_01_M_JNT). The event plays at its authored
//!   time on its socket with the socket rotation (gameplay monfx clip rule, attachToEntity
//!   true); a zero authored duration is a natural one-shot (accepted Summoner Glacial Spike rule).
//!
//! - the Water Watcher heads tentaclehead1..3 A1 (tentaclegoo): their attack1 clip spawns
//!   FX_tentacle_splash on root (plane-aligned mode-5 FastLit Diablo_Uber billboards on layers 1
//!   and 3 plus a mode-5 FastLit atlas on layer 6), admitted by both the prepared and direct
//!   particle packs with original `plane_lit` vertex normals/tangents.
//!
//! - the potion slingers slinger5 and 6 (`pantherpotorange` / `pantherpotgreen`, rig `slinger5`):
//!   both rows use `pCltDoFunc = 1` (straight basic flight; any client-side HD lob arc remains
//!   UNRESOLVED) with `TrackReleasePoint` `0.1 s` from `L_weapon_attach`. `pantherpotorange` runs
//!   client hit 3 (`CltHitSubMissile1 = explodingarrowexp`, children 2 and 3 empty).
//!   `pantherpotgreen` runs client hit 28 (`cHitPar1 = 1`, `CltHitSubMissile1 = rancidgascloud`),
//!   spawning the 8 compass clouds from classic `MISSMODE_CreatePantherPotGreenSubmissiles`
//!   (D2MOO `MissMode.cpp`, `nVelocity = Param1 << 7` with `75 / 100` velocity scaling; D2R parity
//!   HYPOTHESIS; secondary `poisonpuff` sub-spawns not hosted).
//! "Gorebelly" (blunderbore2) has no monstats missile.

use d2r_render::map_actor::ActorSet;
use d2r_render::map_avatar::MONSTATS2_TXT;
use d2r_render::map_monsters::kind_from_tables;
use d2r_render::map_particles::castapi::diabskills::ANIMDATA;
use d2r_render::map_units::{UnitKind, UnitMode, animdata_records, hit_frames_from_animdata};

use super::{MONSTATS, Read, json_of};

/// Off switch: `D2R_BESTIARY_MODE_MISSILE=0` plays the attack clips without a missile, as before.
pub(in crate::bestiary_view) const OFF_ENV: &str = "D2R_BESTIARY_MODE_MISSILE";

fn on() -> bool {
    std::env::var(OFF_ENV).map_or(true, |value| value.trim() != "0")
}

/// Which accepted preview plays the missile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::bestiary_view) enum Host {
    /// Model-only entity: the arrow preview (`bestiary_arrow`).
    Arrow,
    /// Entity with a particle program: the reused missile preview (`bestiary_reuse`).
    Reuse,
}

/// One hosted plain mode missile attack of a monstats class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::bestiary_view) struct ModeMissile {
    /// The picker mode token (`A1` / `A2`).
    pub mode: &'static str,
    pub action: UnitMode,
    /// The installed HD rig of the family.
    pub rig: &'static str,
    /// The preview's label (logs, deferred render name).
    pub label: &'static str,
}

impl ModeMissile {
    /// The monstats column that names the missile of this mode.
    pub(in crate::bestiary_view) fn column(&self) -> &'static str {
        if self.action == UnitMode::Attack2 { "MissA2" } else { "MissA1" }
    }
}

const A1: (&str, UnitMode) = ("A1", UnitMode::Attack1);
const A2: (&str, UnitMode) = ("A2", UnitMode::Attack2);

/// (monstats ids, mode, rig, label).
const FAMILIES: [(&[&str], (&str, UnitMode), &str, &str); 15] = [
    (&["cr_archer1", "cr_archer2", "cr_archer3", "cr_archer4", "cr_archer5"], A1, "cr_archer1", "Corrupt archer arrow"),
    (&["sk_archer1", "sk_archer2", "sk_archer3", "sk_archer4", "sk_archer5", "sk_archer6", "sk_archer8", "sk_archer10", "sk_archer11"],
        A1, "sk_archer1", "Skeleton archer arrow"),
    (&["sk_archer7", "sk_archer9"], A1, "sk_archer1", "Skeleton archer ice arrow"),
    (&["skmage_cold1", "skmage_cold2", "skmage_cold3", "skmage_cold4", "skmage_cold5", "skmage_cold6"], A1, "skmage_cold1", "Skeleton mage cold bolt"),
    (&["skmage_fire1", "skmage_fire2", "skmage_fire3", "skmage_fire4", "skmage_fire5", "skmage_fire6", "skmage_fire7"],
        A1, "skmage_fire1", "Skeleton mage fire bolt"),
    (&["skmage_ltng1", "skmage_ltng2", "skmage_ltng3", "skmage_ltng4", "skmage_ltng5", "skmage_ltng6", "skmage_ltng7"],
        A1, "skmage_ltng1", "Skeleton mage charged bolt"),
    (&["skmage_pois1", "skmage_pois2", "skmage_pois3", "skmage_pois4", "skmage_pois5", "skmage_pois6", "skmage_pois7"],
        A1, "skmage_pois1", "Skeleton mage poison bolt"),
    (&["sandmaggot1", "sandmaggot2", "sandmaggot3", "sandmaggot4", "sandmaggot5", "sandmaggot6", "sandmaggot7"],
        A2, "sandmaggot1", "Sand maggot goo spit"),
    (&["fetishblow1", "fetishblow2", "fetishblow3", "fetishblow4", "fetishblow5", "fetishblow6", "fetishblow7", "fetishblow8"],
        A1, "fetishblow1", "Fetish blow dart"),
    (&["slinger1", "slinger2", "slinger3", "slinger4", "slinger7", "slinger8", "slinger9"], A1, "slinger1", "Slinger javelin"),
    (&["slinger5", "slinger6"], A1, "slinger5", "Slinger potion"),
    (&["quillrat1", "quillrat2", "quillrat3", "quillrat4", "quillrat5", "quillrat6", "quillrat7", "quillrat8"],
        A2, "quillrat1", "Quill rat spike"),
    (&["bighead1", "bighead2", "bighead3", "bighead4", "bighead5", "bighead6", "bighead7", "bighead8", "bighead9", "bighead10"],
        A2, "bighead1", "Afflicted lightning"),
    (&["unraveler1", "unraveler2", "unraveler3", "unraveler4", "unraveler5", "unraveler6", "unraveler7", "unraveler8", "unraveler9"],
        A2, "unraveler1", "Hollow One breath"),
    (&["tentaclehead1", "tentaclehead2", "tentaclehead3"], A1, "tentaclehead1", "Water Watcher goo"),
];

/// The hosted plain missile attack of `monster` in picker mode `mode`, if any.
pub(in crate::bestiary_view) fn entry(monster: &str, mode: &str) -> Option<ModeMissile> {
    if !on() {
        return None;
    }
    FAMILIES.iter().find(|(monsters, (token, _), ..)| monsters.contains(&monster) && token.eq_ignore_ascii_case(mode))
        .map(|(_, (token, action), rig, label)| ModeMissile { mode: token, action: *action, rig, label })
}

/// Every hosted (monster, entry) pair, for the installed reports (`mode_missile_seam`).
pub(in crate::bestiary_view) fn all() -> Vec<(&'static str, ModeMissile)> {
    FAMILIES.iter().flat_map(|(monsters, (token, action), rig, label)| monsters.iter()
        .map(move |monster| (*monster, ModeMissile { mode: token, action: *action, rig, label }))).collect()
}

/// The installed classic unit kind of `monster` on HD rig `hd`, with its AnimData hit frames.
fn kind(read: Read<'_>, monster: &str, hd: &str) -> Result<UnitKind, String> {
    let text = |path: &str| read(path).and_then(|bytes| String::from_utf8(bytes).map_err(|e| format!("{path}: {e}")));
    let (monstats, monstats2) = (text(MONSTATS)?, text(MONSTATS2_TXT)?);
    let (mut kind, _) = kind_from_tables(UnitKind::blank(monster, hd), &monstats, &monstats2);
    let animdata = animdata_records(&read(ANIMDATA)?)?;
    kind.hit_frames = hit_frames_from_animdata(&kind, &animdata).0;
    Ok(kind)
}

/// The installed missile of `entry`'s mode for `monster` (monstats `MissA1` / `MissA2`).
pub(in crate::bestiary_view) fn missile(read: Read<'_>, monster: &str, entry: ModeMissile) -> Result<String, String> {
    let kind = kind(read, monster, entry.rig)?;
    let index = usize::from(entry.action == UnitMode::Attack2);
    let missile = kind.missiles[index].trim();
    if missile.is_empty() {
        return Err(format!("{monster}: monstats {} is empty", entry.column()));
    }
    Ok(missile.to_owned())
}

/// The classic action of `entry`'s mode: (AnimData first tagged frame, frames) and the HD clip
/// time it maps to (the gameplay `UnitKind::hit_seconds` proportional rule, a HYPOTHESIS).
pub(in crate::bestiary_view) fn action(read: Read<'_>, monster: &str, entry: ModeMissile, duration: f32)
    -> Result<((u32, u32), f32), String>
{
    let mut kind = kind(read, monster, entry.rig)?;
    let clip = entry.action.clip();
    kind.clip_seconds.push((clip.to_owned(), duration));
    let (_, first, frames) = kind.hit_frames.iter().find(|(name, ..)| name == clip).cloned()
        .ok_or_else(|| format!("{monster}: no AnimData action frame for {clip}"))?;
    let seconds = kind.hit_seconds(clip).filter(|s| s.is_finite() && *s >= 0.0 && *s < duration)
        .ok_or_else(|| format!("{monster}: {clip} action frame {first}/{frames} falls outside the clip"))?;
    Ok(((first, frames), seconds))
}

/// Which preview hosts `missile`: Reuse when its HD entity carries a nonempty particle program.
pub(in crate::bestiary_view) fn host(read: Read<'_>, missile: &str) -> Result<Host, String> {
    use d2r_render::map_particles::cast::{MISSILES_JSON, hd_missile};
    let map = json_of(read, MISSILES_JSON)?;
    let entity = hd_missile(&map, missile).ok_or_else(|| format!("{MISSILES_JSON} has no entry for {missile}"))?;
    let def = json_of(read, &format!("data/hd/missiles/{entity}.json"))?;
    let program = def["entities"].as_array().into_iter().flatten()
        .flat_map(|item| item["components"].as_array().into_iter().flatten())
        .any(|c| c["type"] == "VfxDefinitionComponent" && c["filename"].as_str().is_some_and(|file| !file.is_empty()));
    Ok(if program { Host::Reuse } else { Host::Arrow })
}

/// The clip of `entry` on the loaded rig must exist before a cast is prepared.
pub(in crate::bestiary_view) fn clip_duration(actor: &ActorSet, entry: ModeMissile) -> Result<f32, String> {
    actor.duration(entry.action.clip()).map_err(|error| error.to_string())
}
