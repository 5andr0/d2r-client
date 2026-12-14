//! Mephisto and Uber Mephisto's installed A2 casts.
//!
//! The Zakarum priests' ZakarumLightning (332; cantor1-6 Skill2, S1, Sk2lvl 1,
//! all on the cantor1 HD rig, classic code ZP) plays on the accepted PrimeLightning path. Its
//! installed dispatch is PrimeLightning's: cltmissile / srvmissile monsterlight (170, client do 8
//! CltParam1 3, client hit 10, CltSubMissile1 lightninghit 99), no cltdofunc / srvdofunc /
//! dosound, and lightning_strike.json names ZakarumLightning in its own empty-VFX source filter
//! exactly as it names PrimeLightning, so the path cells draw nothing and the receiver takes the
//! monsterlight ProgOverlay `lightning`. Differences, all from the installed rows:
//! - clip: the cantor1 state machine's own ZakarumLightning state (skillIndex 332) binds skill1;
//! - release: cantor1 skill1 carries no AnimationReleasePoint (its combined.timelines has no entry
//!   for skill1 at all; MISSING HD marker, tracked), so the bolt leaves at the classic ZPS1HTH
//!   action-2 frame 7 (speed 168: tick 11, 0.44 s) from the unit root, the root release
//!   PrimeLightning's empty-bone marker already uses;
//! - no arm effect (the skill1 clip has no SpawnObjectEffect); stsound sorceress_cast_lightning;
//! - castoverlay light_cast_1 is WITHHELD and reported: the monster cast overlay rule
//!   (castoverlay) has no human approval and this path hosts no overlay.
use super::effect_preview::{DT, FlightPath, HZ, Live, MissileFlight, MissileImpact, Program, Sim};
use super::skull::{
    PreviewTarget, SkullFlight,
    fx::{PreviewFrame, SkullCue},
};
use super::{
    MONSTATS, Read, SKILLS_TXT, cell, find, installed_state_machine, json_of, tsv_rows,
};
use crate::bestiary_view::fx::TimelineObject;
use d2r_game::{missile_collision::MissileRow, skills::Tsv};
use d2r_particles::pvm::{EffectInstance, runtime::ViewInput};
use d2r_render::{
    map_actor::ActorSet,
    map_particles::{
        Catalogue, ParticleDraw, ParticleInstance, M4, ParticleStreamer,
        cast::{
            Creation, MISSILES_JSON, MISSILES_TXT, MissilePlan, clip_release,
            missile_unit_plan,
        },
        castapi::{
            diabclip::{clip_fx, part_model},
            diabskills::{ANIMDATA, read_animdata, event_tick},
            units,
        },
        particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources},
        live_skull::enabled,
        mat,
    },
};
use std::{collections::BTreeMap, path::Path, sync::Arc};

#[path = "bestiary_mephisto_bolt.rs"]
mod bolt;
use bolt::{CastPath, Volley};
#[path = "bestiary_mephisto_nova.rs"]
mod nova;
#[path = "bestiary_mephisto_orb.rs"]
mod orb;

#[path = "bestiary_mephisto_frost.rs"]
mod frost;

#[path = "bestiary_mephisto_blizzard.rs"]
mod blizzard;

const LIGHTNING: &str = "PrimeLightning";
const ZAKARUM: &str = "ZakarumLightning";
/// The Zakarum priests with monstats Skill2 ZakarumLightning (Sk2mode S1), all on the cantor1 rig.
const CANTORS: [&str; 6] = ["cantor1", "cantor2", "cantor3", "cantor4", "cantor5", "cantor6"];
const CANTOR_RIG: &str = "data/hd/character/enemy/cantor1.json";
const MEPHISTO_RIG: &str = "data/hd/character/enemy/mephisto.json";
const NOVA: &str = "PrimePoisonNova";
const BOLT: &str = "PrimeBolt";
pub(in crate::bestiary_view) fn slot(monster: &str, id: u16) -> Option<u8> {
    match (monster, id) {
        ("mephisto" | "ubermephisto", 334) => Some(4),
        ("mephisto" | "ubermephisto", 185) => Some(1),
        ("mephisto" | "ubermephisto", 186) => Some(2),
        ("mephisto" | "ubermephisto", 192) => Some(3),
        ("mephisto" | "ubermephisto", 346) => Some(5),
        ("mephisto" | "ubermephisto", 59) => Some(6),
        (monster, 332) if CANTORS.contains(&monster) => Some(2),
        _ => None,
    }
}

pub(in crate::bestiary_view) struct Cast {
    pub clip: String,
    pub name: &'static str,
    volley: Option<Volley>,
    nova: Option<nova::Nova>,
    blizzard: Option<blizzard::Blizzard>,
    frost: Option<frost::Frost>,
    duration: f32,
    ready_s: f32,
    launch: f64,
    row: MissileRow,
    flight: MissilePlan,
    hit: MissilePlan,
    /// The A2 arm effect (Mephisto); None for a clip without one (ZakarumLightning skill1).
    arms: Option<Arms>,
    sound: String,
    /// Source-backed cues this preview withholds (printed at load).
    pub omissions: Vec<String>,
}

struct Arms {
    program: String,
    model: String,
    start: f64,
    duration: f64,
}

impl Cast {

