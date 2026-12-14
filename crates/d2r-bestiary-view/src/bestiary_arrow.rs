//! Model missile preview using the same installed route and transform as the map's Blood Raven.
//! Blood Raven's Quick Strike and the corrupt rogue archers' MonBow fire the installed arrow
//! model (no particle program, no impact children) from the authored attack1 release point.

use std::path::Path;

use d2r_assets::source::ExtractedFolder;
use d2r_game::{missile_collision::MissileRow, skills::Tsv};
use d2r_render::map_actor::{ActorSet, ModelInstances};
use d2r_render::map_monster_missile::{SkillRoute, Tables, skill_route, speed_world_per_s};
use d2r_render::map_particles::M4;
use d2r_render::map_particles::cast::{MISSILES_TXT, Release, int, json_of, clip_release, tsv_rows};
use d2r_render::map_particles::castapi::modelmissile::{ModelRow, flight_world, model_rows};
use d2r_render::map_units::UnitMode;

use super::shaman::{CastAction, CastClock, cast_action};
use super::skull::{PreviewAim, PreviewTarget, SkullPlayback, fx::{SkullCue, release_at}};
use super::{MONSEQ_TXT, MONSTATS, Read, SKILLS_TXT, cell};

pub(in crate::bestiary_view) const QUICK_STRIKE: u16 = 168;
/// The corrupt rogue archers' plain bow shot: srvmissile cr_arrow6, the arrow model only.
pub(in crate::bestiary_view) const MON_BOW: u16 = 339;
const CLIP: &str = "attack1";

struct Spec {
    id: u16,
    skill: &'static str,
    mode: &'static str,
    monsters: &'static [&'static str],
    rig: &'static str,
    slot: u8,
    route: SkillRoute,
}

const SPECS: [Spec; 2] = [
    Spec { id: QUICK_STRIKE, skill: "Quick Strike", mode: "seq_brquickstrike", monsters: &["bloodraven"], rig: "bloodraven",
        slot: 2, route: SkillRoute::QuickStrike },
    Spec { id: MON_BOW, skill: "MonBow", mode: "A1", monsters: &["cr_archer6", "cr_archer7", "cr_archer8"], rig: "cr_archer1",
        slot: 1, route: SkillRoute::Generic },
];

fn spec(monster: &str, id: u16) -> Option<&'static Spec> {
    SPECS.iter().find(|spec| spec.id == id && spec.monsters.contains(&monster))
}

pub(in crate::bestiary_view) fn supports(monster: &str, skill: &str, mode: &str) -> bool {
    SPECS.iter().any(|spec| spec.monsters.contains(&monster) && spec.skill == skill && spec.mode == mode)
}

/// The installed monstats slot of an arrow skill this preview hosts for `monster`.
pub(in crate::bestiary_view) fn slot(monster: &str, id: u16) -> Option<u8> {
    spec(monster, id).map(|spec| spec.slot)
}

struct Prepare<'a> {
    monster: &'a str,
    name: &'static str,
    slot: u8,
    action_frame: i32,
    missile: &'a str,
    folder: &'a str,
    duration: f32,
    /// How the cast was selected (logged).
    source: &'a str,
}

pub(in crate::bestiary_view) struct ArrowCast {
    pub slot: u8,
    pub name: &'static str,
    pub models: ModelInstances,
    pub(super) row: MissileRow,
    model: ModelRow,
    release: Release,
    action_frame: i32,
    track: f32,
    duration: f32,
}

