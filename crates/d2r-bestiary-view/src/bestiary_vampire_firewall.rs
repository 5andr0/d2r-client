//! VampireFirewall uses the caster's installed SC timing and HD skill state.
//! The wall route schedules the individual flames. The moving maker effect
//! and wall obstruction along the maker path remain unverified.
use super::super::reuse::VAMPIRES;
use super::*;

const ID: u16 = 170;
const NAME: &str = "VampireFirewall";

pub(super) fn slot(monster: &str, id: u16) -> Option<u8> {
    if id != ID {
        return None;
    }
    if monster == "summoner" {
        Some(4)
    } else if VAMPIRES.contains(&monster) {
        Some(2)
    } else {
        None
    }
}

pub(super) fn load(read: Read<'_>, monster: &str, entity: &str, rig: &ActorSet) -> Result<DiabloCast, String> {
    let expected = slot(monster, ID).ok_or("no VampireFirewall slot")?;
    let monsters = tsv_rows(&read(MONSTATS)?);
    let m = find(&monsters, "Id", monster).ok_or_else(|| format!("missing {monster} monstats"))?;
    let name = cell(m, &format!("Skill{expected}"));
    let mode = cell(m, &format!("Sk{expected}mode"));
    if name != NAME || mode != "SC" {
        return Err(format!("{monster} Skill{expected} is {name} {mode}, not {NAME} SC"));
    }
    let (tables, skill) = wall::tables(read, u32::from(ID), NAME)?;
    if cell(&skill, "skill") != NAME || int(&skill, "cltdofunc") != Some(26) {
        return Err("unexpected VampireFirewall skill row".into());
    }
    let states = json_of(read, &installed_state_machine(read, entity)?)?;
    let (_, clip) = skill_clip(&states, u32::from(ID), mode)?;
    let duration = rig.duration(&clip).map_err(|e| e.to_string())?;
    let cof = format!("{}{mode}HTH", cell(m, "Code"));
    let anim = classic::read_animdata(&read(classic::ANIMDATA)?, &cof)?;
    let &[(frame, 2)] = anim.events.as_slice() else {
        return Err(format!("{cof}: expected a single cast action marker"));
    };
    let release = classic::event_tick(frame, anim.speed).ok_or_else(|| format!("{cof}: invalid speed"))?;
    let mut plan = wall::flame_plan(u32::from(ID), NAME, &tables);
    plan.range_frames = tables.flame_range as f32;
    let bytes = read(MISSILES_TXT)?;
    let row = MissileRow::find(&Tsv::parse(&bytes), &tables.flame).ok_or("missing vampirefirewall collision row")?;
    let mut compounds = BTreeMap::new();
    if !row.travel_sound.is_empty() {
        let sounds = tsv_rows(&read("data/global/excel/sounds.txt")?);
        let voice = find(&sounds, "Sound", &row.travel_sound)
            .ok_or_else(|| format!("missing original sound {}", row.travel_sound))?;
        compounds.insert(row.travel_sound.clone(), int(voice, "Compound").unwrap_or(0));
    }
    // Prepare every mounted program alongside the flames. The Summoner binds skill1 to its torso.
    let folder = entity.strip_suffix(".json").ok_or("invalid caster entity path")?;
    let source = json_of(read, &format!("{folder}/animation/combined.timelines"))?;
    let (events, seconds) = clips::clip_fx(&source, &clip)?;
    let [event] = events.as_slice() else {
        return Err(format!("{monster}: expected one cast mount"));
    };
    let (pulse, timelines) = if monster == "summoner" {
        if event.kind != "SpawnObjectEffect" || event.bone != "torso" || event.time != 0. || event.duration <= 0. {
            return Err(format!("{monster}: unexpected {clip} object effect"));
        }
        let model = clips::part_model(&json_of(read, entity)?, &event.bone)
            .ok_or_else(|| format!("{monster}: no model for {}", event.bone))?;
        let pulse = event.played().then(|| PulseSpec {
            event: event.clone(),
            model,
        });
        (pulse, BTreeMap::new())
    } else {
        if !event.played()
            || event.bone != "L_Wrist"
            || event.kind != "SpawnVFX"
            || !event
                .program
                .eq_ignore_ascii_case(crate::bestiary_view::fx::vampire_cast::PROGRAM)
        {
            return Err(format!("{monster}: unexpected {clip} cast wrist"));
        }
        let mount = clips::clip_plan(plan.skill, NAME, &event.program, seconds);
        plan.subs.push(api::unit_sub(mount));
        (None, BTreeMap::from([(clip.clone(), (events, seconds))]))
    };
    let period = ((duration * CLASSIC_HZ).ceil() as u32)
        .max(release + tables.maker_range as u32 + tables.flame_range as u32 + 1);
    println!(
        "906 bestiary prepared {monster} {NAME} slot={expected} clip={clip} cof={cof} release_tick={release} maker={} vel={} range={} flame={} range={} program={}",
        tables.maker, tables.maker_vel, tables.maker_range, tables.flame, tables.flame_range, tables.program
    );
    Ok(DiabloCast {
        route: Route::VampireWall(tables, pulse),
        steps: vec![clips::Step {
            clip,
            start: 0.,
            length: duration,
            clip_s: duration,
        }],
        timelines,
        rows: BTreeMap::from([(plan.program.clone(), row)]),
        plan,
        compounds,
        release,
        period,
        placement_reach_hd: 0.,
        placement: Default::default(),
        start_sound: cell(&skill, "stsound").into(),
        neutral_s: rig.duration("neutral").map_err(|e| e.to_string())?,
    })
}