    pub(in crate::bestiary_view) fn load(
        read: Read<'_>,
        monster: &str,
        id: u16,
        entity: &str,
        actor: &ActorSet,
    ) -> Result<Self, String> {
        let monsters = tsv_rows(&read(MONSTATS)?);
        let owner = find(&monsters, "Id", monster).ok_or("missing Mephisto row")?;
        let selected = slot(monster, id).ok_or("unhandled Mephisto skill")?;
        let zakarum = id == 332;
        let (rig, mode) = if zakarum { (CANTOR_RIG, "S1") } else { (MEPHISTO_RIG, "A2") };
        let mut omissions = Vec::new();
        let (name, client, server, client_func, server_func) = match id {
            334 => (orb::NAME, "mephisto", "mephisto", "", ""),
            185 => (LIGHTNING, "monsterlight", "monsterlight", "", ""),
            332 => (ZAKARUM, "monsterlight", "monsterlight", "", ""),
            186 => (BOLT, "chargedbolt", "chargedstrikebolt", "23", "17"),
            192 => (NOVA, "primepoisoncloud", "primepoisoncloud", "55", "99"),
            346 => (frost::NAME, "frostnova", "mephfrostnova", "25", "22"),
            59 => ("Blizzard", "blizzardcenter", "blizzardcenter", "28", "28"),
            _ => unreachable!(),
        };
        let rank = cell(owner, &format!("Sk{selected}lvl"))
            .parse::<i32>()
            .map_err(|_| "invalid Mephisto skill rank")?;
        if entity != rig
            || cell(owner, &format!("Skill{selected}")) != name
            || cell(owner, &format!("Sk{selected}mode")) != mode
            || rank <= 0
        {
            return Err(format!("{monster}: unexpected {name} slot or rig"));
        }
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let skill = find(&skills, "skill", name).ok_or("missing Mephisto skill")?;
        let (ck, sk) = if matches!(id, 185 | 332 | 334) {
            ("cltmissile", "srvmissile")
        } else {
            ("cltmissilea", "srvmissilea")
        };
        if cell(skill, "*Id") != id.to_string()
            || (
                cell(skill, ck),
                cell(skill, sk),
                cell(skill, "cltdofunc"),
                cell(skill, "srvdofunc"),
            ) != (client, server, client_func, server_func)
            || !cell(skill, "dosound").is_empty()
        {
            return Err(format!("{name}: unexpected missile dispatch"));
        }
        let bytes = read(MISSILES_TXT)?;
        let missiles = tsv_rows(&bytes);
        let parent = find(&missiles, "Missile", client).ok_or("missing Mephisto client missile")?;
        let row = MissileRow::find(&Tsv::parse(&bytes), client)
            .ok_or("missing Mephisto collision row")?;
        let map = json_of(read, MISSILES_JSON)?;
        let blizzard = if id == 59 {
            Some(blizzard::Blizzard::load(read, &Tsv::parse(&bytes))?)
        } else {
            None
        };
        let mut flight = if let Some(field) = &blizzard {
            field.primary()
        } else if id == 192 {
            d2r_render::map_particles::cast::explosion_plan(
                read,
                &map,
                &missiles,
                client,
                u32::from(id),
                name,
            )?
        } else {
            missile_unit_plan(
                read,
                &map,
                parent,
                u32::from(id),
                name,
                if id == 346 {
                    Creation::Ring
                } else {
                    Creation::Single
                },
                0,
            )?
        };
        let frost = if id == 346 {
            let server = MissileRow::find(&Tsv::parse(&bytes), server)
                .ok_or("missing mephfrostnova server row")?;
            Some(frost::Frost::load(skill, &row, server, &flight)?)
        } else {
            None
        };
        let volley = if id == 186 {
            Some(Volley::load(skill, parent, &missiles, rank, &mut flight)?)
        } else if matches!(id, 59 | 192 | 334 | 346) {
            None
        } else {
            if row.id != 170
                || (
                    cell(parent, "pCltDoFunc"),
                    cell(parent, "CltParam1"),
                    cell(parent, "pCltHitFunc"),
                    cell(parent, "CltSubMissile1"),
                ) != ("8", "3", "10", "lightninghit")
            {
                return Err("unexpected monsterlight client dispatch".into());
            }

            // Do8 submits child 99 at accepted path cells. Its exact PrimeLightning filter
            // suppresses the drawable. The unfiltered LightningStrike is a different route.
            let child =
                super::find(&missiles, "Missile", "lightninghit").ok_or("missing lightninghit")?;
            if cell(child, "*ID") != "99" {
                return Err("unexpected lightninghit row".into());
            }
            let child_hd = d2r_render::map_particles::cast::hd_missile(&map, "lightninghit")
                .ok_or("missing lightninghit HD mapping")?;
            let def = json_of(read, &format!("data/hd/missiles/{child_hd}.json"))?;
            if !def["entities"].as_array().into_iter().flatten().any(|e| {
                let c = e["components"].as_array().into_iter().flatten();
                c.clone().any(|v| {
                    v["type"] == "UnitSourceSkillFilterComponent" && v["sourceSkill"] == name
                }) && c
                    .clone()
                    .any(|v| v["type"] == "VfxDefinitionComponent" && v["filename"] == "")
            }) {
                return Err("lightninghit source filter changed".into());
            }
            None
        };
        let (nova, hit) = if id == 192 {
            let child = cell(parent, "CltSubMissile1");
            let child_row =
                MissileRow::find(&Tsv::parse(&bytes), child).ok_or("missing Nova puff row")?;
            let nova = nova::Nova::load(skill, parent, &row, &child_row, rank)?;
            flight.range_frames = nova.frames() as f32;
            flight.speed_world_per_s = nova.outer_reach() / flight.range_s();
            let puff = missile_unit_plan(
                read,
                &map,
                find(&missiles, "Missile", child).ok_or("missing Nova puff")?,
                u32::from(id),
                name,
                Creation::Single,
                0,
            )?;
            (Some(nova), puff)
        } else if let Some(field) = &blizzard {
            (None, field.impact())
        } else if frost.is_some() {
            (None, frost::impact_plan(read, parent)?)
        } else if id == 334 {
            (None, orb::impact_plan(read, &map, &missiles, &row)?)
        } else {
            let program = units::overlay_program(read, cell(parent, "ProgOverlay"))?;
            (
                None,
                units::impact_plan(u32::from(id), name, &program),
            )
        };
        let clip = if zakarum {
            // The rig's own ZakarumLightning state (skillIndex 332) binds skill1.
            super::installed_skill_clip(read, entity, id, mode)?
        } else {
            let states = json_of(read, &installed_state_machine(read, entity)?)?;
            d2r_render::andariel::mode_clips(&states)
                .into_iter()
                .find(|(mode, _, _)| mode == "A2")
                .ok_or("missing Mephisto attack2 state")?
                .2
        };
        let duration = actor.duration(&clip).map_err(|e| e.to_string())?;
        let folder = entity.strip_suffix(".json").ok_or("invalid caster entity path")?;
        let timelines = json_of(read, &format!("{folder}/animation/combined.timelines"))?;
        let cof = format!("{}{mode}HTH", cell(owner, "Code"));
        let anim = read_animdata(&read(ANIMDATA)?, &cof)?;
        let [(action, 2)] = anim.events.as_slice() else {
            return Err(format!("unexpected {cof} action"));
        };
        let launch =
            f64::from(event_tick(*action, anim.speed).ok_or_else(|| format!("invalid {cof} speed"))?) / 25.;
        if !(launch > 0. && launch < f64::from(duration)) {
            return Err(format!("{cof} action {launch} s lies outside the {clip} clip ({duration} s)"));
        }
        match clip_release(&timelines, &clip) {
            Ok(release) => {
                if !release.bone.is_empty()
                    || release.offset != [0.; 3]
                    || (launch - f64::from(release.time)).abs() > 0.0001
                {
                    return Err(format!("{name}: classic and HD release markers differ"));
                }
            }
            // MISSING HD marker (tracked): the classic action from the unit root, as
            // PrimeLightning's empty-bone marker releases.
            Err(error) if zakarum && error.ends_with(": no AnimationReleasePoint") => omissions.push(format!(
                "release marker MISSING: {folder} {clip} has no AnimationReleasePoint; the bolt leaves at the classic {cof} action-2 frame {action} ({launch:.6} s) from the unit root (PrimeLightning root release)")),
            Err(error) => return Err(error),
        }
        let arms = if zakarum {
            // No SpawnVFX / SpawnObjectEffect may be dropped silently.
            if timelines["timelines"].get(&clip).is_some() {
                let (events, _) = clip_fx(&timelines, &clip)?;
                if !events.is_empty() {
                    return Err(format!("{name}: {clip} has unhosted clip effects"));
                }
            }
            let overlay = cell(skill, "castoverlay");
            if !overlay.is_empty() {
                omissions.push(format!("castoverlay {overlay} WITHHELD: the monster cast overlay rule (castoverlay) has no human approval and this path hosts no overlay"));
            }
            None
        } else {
            let (events, _) = clip_fx(&timelines, &clip)?;
            let [arms] = events.as_slice() else {
                return Err("unexpected Mephisto effect timeline".into());
            };
            if arms.kind != "SpawnObjectEffect"
                || arms.bone != "special1"
                || !arms.hard_kill
                || arms.withheld().is_some()
            {
                return Err("unexpected Mephisto A2 arm effect".into());
            }
            let model = part_model(&json_of(read, entity)?, &arms.bone)
                .ok_or("missing Mephisto arm context model")?;
            Some(Arms { program: arms.program.clone(), model, start: f64::from(arms.time), duration: f64::from(arms.duration) })
        };
        let mut ready_s = duration;
        for column in ["localdelay", "globaldelay"] {
            let value = cell(skill, column);
            if !value.is_empty() {
                let ticks: u32 = value.parse().map_err(|_| format!("{name}: unsupported {column} {value}"))?;
                ready_s = ready_s.max(ticks as f32 / 25.);
            }
        }
        for omission in &omissions {
            println!("906 bestiary mephisto omission {monster} {name}: {omission}");
        }
        Ok(Self {
            name,
            volley,
            nova,
            frost,
            blizzard,
            clip,
            duration,
            ready_s,
            launch,
            row,
            flight,
            hit,
            arms,
            sound: cell(skill, "stsound").to_owned(),
            omissions,
        })
    }
    pub(in crate::bestiary_view) fn nova_reach(&self) -> Option<f32> {
        self.nova
            .as_ref()
            .map(nova::Nova::outer_reach)
            .or_else(|| self.frost.as_ref().map(frost::Frost::reach))
    }
    // Also used by the installed client integration probe.
    fn pose_seconds(&self, repeat: super::cast_repeat::CastRepeat, elapsed: f64) -> f32 {
        let (_, start) = repeat.sample(elapsed, self.ready_s);
        ((elapsed - start) as f32).min((self.duration - 0.0001).max(0.))
    }
}