impl ArrowCast {
    pub(in crate::bestiary_view) fn load(repo: &Path, read: Read<'_>, monster: &str, id: u16, entity: &str, actor: &ActorSet) -> Result<Self, String> {
        let spec = spec(monster, id).ok_or("no installed arrow preview for this actor and skill")?;
        let name = spec.skill;
        let folder = entity.strip_suffix(".json").ok_or_else(|| format!("invalid {name} actor entity path"))?;
        let hd = folder.rsplit('/').next().ok_or_else(|| format!("invalid {name} actor HD directory"))?;
        if hd != spec.rig {
            return Err(format!("{monster}: expected the installed {} rig", spec.rig));
        }
        let missiles = read(MISSILES_TXT)?;
        let (monstats, skills) = (read(MONSTATS)?, read(SKILLS_TXT)?);
        let tables = Tables::parse(&missiles, &monstats, &read("data/global/excel/monlvl.txt")?,
            &read("data/global/excel/difficultylevels.txt")?, &[])?.with_skills(&skills);
        let skill = tables.skills.get(name).ok_or_else(|| format!("skills.txt has no {name}"))?;
        if skill.id != i32::from(spec.id) || skill_route(skill) != spec.route {
            return Err(format!("{name}'s installed source route differs"));
        }
        let kind = tables.monsters.get(monster).ok_or_else(|| format!("monstats.txt has no {name} actor"))?;
        let slot = kind.skills.iter().zip(&kind.sk_modes).position(|(skill, mode)| supports(monster, skill, mode))
            .ok_or_else(|| format!("actor has no installed {name} slot"))? as u8 + 1;
        if slot != spec.slot {
            return Err(format!("{monster}: installed {name} is in slot {slot}"));
        }
        let duration = actor.duration(CLIP).map_err(|e| e.to_string())?;
        let action_frame = if spec.route == SkillRoute::QuickStrike {
            let sequence = tsv_rows(&read(MONSEQ_TXT)?);
            let mut actions = sequence.iter().filter(|row| cell(row, "sequence") == spec.mode && int(row, "event") == Some(2));
            let action_frame = actions.next().filter(|row| cell(row, "mode") == "A1")
                .and_then(|row| int(row, "frame")).filter(|frame| *frame >= 0)
                .ok_or("Quick Strike's installed A1 missile event is absent")?;
            if actions.next().is_some() {
                return Err("Quick Strike has more than one installed missile event".into());
            }
            action_frame
        } else {
            // The classic A1 action of the generic srvmissile route (reported; the flight
            // starts at the authored release point, as Quick Strike's does).
            let request = CastAction { monster, hd, id, mode: spec.mode, action: UnitMode::Attack1 };
            let (action_slot, frames, _) = cast_action(read, request, [&monstats, &skills, &missiles], duration, CastClock::ClipPhase)?;
            if action_slot != slot {
                return Err(format!("{monster}: {name} action resolves in slot {action_slot}"));
            }
            frames.0 as i32
        };
        let missile = tables.skill_missile(monster, name)?;
        let source = format!("skill={id} mode={}", spec.mode);
        Self::finish(repo, read, Prepare { monster, name, slot, action_frame, missile: &missile, folder, duration, source: &source }, actor)
    }

    /// A plain monster missile attack (monstats `MissA1`) whose HD entity is the model only
    /// (`bestiary_mode_missile`): the model leaves at the attack1 AnimationReleasePoint, the
    /// rule of the accepted MonBow preview on the same cr_archer1 rig. The classic action frame
    /// (AnimData first tagged frame) is reported beside it.
    pub(in crate::bestiary_view) fn load_mode(repo: &Path, read: Read<'_>, monster: &str, entry: super::mode_missile::ModeMissile,
        entity: &str, actor: &ActorSet) -> Result<Self, String>
    {
        let folder = entity.strip_suffix(".json").ok_or_else(|| format!("invalid {} actor entity path", entry.label))?;
        let hd = folder.rsplit('/').next().ok_or_else(|| format!("invalid {} actor HD directory", entry.label))?;
        if hd != entry.rig {
            return Err(format!("{monster}: expected the installed {} rig", entry.rig));
        }
        if entry.action.clip() != CLIP {
            return Err(format!("{monster}: the arrow preview hosts {CLIP} only, not {}", entry.action.clip()));
        }
        let duration = super::mode_missile::clip_duration(actor, entry)?;
        let ((first, frames), _) = super::mode_missile::action(read, monster, entry, duration)?;
        let missile = super::mode_missile::missile(read, monster, entry)?;
        let source = format!("mode={} column={} classic_action={first}/{frames}", entry.mode, entry.column());
        Self::finish(repo, read, Prepare { monster, name: entry.label, slot: 0, action_frame: first as i32, missile: &missile, folder, duration,
            source: &source }, actor)
    }