pub(super) fn flames(plan: &MissilePlan, ctx: &CastInput, tables: &wall::FireWallTables) -> Vec<EffectUnit> {
    let mut units = api::primefirewall::spawn_prime_wall(plan, ctx, tables);
    for (index, unit) in units.iter_mut().enumerate() {
        unit.label = if index == 0 {
            "VampireFirewall centre flame"
        } else {
            "VampireFirewall flame"
        }
        .into();
        unit.policies.clear();
    }
    if let Some(first) = units.first_mut() {
        first.policies.push(format!(
            "{} release {} s, {} range {} ticks, {} path only (moving effect and obstruction unresolved)",
            NAME, ctx.release.time, tables.flame, tables.flame_range, tables.maker
        ));
    }
    units
}

/// SpawnObjectEffect on the Summoner's visible torso uses the actor's current skin.
/// The generic clip mount only has the hidden unit-part meshes.
pub(super) struct PulseSpec {
    pub event: clips::ClipFx,
    pub model: String,
}

pub(super) struct Pulse {
    start: f64,
    instance: Box<d2r_particles::pvm::EffectInstance>,
}

impl Pulse {
    pub(super) fn stage(
        state: &mut Option<Self>,
        event: &clips::ClipFx,
        source: &crate::bestiary_view::fx::TimelineObject,
        start: f64,
        elapsed: f64,
        skin: &[M4],
        world: &M4,
        view: &M4,
        stream: &mut d2r_render::map_particles::ParticleStreamer,
        draws: &mut Vec<d2r_render::map_particles::ParticleDraw>,
    ) -> Result<(), String> {
        use super::super::effect_preview::{DT, HZ};
        use d2r_render::map_particles::{ParticleDraw, ParticleInstance, live_skull::enabled, mat};

        let age = elapsed - start;
        let life = f64::from(event.duration);
        if age < 0.
            || age >= life + f64::from(d2r_render::map_particles::cast::AFTER_RANGE_CAP_S)
            || (event.hard_kill && age >= life)
        {
            *state = None;
            return Ok(());
        }
        if state.as_ref().is_none_or(|pulse| pulse.start != start) {
            *state = Some(Self {
                start,
                instance: Box::new(source.instance()?),
            });
        }
        let inst = &mut state.as_mut().unwrap().instance;
        inst.set_view(d2r_particles::pvm::runtime::ViewInput { view: mat(world, view) });
        let due = (age * HZ).floor() as u64 + 1;
        while inst.frame < due {
            if inst.frame as f64 / HZ >= life && !inst.is_stopped() {
                inst.stop_effect();
            }
            inst.tick_frame(DT).map_err(|e| e.0)?;
        }
        if inst.stopped_and_drained() {
            return Ok(());
        }
        // CastFx uses the reserved high serial range. This stream has one torso mount.
        const SERIAL: u64 = 1;
        let first = draws.len();
        for (record, data) in source.frames_indexed(inst, skin)? {
            if enabled(&data) {
                draws.push(ParticleDraw {
                    instance: SERIAL,
                    record,
                    frame: inst.frame as usize,
                    data: Some(data),
                });
            }
        }
        if draws.len() > first {
            stream.instances.insert(
                SERIAL,
                ParticleInstance {
                    serial: SERIAL,
                    window: (0, 0),
                    key: source.effect().key.clone(),
                    world: *world,
                    spawned: start,
                    entity_id: SERIAL,
                    source: event.program.clone(),
                    owner: None,
                    world_bounds: [0.; 6],
                },
            );
        }
        Ok(())
    }
}