pub(in crate::bestiary_view) struct Resources {
    blizzard_round: Option<Program>,
    blizzard_overlay: Option<Program>,
    flight: Program,
    hit: Program,
    arms: Option<TimelineObject>,
    pub sources: Arc<PreviewSources>,
}
impl Resources {
    pub(in crate::bestiary_view) fn load(
        repo: &Path,
        cast: &Cast,
        actor: &ActorSet,
    ) -> Result<Self, String> {
        let load = |phase, key, sim| {
            Program::load_in(repo, "bestiary-mephisto", cast.name, phase, key, sim)
        };
        let blizzard_round = cast
            .blizzard
            .as_ref()
            .map(|b| b.alternate(repo))
            .transpose()?;
        let blizzard_overlay = cast.blizzard.as_ref()
            .map(|b| Program::load_gameplay_overlay(repo, "bestiary-mephisto", &b.overlay, b.overlay_clock.owner_seconds()))
            .transpose()?;
        let (flight, hit) = if cast.blizzard.is_some() {
            (
                Program::load_gameplay_missile(
                    repo,
                    "bestiary-mephisto",
                    "blizzard-sharp",
                    &cast.flight,
                )?,
                Program::load_gameplay_missile(
                    repo,
                    "bestiary-mephisto",
                    "blizzard-impact",
                    &cast.hit,
                )?,
            )
        } else if cast.nova.is_some() {
            (
                Program::load_gameplay_missile(repo, "bestiary-mephisto", "flight", &cast.flight)?,
                Program::load_gameplay_missile(repo, "bestiary-mephisto", "puff", &cast.hit)?,
            )
        } else {
            (
                load(
                    "flight",
                    &cast.flight.program,
                    cast.frost.as_ref().map_or_else(
                        || Sim::native_missile(&cast.flight),
                        |ring| ring.sim(&cast.flight),
                    ),
                )?,
                load(
                    if cast.name == orb::NAME {
                        "explosion"
                    } else {
                        "target"
                    },
                    &cast.hit.program,
                    if cast.name == orb::NAME {
                        Sim::native_missile(&cast.hit)
                    } else {
                        Sim::MissileImpact {
                            range_frames: cast.hit.range_frames,
                            offset: cast.hit.offset,
                        }
                    },
                )?,
            )
        };
        let arms = cast.arms.as_ref().map(|a| TimelineObject::load(repo, actor, &a.program, &a.model)).transpose()?;
        let effects = [&flight.effect.effect, &hit.effect.effect]
            .into_iter()
            .chain(arms.iter().map(TimelineObject::effect))
            .chain(blizzard_round.iter().chain(&blizzard_overlay).map(|p| &p.effect.effect))
            .map(|e| (e.key.clone(), e.clone()))
            .collect();
        let sources = Arc::new(
            PreviewSources::prepare(repo, Arc::new(Catalogue { effects }))
                .map_err(|e| e.to_string())?,
        );
        Ok(Self {
            flight,
            hit,
            arms,
            sources,
            blizzard_round,
            blizzard_overlay,
        })
    }
}