    fn finish(repo: &Path, read: Read<'_>, p: Prepare<'_>, actor: &ActorSet) -> Result<Self, String> {
        let Prepare { monster, name, slot, action_frame, missile, folder, duration, source: selected } = p;
        let missiles = read(MISSILES_TXT)?;
        let missile = missile.to_owned();
        let row = MissileRow::find(&Tsv::parse(&missiles), &missile).ok_or_else(|| format!("missing {missile} missile"))?;
        if row.srv_do_func != 1 || row.clt_do_func != 1 || row.vel <= 0 || row.range <= 0 {
            return Err(format!("{missile}: straight model flight unavailable"));
        }
        let Some((_, model)) = model_rows(read, &[missile.clone()]).pop() else { return Err("no installed arrow model".into()) };
        let model = model?;
        // This route's height is a local Y offset. A future model with lateral offsets needs
        // its own transform proof before using this attachment blend.
        if model.position[0] != 0.0 || model.position[2] != 0.0 {
            return Err("arrow model has an unsupported lateral offset".into());
        }
        let def = json_of(read, &format!("data/hd/missiles/{}.json", model.entity))?;
        let track = def["entities"].as_array().into_iter().flatten()
            .flat_map(|e| e["components"].as_array().into_iter().flatten())
            .find(|c| c["type"] == "TrackReleasePointDefinitionComponent")
            .and_then(|c| c["transitionTime"].as_f64()).filter(|&s| s.is_finite() && s > 0.0)
            .ok_or("arrow has no installed positive TrackReleasePoint")? as f32;
        let timelines = json_of(read, &format!("{folder}/animation/combined.timelines"))?;
        let release = clip_release(&timelines, CLIP)?;
        if !duration.is_finite() || !release.time.is_finite() || release.time < 0.0 || release.time >= duration || actor.bone_index(&release.bone).is_none() {
            return Err(format!("{name}'s release does not match the loaded pose"));
        }
        let vfx = timelines["timelines"][CLIP]["animationEvents"].as_array().into_iter().flatten()
            .filter(|event| event["type"] == "SpawnVFX").count();
        if vfx > 0 {
            return Err(format!("{monster}: original {CLIP} has unhosted SpawnVFX events"));
        }
        let mut source = ExtractedFolder::new(repo.join(".local/extracted")).map_err(|e| e.to_string())?;
        let models = ModelInstances::load(&mut source, &[model.model.as_str()]).map_err(|e| e.to_string())?;
        println!("906 bestiary prepared {name} {monster} slot={slot} {selected} missile={missile} event=2 action_frame={action_frame} clip={CLIP} timeline={folder}/animation/combined.timelines");
        Ok(Self { slot, name, models, row, model, release, action_frame, track, duration })
    }

    pub(in crate::bestiary_view) fn clip(&self) -> &'static str { CLIP }