struct Playback {
    repeat: super::cast_repeat::CastRepeat,
    stream: ParticleStreamer,
    previous: Option<f64>,
    blizzard: blizzard::Playback,
    flights: Vec<MissileFlight<CastPath>>,
    hits: Vec<MissileImpact>,
    puffs: Vec<MissileFlight<nova::Ray>>,
    arms: Option<(u64, EffectInstance)>,
}
impl Playback {
    fn new(res: &Resources) -> Result<Self, String> {
        let stream = ParticleStreamer::new(res.sources.catalogue().clone(), BTreeMap::new())
            .map_err(|e| e.to_string())?;
        Ok(Self {
            stream,
            previous: None,
            repeat: Default::default(),
            blizzard: Default::default(),
            flights: Vec::new(),
            hits: Vec::new(),
            puffs: Vec::new(),
            arms: None,
        })
    }
    fn advance(
        &mut self,
        cast: &Cast,
        res: &Resources,
        world: &M4,
        skin: &[M4],
        elapsed: f64,
        target: PreviewTarget,
        camera: &M4,
        mut cue: impl FnMut(SkullCue<'_>),
        mut one_shot: impl FnMut(&str, [f32; 3]),
    ) -> Result<Vec<ParticleDraw>, String> {
        let prev = self.previous.unwrap_or(-1.);
        if !elapsed.is_finite() || elapsed < 0. || prev > elapsed {
            return Err("invalid Mephisto playback time".into());
        }
        self.stream.instances.clear();
        let mut draws = Vec::new();
        let origin = [world[12], world[13], world[14]];
        let (cycle, cycle_start) = self.repeat.begin(elapsed, cast.ready_s);
        {
            let (id, start) = (cycle, cycle_start);
            if !cast.sound.is_empty()
                && prev < start
                && start <= elapsed
                && elapsed < start + cast.launch
            {
                one_shot(&cast.sound, origin);
            }
            let born = start + cast.launch;
            if cast.blizzard.is_none() && born > prev && born <= elapsed {
                let paths = if let Some(frost) = &cast.frost {
                    if elapsed < born + f64::from(cast.flight.range_s()) {
                        one_shot(&cast.row.travel_sound, origin);
                    }
                    frost.paths(origin, target)?
                } else if let Some(nova) = &cast.nova {
                    nova.clouds(&cast.row, origin, target, id)
                        .into_iter()
                        .map(CastPath::Cloud)
                        .collect()
                } else {
                    match &cast.volley {
                        Some(volley) => volley.paths(&cast.row, origin, target)?,
                        None => {
                            let [x, _, z] = target.position_hd;
                            vec![CastPath::Direct(SkullFlight::open_receiver(
                                &cast.row,
                                origin,
                                [x, z],
                                target,
                            )?)]
                        }
                    }
                };
                let count = paths.len() as u64;
                if std::env::var_os("D2R_BESTIARY_REPEAT_TRACE").is_some() {
                    let hits = paths.iter().filter(|path| path.hits_receiver()).count();
                    println!("906 Bestiary Mephisto group skill={} cycle={cycle} born={born:.6} count={count} receiver_hits={hits}", cast.name);
                }
                for (lane, path) in paths.into_iter().enumerate() {
                    let token = id * count + lane as u64;
                    let live = if cast.volley.is_some() {
                        bolt::live(&res.flight, born, lane, token, cast.flight.range_frames)?
                    } else {
                        Live::new_native(&res.flight, born, token)?
                    };
                    let f = MissileFlight {
                        live,
                        cycle: token,
                        path,
                        contacted: false,
                    };
                    if cast.frost.is_none() && elapsed < f.contact_time() {
                        cue(SkullCue::Launch {
                            cycle: token,
                            name: &cast.row.travel_sound,
                            at: f.position(&cast.flight, 0.),
                        });
                    }
                    self.flights.push(f);
                }
            }
        }
        if let Some(field) = &cast.blizzard {
            self.blizzard.advance(
                field,
                cast,
                res,
                origin,
                target,
                cycle,
                cycle_start,
                prev,
                elapsed,
                camera,
                &mut self.stream,
                &mut draws,
                &mut cue,
            )?;
        }
        let mut overlays = Vec::new();
        let mut contacts = Vec::new();
        let mut touches = Vec::new();
        for f in &mut self.flights {
            if let CastPath::Frost(ray) = &f.path
                && let Some(tick) = ray.hit
            {
                let time = f.live.born + f64::from(tick) / 25.;
                if prev < time && time <= elapsed {
                    touches.push(time);
                    overlays.push((time, f.cycle));
                }
            }
            if let (Some(nova), CastPath::Cloud(cloud)) = (&cast.nova, &f.path) {
                if let Some(tick) = cloud.hit {
                    let time = f.live.born + f64::from(tick) / 25.;
                    if prev < time && time <= elapsed {
                        touches.push(time);
                    }
                }
                for &(tick, path) in &cloud.puffs {
                    let born = f.live.born + f64::from(tick) / 25.;
                    if prev < born && born <= elapsed {
                        // Child tokens occupy their own half of the travel-voice namespace.
                        let token = (1u64 << 63)
                            | (f.cycle * (u64::from(nova.frames()) + 1) + u64::from(tick));
                        let puff = MissileFlight {
                            live: Live::new_native(&res.hit, born, token)?,
                            path,
                            cycle: token,
                            contacted: false,
                        };
                        if elapsed < puff.contact_time() {
                            cue(SkullCue::Launch {
                                cycle: token,
                                name: &nova.puff_sound,
                                at: puff.position(&cast.hit, 0.),
                            });
                        }
                        self.puffs.push(puff);
                    }
                }
            }
            f.tick(
                &cast.flight,
                &res.flight,
                elapsed,
                camera,
            )?;
            if !f.retired(elapsed) {
                f.live.draw(
                    &res.flight,
                    3 * f.cycle + 1,
                    f.path.start(),
                    &mut self.stream,
                    &mut draws,
                )?;
            }
            let at = f.position(&cast.flight, elapsed - f.live.born);
            if cast.frost.is_some() {
                f.contacted = elapsed >= f.contact_time();
                continue;
            }
            if elapsed < f.contact_time() {
                cue(SkullCue::Follow { cycle: f.cycle, at });
            } else if !f.contacted {
                f.contacted = true;
                if cast.name == orb::NAME {
                    orb::finish(f, cast, res, &mut self.hits, &mut cue)?;
                    continue;
                }
                let time = f.contact_time();
                let receiver_hit = f.path.hits_receiver().then_some(time);
                contacts.push((time, f.cycle, at, receiver_hit));
            }
        }
        touches.sort_by(f64::total_cmp);
        for time in touches {
            cue(SkullCue::ReceiverHit(time));
        }
        for p in &mut self.puffs {
            p.tick(&cast.hit, &res.hit, elapsed, camera)?;
            if !p.retired(elapsed) {
                p.live.draw(
                    &res.hit,
                    3 * (p.cycle & !(1u64 << 63)) + 2,
                    p.path.start(),
                    &mut self.stream,
                    &mut draws,
                )?;
            }
            let at = p.position(&cast.hit, elapsed - p.live.born);
            if elapsed < p.contact_time() {
                cue(SkullCue::Follow { cycle: p.cycle, at });
            } else if !p.contacted {
                p.contacted = true;
                cue(SkullCue::Contact {
                    cycle: p.cycle,
                    at,
                    hit_sound: None,
                    receiver_hit: None,
                });
            }
        }
        self.puffs.retain(|p| !p.contacted || !p.retired(elapsed));
        contacts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (time, token, at, receiver_hit) in contacts {
            cue(SkullCue::Contact {
                cycle: token,
                hit_sound: None,
                at,
                receiver_hit,
            });
            if receiver_hit.is_some() {
                overlays.push((time, token));
            }
        }
        for (time, token) in overlays {
            let cfg = d2r_particles::pvm::InstanceConfig {
                seed: d2r_particles::pvm::SeedPolicy::Native {
                    root_word: units::impact_seed(token as usize),
                },
                slot_rule: d2r_particles::pvm::SlotRule::Native,
                native_axes: true,
                effect_id: 1 + (token % 1_000_000) as i32,
                ..Default::default()
            };
            let inst = d2r_render::map_particles::cast::new_instance(
                res.hit.effect.program.clone(),
                cfg,
            )
            .map_err(|e| e.0)?;
            let mut live = Live::from_source_instance(inst, time);
            units::hit_context(&cast.hit.program, &mut live.inst);
            self.hits.push(MissileImpact {
                live,
                at: target.position_hd,
                dir: [0., 0., 1.],
                cycle: token,
            });
        }
        self.flights.retain(|f| {
            if !f.contacted { return true; }
            if f.retired(elapsed) { return false; }
            // Monsterlight retains terminal light particles even at zero power.
            // Retire through the same original Light.* records used by the world grid.
            if matches!(cast.name, LIGHTNING | ZAKARUM) && f.live.inst.is_stopped() {
                use d2r_render::map_particle_lights::{cached_renderers, light_samples};
                let effect = &res.flight.effect;
                if let Some(lights) = cached_renderers(&effect.effect.key, effect) {
                    let sampled = light_samples(&f.live.inst, &effect.plans, &lights, world);
                    if f.live.inst.stopped_and_drained_except(|layer| {
                        let renderers = &f.live.inst.program.layers[layer].renderers;
                        !renderers.is_empty() && lights.iter().filter(|l| l.layer == layer).count() == renderers.len()
                            && sampled.iter().filter(|s| s.layer == layer).all(|s| s.record().is_none())
                    }) { return false; }
                }
            }
            true
        });
        for h in &mut self.hits {
            if !h.retired(&cast.hit, elapsed) {
                h.tick(&cast.hit, &res.hit, elapsed, camera)?;
                h.live.draw(
                    &res.hit,
                    3 * h.cycle + 2,
                    h.at,
                    &mut self.stream,
                    &mut draws,
                )?;
            }
        }
        self.hits.retain(|h| !h.retired(&cast.hit, elapsed));
        if cast.blizzard.as_ref().is_none_or(|field| self.blizzard.finished(elapsed - cycle_start, cast.launch + field.field_life()))
            && elapsed >= cycle_start + cast.launch && self.flights.iter().all(|f| f.contacted && f.finished(elapsed))
            && self.hits.iter().all(|h| h.finished(&cast.hit, elapsed))
            && self.puffs.iter().all(|p| p.contacted && p.finished(elapsed))
        {
            self.repeat.finish(elapsed);
        }
        let arms_cue = cast.arms.as_ref().zip(res.arms.as_ref());
        let born = cycle_start + arms_cue.map_or(0., |(a, _)| a.start);
        let age = elapsed - born;
        if let Some((arms, arms_res)) = arms_cue.filter(|(a, _)| (0.0..a.duration).contains(&age)) {
            if self.arms.as_ref().is_none_or(|(id, _)| *id != cycle) {
                self.arms = Some((cycle, arms_res.instance()?));
            }
            let inst = &mut self.arms.as_mut().unwrap().1;
            inst.set_view(ViewInput {
                view: mat(world, camera),
            });
            let due = (age * HZ).floor() as u64 + 1;
            while inst.frame < due {
                inst.tick_frame(DT).map_err(|e| e.0)?;
            }
            let serial = 3 * cycle + 3;
            self.stream.instances.insert(
                serial,
                ParticleInstance {
                    serial,
                    window: (0, 0),
                    key: arms_res.effect().key.clone(),
                    world: *world,
                    spawned: born,
                    entity_id: serial,
                    source: arms.model.clone(),
                    owner: None,
                    world_bounds: [0.; 6],
                },
            );
            draws.extend(
                arms_res
                    .frames_indexed(inst, skin)?
                    .into_iter()
                    .filter(|(_, f)| enabled(f))
                    .map(|(record, data)| ParticleDraw {
                        instance: serial,
                        record,
                        frame: inst.frame as usize,
                        data: Some(data),
                    }),
            );
        } else {
            self.arms = None;
        }
        self.previous = Some(elapsed);
        Ok(draws)
    }
}

pub(in crate::bestiary_view) struct Preview {
    gpu: MapParticlesGpu,
    playback: Playback,
    lights: d2r_render::map_lights::MapLightSources,
    donor: Option<String>,
}
impl Preview {
    pub(in crate::bestiary_view) fn actor_pose(&self, cast: &Cast, elapsed: f64) -> super::CastPose {
        let (_, start) = self.playback.repeat.sample(elapsed, cast.ready_s);
        super::CastPose::at(elapsed - start, cast.duration, cast.duration)
    }

    pub(in crate::bestiary_view) fn new(
        res: &Resources,
        gpu: MapParticlesGpu,
    ) -> Result<Self, String> {
        Ok(Self {
            gpu,
            playback: Playback::new(res)?,
            lights: Default::default(),
            donor: None,
        })
    }
    pub(in crate::bestiary_view) fn stage(
        &mut self,
        cast: &Cast,
        res: &Resources,
        skin: &[M4],
        world: &M4,
        elapsed: f64,
        view: &PreviewFrame<'_>,
        cue: impl FnMut(SkullCue<'_>),
        one_shot: impl FnMut(&str, [f32; 3]),
    ) -> Result<ParticleGpuStats, String> {
        let camera = &view.authored.view;
        let draws = self.playback.advance(
            cast,
            res,
            world,
            skin,
            elapsed,
            view.cast_target(),
            camera,
            cue,
            one_shot,
        )?;
        if crate::bestiary_view::native_drag_trace()
            && (elapsed * HZ).round() as u64 % 8 == 0
        {
            let mut records = [0usize; 3];
            let mut caster_overlay = 0;
            for draw in &draws {
                if draw.instance == blizzard::OVERLAY_INSTANCE {
                    caster_overlay += 1;
                    continue;
                }
                records[((draw.instance - 1) % 3) as usize] += 1;
            }
            println!(
                "906 {} elapsed={elapsed:.6} flight={} {}={} arms={} caster_overlay={caster_overlay}",
                cast.name,
                records[0],
                if cast.nova.is_some() {
                    "puff"
                } else if cast.blizzard.is_some() {
                    "ground"
                } else if cast.name == orb::NAME {
                    "explosion"
                } else {
                    "receiver"
                },
                records[1],
                records[2]
            );
        }
        if d2r_render::map_particle_lights::cast_lights_enabled() {
            use d2r_render::map_particles::translate;
            let flight_effect = res.flight.effect.as_ref();
            let flights = self.playback.flights.iter().map(|f| {
                (
                    flight_effect.effect.key.as_str(),
                    flight_effect,
                    &f.live.inst,
                    translate(f.path.start()),
                )
            });
            let hits = self.playback.hits.iter().map(|h| {
                let effect = res.hit.effect.as_ref();
                (
                    effect.effect.key.as_str(),
                    effect,
                    &h.live.inst,
                    translate(h.at),
                )
            });
            d2r_render::map_particle_lights::cast_lights(
                flights
                    .chain(hits)
                    .chain(
                        self.playback
                            .blizzard
                            .active
                            .iter()
                            .filter_map(|(_, _, fx)| fx.light_input()),
                    )
                    .chain(self.playback.blizzard.overlay.iter().zip(&res.blizzard_overlay).map(|(live, program)| {
                        let effect = program.effect.as_ref();
                        (effect.effect.key.as_str(), effect, &live.inst, translate([world[12], world[13], world[14]]))
                    }))
                    .chain(self.playback.puffs.iter().map(|p| {
                        let effect = res.hit.effect.as_ref();
                        (
                            effect.effect.key.as_str(),
                            effect,
                            &p.live.inst,
                            translate(p.path.start()),
                        )
                    })),
                &mut self.lights,
                (elapsed * 60.) as u64,
            );
        } else {
            self.lights.points.clear();
        }
        if self.gpu.lit() {
            let light = view
                .lighting
                .as_ref()
                .ok_or("Mephisto particle lighting absent")?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = (*light.images).clone();
                self.gpu.set_lit_images(a, b).map_err(|e| e.to_string())?;
                self.donor = Some(light.donor.into());
            }
            self.gpu
                .set_environment(view.queue, light.bank, light.lights)
                .map_err(|e| e.to_string())?;
        }
        let stats = self
            .gpu
            .update(
                view.device,
                view.queue,
                &self.playback.stream,
                &draws,
                camera,
                &view.authored.projection,
            )
            .map_err(|e| e.to_string())?;
        drop(self.gpu.take_released());
        Ok(stats)
    }
    pub(in crate::bestiary_view) fn world_lights(
        &self,
    ) -> &[d2r_render::map_lights::WorldPointLight] {
        &self.lights.points
    }