    /// mode-missile client report (`mode_missile_seam`): the plain mode missile cast prepares on
    /// its rig, the model leaves at the release emitter at the release time and ends at a contact.
    /// One line of measured values, or the first failure.
    pub(in crate::bestiary_view) fn mode_report(repo: &Path, read: Read<'_>, monster: &str,
        entry: super::mode_missile::ModeMissile, entity: &str, actor: &ActorSet) -> Result<String, String>
    {
        let cast = Self::load_mode(repo, read, monster, entry, entity, actor)?;
        if (cast.slot, cast.clip()) != (0, CLIP) || !(cast.release.time < cast.duration) {
            return Err(format!("slot {} clip {} release {} duration {}", cast.slot, cast.clip(), cast.release.time, cast.duration));
        }
        let world = glam::Mat4::IDENTITY.to_cols_array();
        let time = f64::from(cast.release.time);
        let release = release_at(CLIP, &cast.release, actor, &world)?.release.ok_or("no release emitter")?;
        let mut preview = ArrowPreview::new(&cast, 30, [0.0; 2], [0.0, 30.0])?;
        if preview.stage(&cast, actor, &world, None, time - 0.001, |_| {})?.is_some() {
            return Err("model drawn before the release".into());
        }
        let mut launch = None;
        preview.stage(&cast, actor, &world, None, time, |cue| if let SkullCue::Launch { name, at, .. } = cue {
            launch = Some((name.to_owned(), at));
        })?.ok_or("model absent at the release")?;
        let (sound, at) = launch.ok_or("no launch at the release")?;
        if at.iter().zip(release).any(|(a, b)| (a - b).abs() > 1.0e-5) {
            return Err(format!("launch {at:?} differs from release {release:?}"));
        }
        let mut contact = None;
        for step in 1..=80 {
            let elapsed = time + f64::from(step) * 0.05;
            preview.stage(&cast, actor, &world, None, elapsed, |cue| if let SkullCue::Contact { hit_sound, .. } = cue {
                contact.get_or_insert((elapsed, hit_sound.map(str::to_owned)));
            })?;
            if contact.is_some() { break; }
        }
        let (end, hit) = contact.ok_or("the model never reached a contact")?;
        Ok(format!("host=arrow row={} vel={} range={} release={}@{:.4}s action_frame={} track={} model={} travel={sound:?} contact={:.3}s hit={hit:?}",
            cast.row.id, cast.row.vel, cast.row.range, cast.release.bone, cast.release.time, cast.action_frame, cast.track, cast.model.model, end - time))
    }

    #[cfg(test)]
    fn pose_seconds(&self, elapsed: f64) -> f32 {
        (elapsed as f32).min((self.duration - 0.0001).max(0.0))
    }
}

pub(in crate::bestiary_view) struct ArrowPreview(SkullPlayback, pub(in crate::bestiary_view) super::cast_repeat::CastRepeat);

impl ArrowPreview {
    pub(in crate::bestiary_view) fn new(cast: &ArrowCast, serial: u64, center: [f32; 2], target: [f32; 2]) -> Result<Self, String> {
        SkullPlayback::new(serial, center, target, &cast.row).map(|flight| Self(flight, Default::default()))
    }

    pub(in crate::bestiary_view) fn serial(&self) -> u64 { self.0.serial() }