    pub(in crate::bestiary_view) fn encode(
        &self,
        enc: &mut wgpu::CommandEncoder,
        view: &PreviewFrame<'_>,
        stats: &mut ParticleGpuStats,
    ) -> Result<Option<wgpu::TextureView>, String> {
        self.gpu
            .encode(enc, view.hdr, view.hdr_view, view.depth, None, stats)
            .map_err(|e| e.to_string())?;
        Ok(self.gpu.preview_transmission())
    }
}

#[doc(hidden)]
#[path = "../tests/monster_fx/mephisto.rs"]
pub mod mephisto_checks;

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture() -> (
        std::path::PathBuf,
        d2r_ui::bestiary::Bestiary,
        crate::bestiary_view::Loaded,
    ) {
        use d2r_ui::bestiary::Bestiary;
        let repo = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let game = d2r_assets::gamefiles::require();
        let mut picker = Bestiary::default();
        picker.reader = Some(Arc::new(move |p| {
            game.read(p).map_err(|e| format!("{p}: {e}"))
        }));
        picker.set_preview_skill_filter(crate::bestiary_view::supported_skill);
        picker.wait_loaded().unwrap();
        let actor = crate::bestiary_view::load_preview_actor(
            &repo,
            "mephisto",
            None,
            None,
            &wgpu::Limits::default(),
        )
        .unwrap();
        (repo, picker, actor)
    }
    #[test]
    #[ignore = "requires installed Mephisto skills, original programs and ordinary picker"]
    fn installed_mephisto_frost_nova_ring_and_receiver() {
        let (repo, mut picker, actor) = fixture();
        let read = picker.reader.clone().unwrap();
        let world = glam::Mat4::IDENTITY.to_cols_array();
        let receiver = PreviewTarget {
            position_hd: [0., 0., 14.],
            size: 2,
            alive: true,
            hostile: true,
            attackable: true,
        };
        for monster in ["mephisto", "ubermephisto"] {
            assert!(picker.select_by_name(monster) && picker.pick_skill(5));
            let cast = Cast::load(&*read, monster, 346, &actor.entity_path, &actor.set).unwrap();
            assert_eq!(
                (
                    cast.clip.as_str(),
                    cast.launch,
                    cast.row.id,
                    cast.flight.range_frames
                ),
                ("attack2", 0.4, 119, 14.)
            );
            assert_eq!(cast.flight.creation, Creation::Ring);
            assert!(
                cast.flight
                    .program
                    .ends_with("/fx_ice_frost_nova.particles")
            );
            assert_eq!(cast.hit.entity, "ice_explode");
            assert!(cast.hit.program.ends_with("/fx_ice_explode.particles"));
            assert_eq!(cast.hit.offset, [0., 4.5, 0.]);
            let frost = cast.frost.as_ref().unwrap();
            assert_eq!(frost.reach(), 24.17578125);
            let rays = frost.paths([0.; 3], receiver).unwrap();
            assert_eq!(rays.len(), 64);
            let mut touches: Vec<_> = rays
                .iter()
                .filter_map(|path| match path {
                    CastPath::Frost(ray) => ray.hit,
                    _ => unreachable!(),
                })
                .collect();
            touches.sort_unstable();
            assert!(!touches.is_empty() && touches.windows(2).all(|w| w[1] >= w[0] + 4));
            for excluded in [
                PreviewTarget {
                    position_hd: [0., 0., 48.],
                    ..receiver
                },
                PreviewTarget {
                    alive: false,
                    ..receiver
                },
                PreviewTarget {
                    hostile: false,
                    ..receiver
                },
                PreviewTarget {
                    attackable: false,
                    ..receiver
                },
            ] {
                let other = frost.paths([0.; 3], excluded).unwrap();
                for (ray, miss) in rays.iter().zip(other) {
                    assert!(matches!(&miss, CastPath::Frost(r) if r.hit.is_none()));
                    let a = ray.position(&cast.flight, 0.56);
                    let b = ray.start();
                    assert_eq!(a, miss.position(&cast.flight, 0.56));
                    assert!(((a[0] - b[0]).hypot(a[2] - b[2]) - frost.reach()).abs() < 0.001);
                    assert_eq!(ray.duration(), 0.56);
                    assert_eq!(ray.movement(&cast.flight, 0.56).1, [0.; 3]);
                }
            }
            let res = Resources::load(&repo, &cast, &actor.set).unwrap();
            let mut play = Playback::new(&res).unwrap();
            let mut hit_times = Vec::new();
            let mut sounds = Vec::new();
            let mut drawn = [false; 3];
            let mut live_rays = std::collections::BTreeSet::new();
            let mut starts = [0.; 2];
            let end = 45.;
            let mut t = 0.;
            let mut step = 0;
            loop {
                let (cycle, start) = play.repeat.sample(t, cast.ready_s);
                if cycle == 2 { break; }
                starts[cycle as usize] = start;
                let pose = actor
                    .set
                    .pose_matrices(&cast.clip, cast.pose_seconds(play.repeat, t))
                    .unwrap();
                let draws = play
                    .advance(
                        &cast,
                        &res,
                        &world,
                        &pose.skin,
                        t,
                        receiver,
                        &world,
                        |cue| match cue {
                            SkullCue::ReceiverHit(time) => hit_times.push(time),
                            _ => panic!(
                                "Frost Nova uses one ring sound and nonterminal receiver contact"
                            ),
                        },
                        |name, _| sounds.push(name.to_owned()),
                    )
                    .unwrap();
                for d in draws {
                    let group = ((d.instance - 1) % 3) as usize;
                    drawn[group] = true;
                    if group == 0 {
                        live_rays.insert(d.instance);
                    }
                }
                if t >= end {
                    break;
                }
                t = (t + [0.06, 0.137, 0.083][step % 3]).min(end);
                step += 1;
            }
            let expected: Vec<_> = (0..2)
                .flat_map(|cycle| {
                    touches.iter().map(move |tick| {
                        starts[cycle] + cast.launch + f64::from(*tick) / 25.
                    })
                })
                .collect();
            assert_eq!(hit_times, expected);
            assert_eq!(
                sounds,
                ["sorceress_cast_cold", "sorceress_frostnova"].repeat(2)
            );
            assert_eq!(drawn, [true; 3]);
            assert_eq!(live_rays.len(), 128);
            drop(play);
            let fresh = Playback::new(&res).unwrap();
            assert!(
                fresh.previous.is_none()
                    && fresh.flights.is_empty()
                    && fresh.hits.is_empty()
                    && fresh.arms.is_none()
            );
            println!(
                "BE5 {monster} MephFrostNova346: slot5, 128 drawn rays in two rings, hit times {hit_times:?}, original ice overlay/arms and both cast/travel cues"
            );
        }
    }
    #[test]
    #[ignore = "requires installed game sources and the ordinary Bestiary picker"]
    fn installed_mephisto_prime_lightning_picker_contact_and_draws() {
        let (repo, mut picker, actor) = fixture();
        let read = picker.reader.clone().unwrap();
        let world = glam::Mat4::IDENTITY.to_cols_array();
        let view = glam::Mat4::look_at_rh(
            glam::Vec3::new(10., 20., -35.),
            glam::Vec3::ZERO,
            glam::Vec3::Y,
        )
        .to_cols_array();
        let target = PreviewTarget {
            position_hd: [0., 0., 24.],
            size: 2,
            alive: true,
            hostile: true,
            attackable: true,
        };
        for monster in ["mephisto", "ubermephisto"] {
            assert!(picker.select_by_name(monster) && picker.pick_skill(1));
            let cast = Cast::load(&*read, monster, 185, &actor.entity_path, &actor.set).unwrap();
            let res = Resources::load(&repo, &cast, &actor.set).unwrap();
            assert_eq!(
                (
                    cast.clip.as_str(),
                    cast.launch,
                    cast.row.id,
                    cast.flight.offset
                ),
                ("attack2", 0.4, 170, [0., 3., 0.])
            );
            assert_eq!(cast.sound, "mephisto_lightning_cast");
            let mut p = Playback::new(&res).unwrap();
            let mut drawn = [false; 3];
            let mut contacts = Vec::new();
            let mut sounds = 0;
            let path = SkullFlight::open_receiver(&cast.row, [0.; 3], [0., 24.], target).unwrap();
            assert!(path.hits_receiver());
            let mut starts = [0.; 2];
            for step in 0..(45 * 30) {
                let elapsed = step as f64 / 30.;
                let (cycle, start) = p.repeat.sample(elapsed, cast.ready_s);
                if cycle == 2 { break; }
                starts[cycle as usize] = start;
                let pose = actor
                    .set
                    .pose_matrices(&cast.clip, cast.pose_seconds(p.repeat, elapsed))
                    .unwrap();
                let draws = p
                    .advance(
                        &cast,
                        &res,
                        &world,
                        &pose.skin,
                        elapsed,
                        target,
                        &view,
                        |cue| {
                            if let SkullCue::Contact { receiver_hit, .. } = cue {
                                contacts.push(receiver_hit.unwrap());
                            }
                        },
                        |_, _| sounds += 1,
                    )
                    .unwrap();
                for d in draws {
                    drawn[((d.instance - 1) % 3) as usize] = true;
                }
            }
            assert_eq!(drawn, [true; 3]);
            assert_eq!(contacts.len(), 2);
            assert_eq!(sounds, 2);
            for (i, c) in contacts.iter().enumerate() {
                assert!(
                    (c - (starts[i] + cast.launch + path.contact.time_s())).abs()
                        < 1e-7
                );
            }
            drop(p);
            let mut fresh = Playback::new(&res).unwrap();
            let pose = actor.set.pose_matrices(&cast.clip, 0.).unwrap();
            let miss = PreviewTarget {
                attackable: false,
                ..target
            };
            fresh
                .advance(
                    &cast,
                    &res,
                    &world,
                    &pose.skin,
                    0.,
                    miss,
                    &view,
                    |_| panic!("stale flight"),
                    |_, _| {},
                )
                .unwrap();
            fresh
                .advance(
                    &cast,
                    &res,
                    &world,
                    &pose.skin,
                    cast.launch + f64::from(cast.flight.range_s() + cast.duration),
                    miss,
                    &view,
                    |cue| {
                        if let SkullCue::Contact { receiver_hit, .. } = cue {
                            assert!(receiver_hit.is_none());
                        }
                    },
                    |_, _| {},
                )
                .unwrap();
            assert!(fresh.hits.is_empty() && fresh.arms.is_none());
            println!(
                "BE5 {monster} PrimeLightning 185 missile 170 release={} second_cast={} contacts={contacts:?} flight/target/posed-arms={drawn:?}",
                cast.launch, starts[1]
            );
        }
    }

    #[test]
    #[ignore = "requires installed Mephisto family rows, renderer sources and normal picker"]
    fn installed_mephisto_prime_bolt_picker_and_remote_paths() {
        let (repo, mut picker, actor) = fixture();
        let read = picker.reader.clone().unwrap();
        let world = glam::Mat4::IDENTITY.to_cols_array();
        let target = PreviewTarget {
            position_hd: [0., 0., 20.],
            size: 2,
            alive: true,
            hostile: true,
            attackable: true,
        };
        for (monster, count) in [("mephisto", 8), ("ubermephisto", 22)] {
            assert!(picker.select_by_name(monster) && picker.pick_skill(2));
            let cast = Cast::load(&*read, monster, 186, &actor.entity_path, &actor.set).unwrap();
            assert_eq!(
                (
                    cast.name,
                    cast.row.id,
                    cast.launch,
                    cast.flight.range_frames,
                    cast.flight.offset
                ),
                (BOLT, 56, 0.4, 77., [0., -0.25, 0.])
            );
            let res = Resources::load(&repo, &cast, &actor.set).unwrap();
            let volley = cast.volley.as_ref().unwrap();
            let paths = volley.paths(&cast.row, [0.; 3], target).unwrap();
            assert_eq!(paths.len(), count);
            let hits = paths.iter().filter(|p| p.hits_receiver()).count();
            assert!(hits > 0 && hits < count);
            for path in &paths {
                assert_eq!(
                    path.position(&cast.flight, 0.),
                    path.position(&cast.flight, 1. / 25.)
                );
                assert_ne!(
                    path.position(&cast.flight, 1. / 25.),
                    path.position(&cast.flight, 2. / 25.)
                );
                assert_eq!(path.hits_receiver(), path.duration() < 77. / 25.);
            }
            let miss = PreviewTarget {
                hostile: false,
                ..target
            };
            assert!(
                volley
                    .paths(&cast.row, [0.; 3], miss)
                    .unwrap()
                    .iter()
                    .all(|p| !p.hits_receiver() && p.duration() == 77. / 25.)
            );
            let mut playback = Playback::new(&res).unwrap();
            let mut contacts = Vec::new();
            let mut launches = 0;
            let mut casts = 0;
            let mut drawn = [false; 3];
            // Irregular frame boundaries cross classic movement ticks and multiple lane hits.
            let mut starts = [0.; 2];
            let end = 45.;
            let mut time = 0.;
            let mut step = 0;
            loop {
                let (cycle, start) = playback.repeat.sample(time, cast.ready_s);
                if cycle == 2 { break; }
                starts[cycle as usize] = start;
                let pose = actor
                    .set
                    .pose_matrices(&cast.clip, cast.pose_seconds(playback.repeat, time))
                    .unwrap();
                let draws = playback
                    .advance(
                        &cast,
                        &res,
                        &world,
                        &pose.skin,
                        time,
                        target,
                        &world,
                        |cue| match cue {
                            SkullCue::Launch { name, .. } => {
                                assert_eq!(name, "sorceress_chargedbolt_1");
                                launches += 1;
                            }
                            SkullCue::Contact {
                                cycle,
                                receiver_hit,
                                ..
                            } => contacts.push((cycle, receiver_hit)),
                            _ => {}
                        },
                        |name, _| {
                            assert_eq!(name, "mephisto_chargedbolt_cast");
                            casts += 1;
                        },
                    )
                    .unwrap();
                for d in draws {
                    drawn[((d.instance - 1) % 3) as usize] = true;
                }
                if time >= end {
                    break;
                }
                time = (time + [0.040, 0.087, 0.133][step % 3]).min(end);
                step += 1;
            }
            assert_eq!((launches, casts, drawn), (2 * count, 2, [true; 3]));
            assert_eq!(contacts.len(), 2 * count);
            assert_eq!(
                contacts.iter().filter(|(_, hit)| hit.is_some()).count(),
                2 * hits
            );
            for (token, time) in contacts {
                let p = &paths[token as usize % count];
                assert_eq!(time.is_some(), p.hits_receiver());
                if let Some(actual) = time {
                    let expected =
                        starts[token as usize / count] + cast.launch + p.duration();
                    assert!((expected - actual).abs() < 0.000001);
                }
            }
            drop(playback);
            let fresh = Playback::new(&res).unwrap();
            assert!(fresh.flights.is_empty() && fresh.hits.is_empty() && fresh.arms.is_none());
            println!(
                "BE5 {monster} PrimeBolt186 lanes={count} hits={hits} misses={} each of two cycles, remote updates=77, flight/target/arms={drawn:?}",
                count - hits
            );
        }
    }