    pub(in crate::bestiary_view) fn stage(&mut self, cast: &ArrowCast, actor: &ActorSet, world: &M4,
        target: Option<PreviewTarget>, elapsed: f64, mut sound: impl FnMut(SkullCue<'_>)) -> Result<Option<(usize, M4)>, String>
    {
        let serial = self.serial();
        let (cycle, start) = self.1.begin(elapsed, cast.duration);
        let frame = self.0.update_cycle((cycle, elapsed - start), cast.release.time, &cast.row, || {
            let aim = PreviewAim::from_actor_world(world, super::DEFAULT_TARGET_HD)?.with_receiver(target)?;
            Ok((release_at(CLIP, &cast.release, actor, world)?, Some(aim)))
        })?;
        let position = |flight: &super::skull::SkullFlight, seconds| flight.tracked_position(cast.model.position, Some(cast.track), seconds);
        if frame.started && let Some(flight) = frame.flight {
            println!("906 bestiary {} serial={serial} cycle={} missile={} action_frame={} release={} bone={} from={:?}",
                cast.name, frame.cycle, cast.row.id, cast.action_frame, cast.release.time, cast.release.bone, position(flight, 0.0));
            if !cast.row.travel_sound.is_empty() {
                sound(SkullCue::Launch { cycle: frame.cycle, name: &cast.row.travel_sound, at: position(flight, 0.0) });
            }
        }
        if frame.ended && let Some(flight) = frame.end {
            println!("906 bestiary {} serial={serial} cycle={} contact tick={} reason={:?} at={:?}",
                cast.name, frame.cycle, flight.contact.tick, flight.contact.end, flight.impact);
            sound(SkullCue::Contact { cycle: frame.cycle, hit_sound: flight.hit.hit_sound.as_deref(),
                at: position(flight, flight.contact.time_s()), receiver_hit: frame.receiver_contact_time(elapsed) });
        }
        if frame.end.is_some() { self.1.finish(elapsed); }
        let Some(flight) = frame.flight.filter(|_| frame.position.is_some()) else { return Ok(None) };
        let at = position(flight, frame.age_s);
        sound(SkullCue::Follow { cycle: frame.cycle, at });
        // The collision sampler already resolved the travelled position. Evaluate the gameplay
        // model transform from this precise sample, with the source entity offset applied once.
        let origin = [at[0], at[1] - cast.model.position[1], at[2]];
        let transform = flight_world(&cast.model, origin, flight.heading(), speed_world_per_s(cast.row.vel), flight.contact.time_s() as f32, 0.0)
            .ok_or("arrow model transform unavailable")?;
        Ok(Some((0, transform)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires installed GameFiles and the repo root"]
    fn installed_bestiary_quick_strike() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        let repo = Path::new(&repo);
        let loaded = crate::bestiary_view::load_preview_actor(repo, "bloodraven", None, None, &wgpu::Limits::default()).unwrap();
        let actor = loaded.set.as_ref();
        use crate::bestiary_view::{curse_target::{HitReaction, Receiver}, skull_audio};
        let receiver = Receiver::load(repo, &wgpu::Limits::default()).unwrap();
        let cast = ArrowCast::load(repo, &read, "bloodraven", QUICK_STRIKE, &loaded.entity_path, actor).unwrap();
        assert_eq!(cast.slot, 2);
        assert_eq!(cast.action_frame, 6);
        assert_eq!(cast.clip(), "attack1");
        assert_eq!(cast.row.id, 135);
        assert_eq!(cast.release.bone, "L_weapon_attach");
        assert!((cast.release.time - 0.2).abs() < 1.0e-6);
        assert_eq!(cast.model.position, [0.0, 5.0, 0.0]);
        assert_eq!(cast.track, 0.5);
        assert_eq!(cast.model.scale, [1.25; 3]);
        let time = f64::from(cast.release.time);
        let world = glam::Mat4::IDENTITY.to_cols_array();
        let target = PreviewTarget { position_hd: [0., 0., 14.], size: 2, alive: true, hostile: true, attackable: true };
        let mut aimed = ArrowPreview::new(&cast, 19, [0.; 2], [0., 30.]).unwrap();
        let mut reaction = HitReaction::default();
        let mut actual = Vec::new();
        for elapsed in [time, time + 1.1] {
            aimed.stage(&cast, actor, &world, Some(target), elapsed, |cue| {
                if let Some(at) = skull_audio(19, cue) {
                    reaction.contact(at, receiver.hit_duration);
                    actual.push(at);
                }
            }).unwrap();
        }
        assert_eq!(actual.len(), 1);
        let at = actual[0];
        assert!(at > time && at < time + 1.1);
        let other = at + receiver.hit_duration * 0.5;
        if crate::bestiary_view::diablo_audio(19, super::super::diablo::DiabloCue::Hit) {
            reaction.contact(other, receiver.hit_duration);
        }
        assert_eq!(reaction.age(other, receiver.hit_duration), Some((other - at) as f32));
        assert_eq!(reaction.age(at + receiver.hit_duration, receiver.hit_duration), None);
        for target in [[0.0_f32, 30.0], [24.0, -18.0]] {
            let world = glam::Mat4::from_rotation_y(target[0].atan2(target[1])).to_cols_array();
            let release = release_at(CLIP, &cast.release, actor, &world).unwrap().release.unwrap();
            let mut preview = ArrowPreview::new(&cast, 20, [0.0; 2], target).unwrap();
            assert!(preview.stage(&cast, actor, &world, None, time - 0.001, |_| unreachable!()).unwrap().is_none());
            let at_launch = preview.stage(&cast, actor, &world, None, time, |cue| {
                if let SkullCue::Launch { name, at, .. } = cue {
                    assert_eq!(name, "weapon_bow_1");
                    assert_eq!(at, release);
                }
            }).unwrap().unwrap().1;
            assert!(at_launch[12..15].iter().zip(release).all(|(local, source)| (local - source).abs() < 1.0e-6));
            let dragged = glam::Mat4::from_rotation_y(1.4).to_cols_array();
            let airborne = preview.stage(&cast, actor, &dragged, None, time + 0.55, |_| {}).unwrap().unwrap().1;
            let forward = PreviewAim::actor_forward(&world).unwrap();
            assert!(airborne[12] * forward[0] + airborne[14] * forward[1] > 15.0);
            assert!((airborne[12] * forward[1] - airborne[14] * forward[0]).abs() < 0.02);
            assert!((airborne[13] - 5.0).abs() < 1.0e-6);
            assert_eq!(cast.pose_seconds(time + 0.55), cast.duration - 0.0001);
            let mut ended = false;
            assert!(preview.stage(&cast, actor, &world, None, time + 1.1, |cue| {
                if let SkullCue::Contact { hit_sound, .. } = cue {
                    assert!(hit_sound.is_none());
                    ended = true;
                }
            }).unwrap().is_none());
            assert!(ended);
            let next = time + 1.11;
            assert!(preview.stage(&cast, actor, &world, None, next, |_| {}).unwrap().is_none());
            assert!(preview.stage(&cast, actor, &world, None, time + next + 0.001, |_| {}).unwrap().is_some());
            assert!(ArrowPreview::new(&cast, 21, [0.0; 2], target).unwrap()
                .stage(&cast, actor, &world, None, 0.0, |_| unreachable!()).unwrap().is_none());
        }
    }

    #[test]
    #[ignore = "requires installed GameFiles and the repo root"]
    fn installed_bestiary_mon_bow() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        let repo = Path::new(&repo);
        assert_eq!(slot("cr_archer6", MON_BOW), Some(1));
        assert_eq!(slot("cr_archer5", MON_BOW), None);
        assert_eq!(slot("bloodraven", MON_BOW), None);
        assert_eq!(slot("cr_archer6", QUICK_STRIKE), None);
        // The three archer rows share the installed cr_archer1 rig (monstats BaseId).
        let loaded = crate::bestiary_view::load_preview_actor(repo, "cr_archer1", None, None, &wgpu::Limits::default()).unwrap();
        let actor = loaded.set.as_ref();
        for monster in ["cr_archer6", "cr_archer7", "cr_archer8"] {
            assert!(ArrowCast::load(repo, &read, monster, QUICK_STRIKE, &loaded.entity_path, actor).is_err());
            let cast = ArrowCast::load(repo, &read, monster, MON_BOW, &loaded.entity_path, actor).unwrap();
            assert_eq!((cast.slot, cast.name, cast.clip()), (1, "MonBow", "attack1"));
            // srvmissile cr_arrow6: missiles.txt row 660, the same client/server functions as raven1.
            assert_eq!(cast.row.id, 660);
            assert_eq!(cast.release.bone, "L_weapon_attach");
            assert!((cast.release.time - 1.0 / 6.0).abs() < 1.0e-4, "{}", cast.release.time);
            assert!(cast.duration > cast.release.time);
            println!("BE MonBow {monster} action_frame={} track={} model={:?} duration={}",
                cast.action_frame, cast.track, cast.model.position, cast.duration);
            let time = f64::from(cast.release.time);
            let world = glam::Mat4::IDENTITY.to_cols_array();
            let release = release_at(CLIP, &cast.release, actor, &world).unwrap().release.unwrap();
            let mut preview = ArrowPreview::new(&cast, 30, [0.0; 2], [0.0, 30.0]).unwrap();
            assert!(preview.stage(&cast, actor, &world, None, time - 0.001, |_| unreachable!()).unwrap().is_none());
            let mut launched = false;
            preview.stage(&cast, actor, &world, None, time, |cue| {
                if let SkullCue::Launch { name, at, .. } = cue {
                    assert_eq!(name, "weapon_bow_1");
                    assert_eq!(at, release);
                    launched = true;
                }
            }).unwrap().unwrap();
            assert!(launched);
            let mut ended = false;
            for step in 1..=60 {
                preview.stage(&cast, actor, &world, None, time + f64::from(step) * 0.05, |cue| {
                    if let SkullCue::Contact { hit_sound, .. } = cue {
                        assert!(hit_sound.is_none());
                        ended = true;
                    }
                }).unwrap();
                if ended { break; }
            }
            assert!(ended, "{monster}: MonBow arrow never ended");
        }
    }
}