    #[test]
    #[ignore = "requires installed Mephisto family effects and ordinary picker"]
    fn installed_mephisto_missile_334_picker_and_impact() {
        let (repo, mut picker, actor) = fixture();
        let read = picker.reader.clone().unwrap();
        let world = glam::Mat4::IDENTITY.to_cols_array();
        let target = PreviewTarget {
            position_hd: [0., 0., 20.],
            size: 2,
            alive: true,
            hostile: true,
            attackable: true,
        };
        for monster in ["mephisto", "ubermephisto"] {
            assert!(picker.select_by_name(monster) && picker.pick_skill(4));
            let cast = Cast::load(&*read, monster, 334, &actor.entity_path, &actor.set).unwrap();
            assert_eq!(
                (
                    cast.clip.as_str(),
                    cast.launch,
                    cast.row.id,
                    cast.flight.vel,
                    cast.flight.range_frames
                ),
                ("attack2", 0.4, 276, 24, 40.)
            );
            assert!(
                cast.flight
                    .program
                    .ends_with("/vfx_mephisto_missile.particles")
            );
            assert!(
                cast.hit
                    .program
                    .ends_with("/vfx_mephisto_missile_explode.particles")
            );
            assert_eq!(
                (cast.flight.offset, cast.hit.offset, cast.hit.range_frames),
                ([0., 3., 0.], [0., 4., 0.], 12.)
            );
            assert_eq!(cast.sound, "");
            let res = Resources::load(&repo, &cast, &actor.set).unwrap();
            for hit in [true, false] {
                let target = PreviewTarget {
                    hostile: hit,
                    ..target
                };
                let path =
                    SkullFlight::open_receiver(&cast.row, [0.; 3], [0., 20.], target).unwrap();
                let travel = path.contact.time_s();
                assert_eq!(path.hits_receiver(), hit);
                assert_eq!(path.hit.explosion.is_some(), hit);
                assert_eq!(
                    path.hit.hit_sound.as_deref(),
                    hit.then_some("sorceress_fireball_impact_1")
                );
                assert!(if hit {
                    travel < 1.6
                } else {
                    (travel - 1.6).abs() < 1e-6
                });
                let mut play = Playback::new(&res).unwrap();
                let mut records = [false; 3];
                let mut launches = 0;
                let mut ends = Vec::new();
                let end = 45.;
                let mut t = 0.;
                let mut step = 0;
                loop {
                    let (cycle, start) = play.repeat.sample(t, cast.ready_s);
                    if cycle == 2 { break; }
                    let pose = actor
                        .set
                        .pose_matrices(&cast.clip, cast.pose_seconds(play.repeat, t))
                        .unwrap();
                    let draws = play
                        .advance(
                            &cast,
                            &res,
                            &world,
                            &pose.skin,
                            t,
                            target,
                            &world,
                            |cue| match cue {
                                SkullCue::Launch { name, .. } => {
                                    assert_eq!(name, "mephisto_orb");
                                    launches += 1;
                                }
                                SkullCue::Contact {
                                    at,
                                    cycle,
                                    hit_sound,
                                    receiver_hit,
                                } => {
                                    assert_eq!(at, path.impact);
                                    assert_eq!(
                                        hit_sound,
                                        hit.then_some("sorceress_fireball_impact_1")
                                    );
                                    assert_eq!(receiver_hit.is_some(), hit);
                                    if let Some(time) = receiver_hit {
                                        assert!(
                                            (time
                                                - (start
                                                    + cast.launch
                                                    + travel))
                                                .abs()
                                                < 1e-6
                                        );
                                    }
                                    ends.push(cycle);
                                }
                                _ => {}
                            },
                            |name, _| assert!(name.is_empty()),
                        )
                        .unwrap();
                    for draw in draws {
                        records[((draw.instance - 1) % 3) as usize] = true;
                    }
                    for effect in &play.hits {
                        let cell = orb::cell_centre(path.impact);
                        assert_eq!(effect.at, cell);
                        assert_eq!(effect.at[0].rem_euclid(2.), 1.);
                        assert_eq!(effect.at[2].rem_euclid(2.), 1.);
                        assert_eq!(effect.dir, path.heading());
                    }
                    if t == end {
                        break;
                    }
                    t = (t + [0.043, 0.090, 0.129][step % 3]).min(end);
                    step += 1;
                }
                assert_eq!(
                    (launches, ends, records),
                    (2, vec![0, 1], [true, hit, true])
                );
                drop(play);
                let fresh = Playback::new(&res).unwrap();
                assert!(
                    fresh.previous.is_none()
                        && fresh.flights.is_empty()
                        && fresh.hits.is_empty()
                        && fresh.arms.is_none()
                );
                println!(
                    "BE5 {monster} MephistoMissile334 two casts: hit={hit} travel={travel:.3}s, flight/explosion/arms={records:?}"
                );
            }
        }
    }
    #[test]
    fn zakarum_lightning_slot_is_cantor_skill2_only() {
        for monster in CANTORS {
            assert_eq!(slot(monster, 332), Some(2));
            assert_eq!(slot(monster, 185), None);
        }
        assert_eq!(slot("mephisto", 332), None);
        assert_eq!(slot("ubermephisto", 332), None);
        assert_eq!(slot("zealot1", 332), None);
    }
    #[test]
    #[ignore = "requires installed cantor1 sources and the ordinary Bestiary picker"]
    fn installed_cantor_zakarum_lightning_reuses_prime_lightning_flight_and_contact() {
        let (repo, mut picker, meph) = fixture();
        let read = picker.reader.clone().unwrap();
        let actor = crate::bestiary_view::load_preview_actor(
            &repo,
            "cantor1",
            None,
            None,
            &wgpu::Limits::default(),
        )
        .unwrap();
        assert_eq!(actor.entity_path, CANTOR_RIG);
        let world = glam::Mat4::IDENTITY.to_cols_array();
        let view = glam::Mat4::look_at_rh(
            glam::Vec3::new(10., 20., -35.),
            glam::Vec3::ZERO,
            glam::Vec3::Y,
        )
        .to_cols_array();
        let target = PreviewTarget {
            position_hd: [0., 0., 24.],
            size: 2,
            alive: true,
            hostile: true,
            attackable: true,
        };
        let prime = Cast::load(&*read, "mephisto", 185, &meph.entity_path, &meph.set).unwrap();
        for monster in CANTORS {
            assert!(picker.select_by_name(monster) && picker.pick_skill(2));
            let cast = Cast::load(&*read, monster, 332, &actor.entity_path, &actor.set).unwrap();
            // Classic ZPS1HTH: 10 frames, speed 168, action-2 event on frame 7 -> 11 ticks.
            assert_eq!(
                (cast.clip.as_str(), cast.row.id, cast.name),
                ("skill1", 170, ZAKARUM)
            );
            assert!((cast.launch - 11. / 25.).abs() < 1e-9, "{}", cast.launch);
            assert!(cast.arms.is_none());
            assert_eq!(cast.sound, "sorceress_cast_lightning");
            assert_eq!(
                (cast.flight.program.as_str(), cast.hit.program.as_str(), cast.flight.offset),
                (prime.flight.program.as_str(), prime.hit.program.as_str(), prime.flight.offset)
            );
            assert_eq!(cast.omissions.len(), 2, "{:?}", cast.omissions);
            assert!(cast.omissions.iter().any(|o| o.starts_with("release marker MISSING")));
            assert!(
                cast.omissions
                    .iter()
                    .any(|o| o.starts_with("castoverlay light_cast_1 WITHHELD"))
            );
            let res = Resources::load(&repo, &cast, &actor.set).unwrap();
            assert!(res.arms.is_none());
            let mut p = Playback::new(&res).unwrap();
            let mut drawn = [false; 3];
            let mut contacts = Vec::new();
            let mut sounds = Vec::new();
            let path = SkullFlight::open_receiver(&cast.row, [0.; 3], [0., 24.], target).unwrap();
            assert!(path.hits_receiver());
            let mut starts = [0.; 2];
            for step in 0..(45 * 30) {
                let elapsed = step as f64 / 30.;
                let (cycle, start) = p.repeat.sample(elapsed, cast.ready_s);
                if cycle == 2 { break; }
                starts[cycle as usize] = start;
                let pose = actor
                    .set
                    .pose_matrices(&cast.clip, cast.pose_seconds(p.repeat, elapsed))
                    .unwrap();
                let draws = p
                    .advance(
                        &cast,
                        &res,
                        &world,
                        &pose.skin,
                        elapsed,
                        target,
                        &view,
                        |cue| {
                            if let SkullCue::Contact { receiver_hit, .. } = cue {
                                contacts.push(receiver_hit.unwrap());
                            }
                        },
                        |name, _| sounds.push(name.to_owned()),
                    )
                    .unwrap();
                for d in draws {
                    drawn[((d.instance - 1) % 3) as usize] = true;
                }
                assert!(p.arms.is_none());
            }
            // Flight and lightning hit overlay draw; the skill1 clip has no arm effect.
            assert_eq!(drawn, [true, true, false]);
            assert_eq!(contacts.len(), 2);
            assert_eq!(sounds, ["sorceress_cast_lightning"].repeat(2));
            for (i, c) in contacts.iter().enumerate() {
                assert!(
                    (c - (starts[i] + cast.launch + path.contact.time_s())).abs()
                        < 1e-7
                );
            }
            drop(p);
            let fresh = Playback::new(&res).unwrap();
            assert!(
                fresh.previous.is_none()
                    && fresh.flights.is_empty()
                    && fresh.hits.is_empty()
                    && fresh.arms.is_none()
            );
            println!(
                "BE5 {monster} ZakarumLightning 332 missile 170 release={} second_cast={} contacts={contacts:?} flight/hit/arms={drawn:?} omissions={:?}",
                cast.launch, starts[1], cast.omissions
            );
        }
    }
}
