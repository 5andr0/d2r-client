//! Cursecast, the target-centred curse waves and the living player's state overlay.

use std::{cell::RefCell, collections::BTreeMap, path::Path, sync::Arc};

use glam::{Mat4, Quat, Vec3};
use d2r_game::missile_collision::{aim_q12, q16_to_world, step_q16, world_to_q16};
use d2r_particles::pvm::{EffectInstance, bind::SamplerKind, native_host::Pose, runtime::ViewInput};
use d2r_render::map_particles::{Catalogue, ParticleDraw, ParticleInstance, M4, ParticleStreamer, mat, translate};
use d2r_render::map_actor::ActorSet;
use d2r_render::map_particles::cast::{AFTER_RANGE_CAP_S, Read};
use d2r_render::map_particles::castapi::{curse_area::{AreaOwner, AreaProfile}, curse::CURSE_HIT_RUNNING_S};
use d2r_render::map_particles::castapi::diabprison::HD_PER_SUBTILE;
use d2r_render::map_particles::diablo::{CLASSIC_HZ, classic_subtiles_per_frame, heading_quat};
use d2r_render::map_particles::particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources};
use d2r_render::map_particles::live_skull::enabled;
use d2r_render::map_units::D2Seed;

use super::{CurseCast, CurseEffect, CurseTarget};
use super::super::effect_preview::{HZ, Live, Program, Sim, captured_extent};
use super::super::skull::fx::PreviewFrame;
use crate::bestiary_view::fx::TimelineObject;

fn seconds(classic_ticks: u32) -> f64 { f64::from(classic_ticks) / f64::from(CLASSIC_HZ) }

struct MountedProfile {
    area: AreaProfile,
    field_limit: usize,
    relative_draws: Vec<bool>,
}

fn owner_relative_lower_resist(cache: &str) -> Result<bool, String> {
    match cache {
        "$00000032" | "$0000010B" => Ok(false),
        // Burst children emit positions in world axes relative to the owner translation.
        "$00000147" | "$000001C8" => Ok(true),
        _ => Err(format!("unqualified Lower Resist render position in {cache}")),
    }
}

impl MountedProfile {
    fn load(overlay: &Program, key: &str, field_limit: usize) -> Result<Self, String> {
        let relative_draws = overlay.effect.configs.iter()
            .map(|record| owner_relative_lower_resist(&overlay.effect.program.layers[record.layer].source_uid))
            .collect::<Result<_, _>>()?;
        Ok(Self { area: AreaProfile::load(key)?, field_limit, relative_draws })
    }

    fn place_relative_draws(&self, instance: u64, inst: &EffectInstance,
        stream: &mut ParticleStreamer, draws: &mut [ParticleDraw]) -> Result<(), String>
    {
        // Source-owner IDs fit i32. Use a separate draw identity without advancing the simulation seed/serial.
        let relative_instance = instance | (1 << 63);
        let mut relative = draws.iter_mut().filter(|draw| self.relative_draws[draw.record]);
        if let Some(first) = relative.next() {
            let source = inst.source_provider().ok_or("missing Lower Resist draw source step")?;
            let pose = source.transform().frame().owner().ok_or("missing Lower Resist draw pose")?;
            let mut placement = stream.instances[&instance].clone();
            placement.serial = relative_instance;
            placement.world = translate(pose.current.pose.t);
            stream.instances.insert(relative_instance, placement);
            for draw in std::iter::once(first).chain(relative) { draw.instance = relative_instance; }
        }
        Ok(())
    }
}

struct CursePrograms {
    cast: Arc<Program>,
    area: Arc<Program>,
    area_profile: AreaProfile,
    overlay: Program,
    mounted_profile: Option<MountedProfile>,
    application: Option<Arc<Program>>,
    flash: Option<Program>,
    pulse: Option<TimelineObject>,
    caster_extent: [f32; 3],
    receiver_extent: [f32; 3],
    necklace_extent: Option<[f32; 3]>,
}

impl CursePrograms {
    fn load(repo: &Path, cast: &CurseCast, actor: &ActorSet,
        shared: Option<(&CurseCast, &CursePrograms)>) -> Result<Self, String>
    {
        let shared_cast = shared.filter(|(first, _)| first.cast.program == cast.cast.program && first.cast.offset == cast.cast.offset
            && first.cast.hard_kill == cast.cast.hard_kill && first.client.cast == cast.client.cast
            && first.client.cast_velocity == cast.client.cast_velocity).map(|(_, programs)| &programs.cast);
        let cast_program = match shared_cast {
            Some(program) => Arc::clone(program),
            None => Arc::new(load_cast_program(repo, cast)?),
        };
        let area = if let Some((_, programs)) = shared.filter(|(first, _)| first.area.program == cast.area.program && first.area.offset == cast.area.offset
            && first.area.hard_kill == cast.area.hard_kill && first.client.area == cast.client.area)
        {
            programs.area.clone()
        } else { Arc::new(load_area(repo, cast)?) };
        let overlay = load_overlay(repo, cast)?;
        let mounted_profile = match overlay.sim {
            Sim::CurseMounted { field_limit, .. } => Some(MountedProfile::load(&overlay, &cast.overlay.program, field_limit)?),
            _ => None,
        };
        let application = cast.application.as_ref().map(|effect| {
            if let Some((_, programs)) = shared.filter(|(first, _)| first.application.as_ref().is_some_and(|other|
                other.program == effect.program && other.offset == effect.offset && other.hard_kill == effect.hard_kill))
            {
                return Ok(programs.application.as_ref().expect("shared application was validated").clone());
            }
            load_program(repo, "application", effect, Sim::Flash { active_s: CURSE_HIT_RUNNING_S },
                f64::from(CURSE_HIT_RUNNING_S)).map(Arc::new)
        }).transpose()?;
        let flash = cast.flash.as_ref().map(|flash| load_program(repo, "necklace", &flash.effect,
            Sim::Flash { active_s: flash.life_s as f32 }, flash.life_s)).transpose()?;
        let pulse = cast.pulse.as_ref().map(|pulse| TimelineObject::load(repo, actor, &pulse.program, &pulse.model)).transpose()?;
        let caster_extent = captured_extent(&cast_program)?;
        let mut state = captured_extent(&overlay)?;
        if let Some(application) = &application {
            let [radius, min_y, max_y] = captured_extent(application)?;
            state = [state[0].max(radius), state[1].min(min_y), state[2].max(max_y)];
        }
        let [area_radius, area_min_y, area_max_y] = captured_extent(&area)?;
        let disc_hd = cast.client.drop_radius_subtiles() as f32 * HD_PER_SUBTILE;
        let grid_snap_hd = std::f32::consts::SQRT_2 * HD_PER_SUBTILE * 0.5;
        let receiver_extent = [state[0].max(area_radius + disc_hd + grid_snap_hd), state[1].min(area_min_y), state[2].max(area_max_y)];
        let necklace_extent = flash.as_ref().map(captured_extent).transpose()?;
        let area_profile = AreaProfile::load(&cast.area.program)?;
        Ok(Self { cast: cast_program, area, area_profile, overlay, mounted_profile, application, flash, pulse, caster_extent, receiver_extent, necklace_extent })
    }

    fn effects(&self) -> impl Iterator<Item = &Arc<d2r_render::map_particles::ParticleEffect>> {
        [self.cast.as_ref(), self.area.as_ref(), &self.overlay].into_iter().chain(self.flash.as_ref()).chain(self.application.as_deref())
            .map(|program| &program.effect.effect).chain(self.pulse.iter().map(TimelineObject::effect))
    }
}

fn prepare_sources<'a>(repo: &Path, programs: impl IntoIterator<Item = &'a CursePrograms>) -> Result<Arc<PreviewSources>, String> {
    let mut effects = BTreeMap::new();
    for effect in programs.into_iter().flat_map(CursePrograms::effects) {
        if let Some(previous) = effects.insert(effect.key.clone(), Arc::clone(effect))
            && !Arc::ptr_eq(&previous, effect)
        {
            return Err(format!("distinct original curse packets share renderer key {}", effect.key));
        }
    }
    PreviewSources::prepare(repo, Arc::new(Catalogue { effects })).map(Arc::new)
        .map_err(|error| error.to_string())
}

pub(in crate::bestiary_view) struct CurseResources {
    programs: CursePrograms,
    sources: Arc<PreviewSources>,
}

impl CurseResources {
    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &CurseCast, actor: &ActorSet) -> Result<Self, String> {
        let programs = CursePrograms::load(repo, cast, actor, None)?;
        let sources = prepare_sources(repo, [&programs])?;
        Ok(Self { programs, sources })
    }

    pub(in crate::bestiary_view) fn sources(&self) -> &Arc<PreviewSources> { &self.sources }

    /// Radial X/Z support and min/max Y relative to the caster, receiver and original socket mount.
    pub(in crate::bestiary_view) fn framing_extents(&self) -> ([f32; 3], [f32; 3], Option<[f32; 3]>) {
        (self.programs.caster_extent, self.programs.receiver_extent, self.programs.necklace_extent)
    }
}

pub(in crate::bestiary_view) struct CurseGroup {
    variants: Vec<(CurseCast, CurseResources)>,
    knight: Option<RefCell<Option<(u64, D2Seed, Cycle)>>>,
}

pub(in crate::bestiary_view) struct CurseSelection<'a> {
    pub cast: &'a CurseCast,
    pub resources: &'a CurseResources,
    pub local_s: f64,
}

impl CurseGroup {
    pub(in crate::bestiary_view) fn load(repo: &Path, read: Read<'_>, monster: &str,
        entity: &str, actor: &ActorSet) -> Result<Self, String>
    {
        let [defense, blood] = super::generic_s2_slots(monster).ok_or("no original generic S2 curse pair")?;
        let defense = CurseCast::load(read, monster, defense.0, entity, actor)?;
        let blood = CurseCast::load(read, monster, blood.0, entity, actor)?;
        if defense.clip != blood.clip || defense.flash.is_some() || blood.flash.is_some() {
            return Err(format!("{monster}: generic S2 curses do not share their original unmounted clip"));
        }
        Self::prepare(repo, vec![defense, blood], actor, false)
    }

    pub(in crate::bestiary_view) fn load_knight(repo: &Path, read: Read<'_>, monster: &str,
        entity: &str, actor: &ActorSet) -> Result<Self, String>
    {
        let variants = super::KNIGHT_STATES.into_iter()
            .map(|state| CurseCast::load_variant(read, monster, super::MON_CURSE, state, entity, actor))
            .collect::<Result<Vec<_>, _>>()?;
        Self::prepare(repo, variants, actor, true)
    }

    fn prepare(repo: &Path, casts: Vec<CurseCast>, actor: &ActorSet, knight: bool) -> Result<Self, String> {
        let first = casts.first().ok_or("no original curse variants")?;
        let mut programs = vec![CursePrograms::load(repo, first, actor, None)?];
        for cast in &casts[1..] {
            if cast.clip != first.clip { return Err("original curse variants use different clips".into()); }
            programs.push(CursePrograms::load(repo, cast, actor, Some((first, &programs[0])))?);
        }
        let sources = prepare_sources(repo, &programs)?;
        let variants = casts.into_iter().zip(programs).map(|(cast, programs)|
            (cast, CurseResources { programs, sources: sources.clone() })).collect();
        Ok(Self { variants, knight: knight.then(|| RefCell::new(None)) })
    }

    pub(in crate::bestiary_view) fn sources(&self) -> &Arc<PreviewSources> {
        self.variants[0].1.sources()
    }

    fn cycle(&self, serial: u64, elapsed: f64) -> Result<Cycle, String> {
        if let Some(history) = &self.knight {
            if !elapsed.is_finite() || elapsed < 0.0 { return Err("invalid Knight curse preview time".into()); }
            let clock = self.variants[0].0.clock;
            let mut history = history.borrow_mut();
            if history.as_ref().is_none_or(|(owner, _, cycle)| *owner != serial || !clock.reached(elapsed, cycle.start)) {
                *history = Some(knight_cycle(serial));
            }
            let (_, seed, cycle) = history.as_mut().unwrap();
            loop {
                let next = clock.next(cycle.start, self.variants[cycle.variant].0.period());
                if !clock.reached(elapsed, next) { return Ok(*cycle); }
                *cycle = Cycle { variant: knight_state(seed), index: cycle.index + 1, start: next };
            }
        }
        let periods = [self.variants[0].0.period(), self.variants[1].0.period()];
        let first = D2Seed::for_unit(serial, u64::from(super::DEFENSE)).roll_limited(2) as usize;
        cycle_pair(periods, first, elapsed)
    }

    pub(in crate::bestiary_view) fn selection(&self, serial: u64, elapsed: f64) -> Result<CurseSelection<'_>, String> {
        let cycle = self.cycle(serial, elapsed)?;
        let (cast, resources) = &self.variants[cycle.variant];
        Ok(CurseSelection { cast, resources, local_s: cast.clock.local(elapsed, cycle.start) })
    }

    pub(in crate::bestiary_view) fn reset_playback(&mut self) {
        if let Some(knight) = &mut self.knight {
            *knight.get_mut() = None;
        }
    }

    pub(in crate::bestiary_view) fn framing_extents(&self) -> ([f32; 3], [f32; 3], Option<[f32; 3]>) {
        let union = |a: [f32; 3], b: [f32; 3]| [a[0].max(b[0]), a[1].min(b[1]), a[2].max(b[2])];
        let mut extents = self.variants.iter().map(|(_, resources)| resources.framing_extents());
        let first = extents.next().expect("original curse variants");
        extents.fold(first, |a, b| (union(a.0, b.0), union(a.1, b.1), None))
    }
}

#[derive(Clone, Copy)]
struct Cycle {
    variant: usize,
    index: u64,
    start: f64,
}

fn knight_state(seed: &mut D2Seed) -> usize {
    seed.roll_limited(super::KNIGHT_STATES.len() as i32) as usize
}

fn knight_cycle(serial: u64) -> (u64, D2Seed, Cycle) {
    let mut seed = D2Seed::for_unit(serial, u64::from(super::MON_CURSE));
    let variant = knight_state(&mut seed);
    (serial, seed, Cycle { variant, index: 0, start: 0.0 })
}

fn cycle_pair(periods: [f64; 2], first: usize, elapsed: f64) -> Result<Cycle, String> {
    if !elapsed.is_finite() || elapsed < 0.0 || periods.iter().any(|p| !p.is_finite() || *p <= 0.0) {
        return Err("invalid generic curse preview time".into());
    }
    // Two distinct originals, with one seeded initial ordering per selection.
    // The next clip starts at the current variant's authored state expiry.
    let pair = periods[0] + periods[1];
    let round = (elapsed / pair).floor() as u64;
    let start = round as f64 * pair;
    let second = elapsed >= start + periods[first];
    Ok(Cycle { variant: first ^ usize::from(second), index: round * 2 + u64::from(second),
        start: if second { start + periods[first] } else { start } })
}

fn load_program(repo: &Path, phase: &str, effect: &CurseEffect, sim: Sim, duration: f64) -> Result<Program, String> {
    let frames = ((duration + f64::from(AFTER_RANGE_CAP_S)) * HZ).ceil() as usize + 1;
    Program::load_with_capture_frames(repo, "bestiary-curse", "Monster curse", phase, &effect.program, sim, frames)
}

fn load_cast_program(repo: &Path, cast: &CurseCast) -> Result<Program, String> {
    load_program(repo, "cursecast", &cast.cast, Sim::CurseMissileFlight {
        speed: classic_subtiles_per_frame(cast.client.cast_velocity) * HD_PER_SUBTILE * CLASSIC_HZ,
        range_frames: cast.client.cast.lifetime_ticks as f32,
        offset: cast.cast.offset,
    }, seconds(cast.client.cast.lifetime_ticks))
}

fn load_area(repo: &Path, cast: &CurseCast) -> Result<Program, String> {
    let area_duration = seconds(cast.client.area.lifetime_ticks);
    load_program(repo, "curseeffectred", &cast.area, Sim::CurseArea {
        range_frames: cast.client.area.lifetime_ticks as f32,
        offset: cast.area.offset,
    }, area_duration)
}

fn load_overlay(repo: &Path, cast: &CurseCast) -> Result<Program, String> {
    let state_duration = seconds(cast.state_frames);
    let ordinary = Sim::Flash { active_s: state_duration as f32 };
    let scene = Sim::Impact { active_s: state_duration as f32, offset: cast.overlay.offset };
    // The Amplify Damage state overlay is probed as for the Knight's selected Amplify state;
    // Weaken keeps the scene route verified on the Summoner for every caster.
    let sim = if matches!(cast.id, super::AMPLIFY | super::DECREPIFY | super::MON_CURSE) {
        let source = d2r_assets::gamefiles::active().ok_or("curse overlay probe requires installed game files")?;
        let bytes = source.read(&cast.overlay.program).map_err(|error| error.to_string())?;
        let effect = d2r_particles::pvm::EffectProgram::bind(&bytes).map_err(|error| error.0)?;
        match (effect.reference_stubs.as_slice(), effect.probe_host_functions.as_slice()) {
            ([], []) => ordinary,
            ([name], []) if name == "view.axisSide_int_SceneCtx" => scene,
            ([], [name]) if name == "xform_w2l_f_masked_float3_int_pCtxS"
                && cast.state_modifier == (super::CurseState::Knight { skill: 91 }) => {
                let field_limit = effect.layers.iter().flat_map(|layer| &layer.samplers)
                    .filter(|sampler| matches!(sampler.kind, SamplerKind::Turbulence(_)))
                    .count();
                if field_limit == 0 { return Err("Lower Resist is missing its original vector field".into()); }
                Sim::CurseMounted { active_s: state_duration, offset: cast.overlay.offset, field_limit }
            }
            (stubs, host) => return Err(format!("{}: unsupported original Knight overlay dependencies {stubs:?}/{host:?}", cast.overlay.program)),
        }
    } else if cast.id == super::WEAKEN { scene } else { ordinary };
    load_program(repo, "overlay", &cast.overlay, sim, state_duration)
}

#[cfg(test)]
fn load_programs(repo: &Path, cast: &CurseCast) -> [Result<Program, String>; 3] {
    [load_cast_program(repo, cast), load_area(repo, cast), load_overlay(repo, cast)]
}

#[derive(Clone, Copy)]
enum Placement {
    Flight { heading: [f32; 4], step: [f32; 3] },
    Wave,
    Target { yaw: f32 },
    Application { yaw: f32 },
    Flash { joint: usize, heading: [f32; 4] },
}

struct ActiveEffect {
    serial: u64,
    cycle: u64,
    variant: usize,
    live: Live,
    at: [f32; 3],
    ends: f64,
    placement: Placement,
    source_owner: Option<CurseSourceOwner>,
}

enum CurseSourceOwner {
    Drop(AreaOwner),
    Mounted { owner: AreaOwner, sample_s: f64, pose: Pose },
}

fn target_pose(at: [f32; 3], offset: [f32; 3], yaw: f32) -> Pose {
    Pose { t: std::array::from_fn(|i| at[i] + offset[i]), q: Quat::from_rotation_y(yaw).to_array() }
}

impl ActiveEffect {
    fn source<'a>(&self, cast: &'a CurseCast, resources: &'a CurseResources) -> (&'a Program, &'a CurseEffect, &'static str) {
        match self.placement {
            Placement::Flight { .. } => (&resources.programs.cast, &cast.cast, "cast"),
            Placement::Wave => (&resources.programs.area, &cast.area, "area"),
            Placement::Target { .. } => (&resources.programs.overlay, &cast.overlay, "state"),
            Placement::Application { .. } => (resources.programs.application.as_ref().unwrap(), &cast.application.as_ref().unwrap(), "application"),
            Placement::Flash { .. } => (resources.programs.flash.as_ref().unwrap(), &cast.flash.as_ref().unwrap().effect, "necklace"),
        }
    }
}

struct Emitter {
    at: [f32; 3],
    born: f64,
    next: usize,
    seed: D2Seed,
}

struct ActivePulse {
    serial: u64,
    born: f64,
    inst: EffectInstance,
}

struct Playback {
    serial: u64,
    cycle: Option<u64>,
    variant: usize,
    emitted: bool,
    flashed: bool,
    emitter: Option<Emitter>,
    effects: Vec<ActiveEffect>,
    pulse: Option<ActivePulse>,
    cues: Vec<(String, [f32; 3])>,
    draw_serial: u64,
    stream: ParticleStreamer,
}

impl Playback {
    fn new(sources: &PreviewSources, serial: u64) -> Result<Self, String> {
        let stream = ParticleStreamer::new(sources.catalogue().clone(), BTreeMap::new()).map_err(|error| error.to_string())?;
        Ok(Self { serial, cycle: None, variant: 0, emitted: false, flashed: false, emitter: None, effects: Vec::new(),
            pulse: None, cues: Vec::new(), draw_serial: 0, stream })
    }

    fn spawn(&mut self, program: &Program, at: [f32; 3], born: f64, lifetime: f64, placement: Placement) -> Result<(), String> {
        let cycle = self.cycle.ok_or("curse effect started outside a preview cycle")?;
        self.draw_serial += 1;
        self.effects.push(ActiveEffect { serial: self.draw_serial, cycle, variant: self.variant, live: Live::new(program, born)?, at, ends: born + lifetime, placement, source_owner: None });
        Ok(())
    }

    fn advance(&mut self, cast: &CurseCast, res: &CurseResources, caster_world: &M4, caster_bones: &[M4], target: CurseTarget,
        (elapsed, scene_origin): (f64, f64), view: &M4, projection: &M4) -> Result<Vec<ParticleDraw>, String>
    {
        let (index, _) = cast.clock.fixed(elapsed, cast.period());
        let cycle = Cycle { index, start: index as f64 * cast.period(), variant: 0 };
        self.advance_cycle(|_| (cast, res), cycle, caster_world, caster_bones, target, (elapsed, scene_origin), view, projection)
    }

    fn advance_cycle<'a>(&mut self, variant: impl Fn(usize) -> (&'a CurseCast, &'a CurseResources),
        selection: Cycle, caster_world: &M4, caster_bones: &[M4], target: CurseTarget, (elapsed, scene_origin): (f64, f64),
        view: &M4, projection: &M4) -> Result<Vec<ParticleDraw>, String>
    {
        let caster_hd = [caster_world[12], caster_world[13], caster_world[14]];
        if !elapsed.is_finite() || elapsed < 0.0 || !target.yaw.is_finite()
            || caster_hd.iter().chain(&target.position_hd).chain(&target.head_shift_hd).any(|v| !v.is_finite())
        {
            return Err("invalid curse preview time or pose".into());
        }
        let serial = self.serial;
        self.cues.clear();
        let Cycle { variant: selected, index: cycle, start } = selection;
        let (cast, resource) = variant(selected);
        let res = &resource.programs;
        if self.cycle != Some(cycle) {
            self.cycle = Some(cycle);
            self.variant = selected;
            self.emitter = None;
            self.pulse = None;
            self.emitted = false;
            self.flashed = false;
            let start_q16 = world_to_q16(caster_hd[0], caster_hd[2]);
            let aim = world_to_q16(target.position_hd[0], target.position_hd[2]);
            let dir = aim_q12(start_q16, aim);
            if dir == [0; 2] { return Err("curse caster and target have the same planar origin".into()); }
            let stored_vel = (i64::from(cast.client.cast_velocity) << 8) * 75 / 100;
            let [dx, dz] = q16_to_world(step_q16(dir, stored_vel));
            let heading = heading_quat([dir[0] as f32, 0.0, dir[1] as f32]);
            self.spawn(&res.cast, caster_hd, start, seconds(cast.client.cast.lifetime_ticks), Placement::Flight { heading, step: [dx, 0.0, dz] })?;
            if let Some(sound) = &cast.start_sound { self.cues.push((sound.clone(), caster_hd)); }
            println!("906 bestiary Curse start serial={serial} cycle={cycle} skill={} slot={} missile=147 caster={caster_hd:?} target={:?} step_hd={:?}",
                cast.id, cast.slot, target.position_hd, [dx, dz]);
        }
        if !self.flashed && let (Some(flash), Some(program)) = (&cast.flash, &res.flash) {
            let born = start + flash.time_s;
            if elapsed >= born {
                let (at, heading) = socket_pose(caster_world, caster_bones, flash.joint, flash.effect.offset)?;
                self.spawn(program, at, born, flash.life_s, Placement::Flash { joint: flash.joint, heading })?;
                self.flashed = true;
            }
        }
        let action = start + cast.action_s;
        if !self.emitted && cast.clock.reached(elapsed, action) {
            self.emitted = true;
            let mut at = target.position_hd;
            for axis in [0, 2] {
                at[axis] = ((at[axis] / HD_PER_SUBTILE).floor() + 0.5) * HD_PER_SUBTILE;
            }
            // The preview owns the seed, while the effect follows the client's
            // continuous, per-emitter two-word update across all three waves.
            let seed = D2Seed::for_unit(serial, cycle);
            self.emitter = Some(Emitter { at, born: action, next: 0, seed });
            if target.eligible() {
                let anchor = target.state_anchor();
                let lifetime = seconds(cast.state_frames);
                let placement = Placement::Target { yaw: target.yaw };
                if let Some(profile) = &res.mounted_profile {
                    self.draw_serial += 1;
                    let instance = self.draw_serial;
                    let pose = target_pose(anchor, cast.overlay.offset, target.yaw);
                    let (mut owner, runtime) = AreaOwner::new_mounted(res.overlay.effect.program.clone(), &profile.area, serial, instance,
                        pose, lifetime, view, projection).map_err(|error| error.0)?;
                    owner.bind_source_vector_fields(scene_origin + action, serial, profile.field_limit).map_err(|error| error.0)?;
                    self.effects.push(ActiveEffect { serial: instance, cycle, variant: selected, live: Live::from_source_instance(runtime, action),
                        at: anchor, ends: action + lifetime, placement,
                        source_owner: Some(CurseSourceOwner::Mounted { owner, sample_s: action, pose }) });
                } else {
                    self.spawn(&res.overlay, anchor, action, lifetime, placement)?;
                }
                if let Some(program) = &res.application {
                    self.spawn(program, anchor, action, f64::from(CURSE_HIT_RUNNING_S), Placement::Application { yaw: target.yaw })?;
                }
                if let Some(sound) = &cast.state_sound { self.cues.push((sound.clone(), anchor)); }
                println!("906 bestiary Curse state apply serial={serial} cycle={cycle} at={anchor:?} lifetime_ticks={} effect={:?} head_shift={:?}",
                    cast.state_frames, cast.state_modifier, target.head_shift_hd);
            } else {
                println!("906 bestiary Curse state rejected serial={serial} cycle={cycle} at={:?}", target.position_hd);
            }
        }
        if let Some(mut emitter) = self.emitter.take() {
            for tick in cast.client.wave_ticks().skip(emitter.next) {
                let born = emitter.born + seconds(tick);
                if !cast.clock.reached(elapsed, born) {
                    self.emitter = Some(emitter);
                    break;
                }
                emitter.next += 1;
                let cells = cast.client.drop_cells(&mut emitter.seed);
                println!("906 bestiary Curse wave serial={serial} cycle={cycle} tick={tick} center={:?} cells={cells:?}", emitter.at);
                for [x, z] in cells {
                    let child = [emitter.at[0] + x as f32 * HD_PER_SUBTILE, emitter.at[1], emitter.at[2] + z as f32 * HD_PER_SUBTILE];
                    self.draw_serial += 1;
                    let instance = self.draw_serial;
                    let position = std::array::from_fn(|axis| child[axis] + cast.area.offset[axis]);
                    let (area, runtime) = AreaOwner::new(res.area.effect.program.clone(), &res.area_profile, self.serial, instance,
                        position, cast.client.area.lifetime_ticks as f32, view, projection).map_err(|error| error.0)?;
                    self.effects.push(ActiveEffect { serial: instance, cycle, variant: selected, live: Live::from_source_instance(runtime, born),
                        at: child, ends: born + seconds(cast.client.area.lifetime_ticks), placement: Placement::Wave, source_owner: Some(CurseSourceOwner::Drop(area)) });
                }
            }
        }

        let mut draws = Vec::new();
        self.stream.instances.clear();
        for effect in &mut self.effects {
            let (cast, res) = variant(effect.variant);
            let (program, original, role) = effect.source(cast, res);
            if let Placement::Target { yaw } | Placement::Application { yaw } = &mut effect.placement {
                if !target.alive { effect.ends = effect.ends.min(elapsed); }
                if !cast.clock.reached(elapsed, effect.ends) {
                    effect.at = target.state_anchor();
                    *yaw = target.yaw;
                }
            }
            if let Placement::Flash { joint, heading } = &mut effect.placement && elapsed < effect.ends {
                (effect.at, *heading) = socket_pose(caster_world, caster_bones, *joint, original.offset)?;
            }
            let lifetime = effect.ends - effect.live.born;
            if original.hard_kill && cast.clock.reached(elapsed, effect.ends) { continue; }
            let anchor = effect.at;
            let stopped = effect.live.inst.is_stopped();
            let clock = match effect.placement {
                Placement::Target { .. } | Placement::Application { .. } | Placement::Wave => cast.clock,
                Placement::Flight { .. } | Placement::Flash { .. } => super::Clock::Clip,
            };
            let due = clock.updates_due(elapsed, effect.live.born, HZ);
            if let Some(source) = &mut effect.source_owner {
                match source {
                    CurseSourceOwner::Drop(owner) => {
                        while effect.live.inst.frame < due {
                            if clock.reached(effect.live.inst.frame as f64 / HZ, lifetime) { effect.live.inst.stop_effect(); }
                            owner.tick(&mut effect.live.inst, view, projection).map_err(|error| error.0)?;
                        }
                    }
                    CurseSourceOwner::Mounted { owner, sample_s, pose } => {
                        let Placement::Target { yaw } = effect.placement else { return Err("missing curse target mount".into()); };
                        let current = target_pose(anchor, original.offset, yaw);
                        owner.stop_at(lifetime);
                        while effect.live.inst.frame < due {
                            let tick_s = effect.live.born + effect.live.inst.frame as f64 / HZ;
                            let tick_pose = if effect.live.inst.frame == 0 { *pose } else {
                                let mix = ((tick_s - *sample_s) / (elapsed - *sample_s).max(f64::EPSILON)).clamp(0.0, 1.0) as f32;
                                Pose { t: Vec3::from_array(pose.t).lerp(Vec3::from_array(current.t), mix).to_array(),
                                    q: Quat::from_array(pose.q).slerp(Quat::from_array(current.q), mix).to_array() }
                            };
                            if clock.reached(effect.live.inst.frame as f64 / HZ, lifetime) { effect.live.inst.stop_effect(); }
                            owner.tick_mounted(&mut effect.live.inst, tick_pose, view, projection).map_err(|error| error.0)?;
                        }
                        *sample_s = elapsed;
                        *pose = current;
                    }
                }
                program.verify_capacity(&effect.live.inst)?;
            } else { effect.live.tick_until(program, due, anchor, view, |instance, age| {
                let (offset, heading, velocity) = match effect.placement {
                    Placement::Flight { heading, step } => {
                        let dt = (age.min(lifetime) * f64::from(CLASSIC_HZ)) as f32;
                        let local = Quat::from_array(heading) * Vec3::from_array(original.offset);
                        let position = std::array::from_fn(|axis| local[axis] + step[axis] * dt);
                        (position, heading, if age < lifetime { step.map(|d| d * CLASSIC_HZ) } else { [0.0; 3] })
                    }
                    Placement::Wave => (original.offset, Quat::IDENTITY.to_array(), [0.0; 3]),
                    Placement::Target { yaw } | Placement::Application { yaw } =>
                        (original.offset, Quat::from_rotation_y(yaw).to_array(), [0.0; 3]),
                    Placement::Flash { heading, .. } => ([0.0; 3], heading, [0.0; 3]),
                };
                instance.set_owner_pose(offset, heading);
                instance.set_owner_velocity(velocity);
                if clock.reached(age, lifetime) && !instance.is_stopped() { instance.stop_effect(); }
            })?; }
            if !stopped && effect.live.inst.is_stopped() && role == "state" {
                println!("906 bestiary Curse state soft stop serial={serial} cycle={} instance={} at={anchor:?}", effect.cycle, effect.serial);
            }
            let first = draws.len();
            if let Some(records) = effect.live.draw(program, effect.serial, if effect.source_owner.is_some() { [0.0; 3] } else { anchor }, &mut self.stream, &mut draws)? {
                println!("906 bestiary Curse {role} draw serial={serial} cycle={} instance={} at={anchor:?} records={records}", effect.cycle, effect.serial);
            }
            if matches!(effect.source_owner, Some(CurseSourceOwner::Mounted { .. })) {
                res.programs.mounted_profile.as_ref().ok_or("missing Lower Resist mounted draw profile")?
                    .place_relative_draws(effect.serial, &effect.live.inst, &mut self.stream, &mut draws[first..])?;
            }
        }
        self.effects.retain(|effect| {
            let (cast, res) = variant(effect.variant);
            let (_, original, role) = effect.source(cast, res);
            let hard_retire = original.hard_kill && cast.clock.reached(elapsed, effect.ends);
            if hard_retire && role == "state" {
                println!("906 bestiary Curse state hard stop serial={serial} cycle={} instance={}", effect.cycle, effect.serial);
            }
            !hard_retire && !(effect.live.inst.is_stopped() && effect.live.unoccupied())
                && elapsed < effect.ends + f64::from(AFTER_RANGE_CAP_S)
        });
        Ok(draws)
    }

    fn advance_pulse(&mut self, cast: &CurseCast, res: &CurseResources, world: &M4, skin: &[M4],
        elapsed: f64, view: &M4, draws: &mut Vec<ParticleDraw>) -> Result<(), String>
    {
        let (Some(event), Some(source)) = (&cast.pulse, &res.programs.pulse) else { return Ok(()) };
        let cycle = self.cycle.ok_or("object pulse outside curse cycle")?;
        let time = cycle as f64 * cast.period() + event.time_s;
        if !self.flashed && elapsed >= time {
            self.flashed = true;
            self.draw_serial += 1;
            self.pulse = Some(ActivePulse { serial: self.draw_serial, born: time, inst: source.instance()? });
        }
        let Some(pulse) = &mut self.pulse else { return Ok(()) };
        let age = elapsed - pulse.born;
        if age >= event.life_s && (event.hard_kill || age >= event.life_s + f64::from(AFTER_RANGE_CAP_S)) {
            self.pulse = None;
            return Ok(());
        }
        pulse.inst.set_view(ViewInput { view: mat(world, view) });
        let due = (age * HZ).floor() as u64 + 1;
        while pulse.inst.frame < due {
            if pulse.inst.frame as f64 / HZ >= event.life_s && !pulse.inst.is_stopped() { pulse.inst.stop_effect(); }
            pulse.inst.tick_frame(super::super::effect_preview::DT).map_err(|error| error.0)?;
        }
        let frames = source.frames_indexed(&pulse.inst, skin)?;
        let set = source.effect();
        let start = draws.len();
        draws.extend(frames.into_iter().filter(|(_, frame)| enabled(frame)).map(|(record, data)| {
            ParticleDraw { instance: pulse.serial, record, frame: pulse.inst.frame as usize, data: Some(data) }
        }));
        if draws.len() > start {
            self.stream.instances.insert(pulse.serial, ParticleInstance { serial: pulse.serial, window: (0, 0), key: set.key.clone(),
                world: *world, spawned: pulse.born, entity_id: self.serial, source: "Summoner torso".into(), owner: None, world_bounds: [0.0; 6] });
        } else if pulse.inst.is_stopped() {
            self.pulse = None;
        }
        Ok(())
    }
}

fn socket_pose(world: &M4, bones: &[M4], joint: usize, offset: [f32; 3]) -> Result<([f32; 3], [f32; 4]), String> {
    let bone = bones.get(joint).ok_or("missing posed Baal throne curse necklace joint")?;
    let mount = Mat4::from_cols_array(&mat(bone, world));
    let (_, heading, _) = mount.to_scale_rotation_translation();
    let position = mount.transform_point3(Vec3::from_array(offset));
    if !position.is_finite() || !heading.is_finite() {
        return Err("invalid posed Baal throne curse necklace joint".into());
    }
    Ok((position.to_array(), heading.normalize().to_array()))
}

pub(in crate::bestiary_view) struct CursePreview {
    playback: Playback,
    gpu: MapParticlesGpu,
    donor: Option<String>,
}

impl CursePreview {
    pub(in crate::bestiary_view) fn new(res: &CurseResources, serial: u64, gpu: MapParticlesGpu) -> Result<Self, String> {
        Ok(Self { playback: Playback::new(res.sources(), serial)?, gpu, donor: None })
    }

    pub(in crate::bestiary_view) fn stage(&mut self, cast: &CurseCast, res: &CurseResources, caster_world: &M4,
        caster_bones: &[M4], caster_skin: &[M4], target: CurseTarget, clock: (f64, f64), view: &PreviewFrame<'_>,
        mut cue: impl FnMut(u64, &str, [f32; 3])) -> Result<ParticleGpuStats, String>
    {
        let mut draws = self.playback.advance(cast, res, caster_world, caster_bones, target, clock, &view.authored.view, &view.authored.projection)?;
        self.playback.advance_pulse(cast, res, caster_world, caster_skin, clock.0, &view.authored.view, &mut draws)?;
        for (name, at) in self.playback.cues.drain(..) { cue(self.playback.serial, &name, at); }
        self.stage_draws(&draws, view)
    }

    pub(in crate::bestiary_view) fn new_group(group: &CurseGroup, serial: u64, gpu: MapParticlesGpu) -> Result<Self, String> {
        Ok(Self { playback: Playback::new(group.sources(), serial)?, gpu, donor: None })
    }

    pub(in crate::bestiary_view) fn stage_group(&mut self, group: &CurseGroup, caster_world: &M4,
        caster_bones: &[M4], target: CurseTarget, clock: (f64, f64), view: &PreviewFrame<'_>,
        mut cue: impl FnMut(u64, &str, [f32; 3])) -> Result<ParticleGpuStats, String>
    {
        let cycle = group.cycle(self.playback.serial, clock.0)?;
        let variant = |index: usize| {
            let (cast, resources) = &group.variants[index];
            (cast, resources)
        };
        let draws = self.playback.advance_cycle(variant, cycle, caster_world, caster_bones, target, clock,
            &view.authored.view, &view.authored.projection)?;
        for (name, at) in self.playback.cues.drain(..) { cue(self.playback.serial, &name, at); }
        self.stage_draws(&draws, view)
    }

    fn stage_draws(&mut self, draws: &[ParticleDraw], view: &PreviewFrame<'_>) -> Result<ParticleGpuStats, String> {
        if self.gpu.lit() {
            let light = view.lighting.as_ref().ok_or("missing original curse particle lighting")?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = (*light.images).clone();
                self.gpu.set_lit_images(a, b).map_err(|error| error.to_string())?;
                self.donor = Some(light.donor.into());
            }
            self.gpu.set_environment(view.queue, light.bank, light.lights).map_err(|error| error.to_string())?;
        }
        let stats = self.gpu.update(view.device, view.queue, &self.playback.stream, draws, &view.authored.view,
            &view.authored.projection).map_err(|error| error.to_string())?;
        drop(self.gpu.take_released());
        Ok(stats)
    }

    pub(in crate::bestiary_view) fn encode(&self, enc: &mut wgpu::CommandEncoder, view: &PreviewFrame<'_>,
        stats: &mut ParticleGpuStats) -> Result<Option<wgpu::TextureView>, String>
    {
        self.gpu.encode(enc, view.hdr, view.hdr_view, view.depth, None, stats).map_err(|error| error.to_string())?;
        Ok(self.gpu.preview_transmission())
    }
}

#[doc(hidden)]
#[path = "bestiary_curse_fx/knight_receiver_seam.rs"]
pub mod knight_receiver_seam;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use glam::Mat4;
    use d2r_particles::pvm::{EffectProgram, capture::{LayerPlan, plan}};

    use super::*;

    fn positions(instance: &EffectInstance, plans: &[LayerPlan]) -> BTreeMap<(usize, usize, u64), [f32; 3]> {
        let mut result = BTreeMap::new();
        for (layer, (pool, plan)) in instance.pools.iter().zip(plans).enumerate() {
            for input in plan.inputs.iter().filter(|i| i.semantic == 0 && i.name.is_empty()) {
                for (row, particle) in pool.particles.iter().enumerate().filter(|(_, p)| !p.is_dead()) {
                    let value = input.slot.filter(|s| usize::from(*s) < pool.ext_count)
                        .map(|s| pool.ext[row * pool.ext_count + usize::from(s)].l).or(input.constant).unwrap();
                    result.insert((layer, input.renderer, particle.self_id), [0, 1, 2].map(|i| f32::from_bits(value[i])));
                }
            }
        }
        result
    }

    #[test]
    #[ignore = "requires original Lower Resist and the posed Skeleton receiver"]
    fn installed_knight_lower_resist_positions_before_endpoint() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let root = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&root);
        let actor = crate::bestiary_view::load_preview_actor(repo, "doomknight3", None, None, &wgpu::Limits::default()).unwrap();
        let cast = CurseCast::load_variant(&read, "doomknight3", super::super::MON_CURSE, 91, &actor.entity_path, &actor.set).unwrap();
        let original = &cast.overlay;
        let program = Arc::new(EffectProgram::bind(&read(&original.program).unwrap()).unwrap());
        let plans = plan(&program).unwrap();
        let profile = AreaProfile::load(&original.program).unwrap();
        let skeleton = crate::bestiary_view::load_preview_actor(repo, "skeleton1", Some(("RH".into(), "scm".into())), None,
            &wgpu::Limits::default()).unwrap();
        let idle = skeleton.clip_aliases.get("neutral").map_or("neutral", String::as_str);
        let joint = crate::bestiary_view::preview_head_socket(&skeleton.set.bone_names()).unwrap();
        let neutral = skeleton.set.pose_matrices(idle, 0.0).unwrap().world[joint];
        let period = skeleton.set.duration(idle).unwrap();
        let projection = Mat4::perspective_rh(1.0, 16.0 / 9.0, 0.1, 120.0).to_cols_array();
        let yaw = std::f32::consts::PI;
        let displacement = Vec3::new(14.0, 1.5, -21.0);
        let mut fields = BTreeSet::new();
        let mut pairs = 0;
        let sample = |shift: Vec3| {
            let posed = |time: f32| {
                let head = skeleton.set.pose_matrices(idle, time % period).unwrap().world[joint];
                let local_delta = Vec3::new(head[12] - neutral[12], head[13] - neutral[13], head[14] - neutral[14]);
                let head_shift = Quat::from_rotation_y(yaw) * local_delta;
                target_pose((Vec3::Z * 14.0 + shift + head_shift).to_array(), original.offset, yaw)
            };
            let camera = |heading| Mat4::look_at_rh(Vec3::new(heading, 14.0, -24.0) + shift,
                Vec3::Z * 7.0 + shift, Vec3::Y).to_cols_array();
            let (mut source, mut effect) = AreaOwner::new_mounted(program.clone(), &profile, 121, 1, posed(0.0),
                seconds(cast.state_frames), &camera(9.0), &projection).unwrap();
            source.bind_source_vector_fields(8.25 + cast.action_s, 121, 1).unwrap();
            let mut frames = Vec::new();
            // The first original deferred-endpoint request is on update 42.
            for frame in 0..41 {
                let pose = posed(frame as f32 / HZ as f32);
                let view = camera(if frame % 2 == 0 { 9.0 } else { -9.0 });
                source.tick_mounted(&mut effect, pose, &view, &projection).unwrap();
                frames.push(positions(&effect, &plans));
            }
            frames
        };
        let base = sample(Vec3::ZERO);
        let translated = sample(displacement);
        for (a, b) in base.into_iter().zip(translated) {
            assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
            for ((layer, renderer, id), at) in a {
                let shifted = b[&(layer, renderer, id)];
                assert!((Vec3::from_array(shifted) - Vec3::from_array(at) - displacement).length() < 1.0e-3,
                    "Lower Resist layer {layer} renderer {renderer} row {id}: {at:?}/{shifted:?}");
                fields.insert((layer, renderer));
                pairs += 1;
            }
        }
        assert!(pairs > 0);
        println!("BE5 Lower Resist before endpoint: renderer positions {fields:?}, {pairs} original occupied pairs");
    }

    #[test]
    #[ignore = "requires the original Lower Resist programs and posed Skeleton receiver"]
    fn installed_knight_lower_resist_uses_previous_and_current_pose() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let root = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&root);
        let actor = crate::bestiary_view::load_preview_actor(repo, "doomknight3", None, None, &wgpu::Limits::default()).unwrap();
        let cast = CurseCast::load_variant(&read, "doomknight3", super::super::MON_CURSE, 91, &actor.entity_path, &actor.set).unwrap();
        let resources = CurseResources::load(repo, &cast, &actor.set).unwrap();
        assert!(resources.programs.mounted_profile.is_some());
        let skeleton = crate::bestiary_view::load_preview_actor(repo, "skeleton1", Some(("RH".into(), "scm".into())), None,
            &wgpu::Limits::default()).unwrap();
        let idle = skeleton.clip_aliases.get("neutral").map_or("neutral", String::as_str);
        let head = crate::bestiary_view::preview_head_socket(&skeleton.set.bone_names()).unwrap();
        let reference = skeleton.set.pose_matrices(idle, 0.0).unwrap().world[head];
        let idle_period = f64::from(skeleton.set.duration(idle).unwrap());
        let projection = Mat4::perspective_rh(1.0, 16.0 / 9.0, 0.1, 120.0).to_cols_array();
        let delta = Vec3::new(14.0, 1.5, -21.0);
        let mut runs = [Playback::new(resources.sources(), 121).unwrap(), Playback::new(resources.sources(), 121).unwrap()];
        let mut world_records = BTreeSet::new();
        let mut relative_records = BTreeSet::new();
        let mut drawn_relative = BTreeSet::new();
        let mut motion = false;
        let mut previous_t = None;
        let mut checked_rows = 0;
        for frame in 0..=180 {
            let elapsed = f64::from(frame) / HZ;
            let posed = skeleton.set.pose_matrices(idle, elapsed.rem_euclid(idle_period) as f32).unwrap().world[head];
            let local_shift = Vec3::new(posed[12] - reference[12], posed[13] - reference[13], posed[14] - reference[14]);
            let yaw = std::f32::consts::PI;
            let head_shift_hd = (Quat::from_rotation_y(yaw) * local_shift).to_array();
            let mut observed = Vec::new();
            for (run, playback) in runs.iter_mut().enumerate() {
                let shift = delta * run as f32;
                let eye = Vec3::new(if frame % 2 == 0 { 9.0 } else { -9.0 }, 14.0, -24.0) + shift;
                let view = Mat4::look_at_rh(eye, Vec3::Z * 7.0 + shift, Vec3::Y).to_cols_array();
                let world = Mat4::from_translation(shift).to_cols_array();
                let target = CurseTarget { position_hd: (Vec3::Z * 14.0 + shift).to_array(), head_shift_hd,
                    yaw, alive: true, hostile: true, can_be_attacked: true, valid_target: true, targetable: true };
                let draws = playback.advance(&cast, &resources, &world, &[], target, (elapsed, 8.25), &view, &projection).unwrap();
                let entry = playback.effects.iter().find(|effect| matches!(effect.source_owner, Some(CurseSourceOwner::Mounted { .. })));
                let Some(entry) = entry else { continue; };
                assert_eq!(entry.at, target.state_anchor());
                let pose = entry.live.inst.source_provider().unwrap().transform().frame().owner().unwrap();
                if run == 0 {
                    if let Some(t) = previous_t {
                        assert_eq!(pose.previous.pose.t, t);
                        motion |= pose.current.pose.t != t;
                    }
                    previous_t = Some(pose.current.pose.t);
                }
                let relative_instance = entry.serial | (1 << 63);
                let original = &resources.programs.overlay.effect;
                for draw in draws.iter().filter(|draw| [entry.serial, relative_instance].contains(&draw.instance)) {
                    let cfg = &original.configs[draw.record];
                    let relative = owner_relative_lower_resist(&original.program.layers[cfg.layer].source_uid).unwrap();
                    let placement = &playback.stream.instances[&draw.instance];
                    if relative {
                        assert_eq!(draw.instance, relative_instance);
                        assert_eq!(placement.world, translate(pose.current.pose.t));
                        drawn_relative.insert((cfg.layer, cfg.renderer));
                    } else {
                        assert_eq!(draw.instance, entry.serial);
                        assert_eq!(placement.world, Mat4::IDENTITY.to_cols_array());
                    }
                }
                observed.push(positions(&entry.live.inst, &resources.programs.overlay.effect.plans));
            }
            if let [a, b] = observed.as_slice() {
                assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
                for (&(layer, renderer, id), before) in a {
                    let after = b[&(layer, renderer, id)];
                    let original = &resources.programs.overlay.effect.program.layers[layer].source_uid;
                    let relative = owner_relative_lower_resist(original).unwrap();
                    let expected = if relative { Vec3::ZERO } else { delta };
                    assert!((Vec3::from_array(after) - Vec3::from_array(*before) - expected).length() < 1.0e-3,
                        "Lower Resist layer {layer} renderer {renderer} sample {id}: {before:?}/{after:?}");
                    if relative { relative_records.insert((layer, renderer)); }
                    else { world_records.insert((layer, renderer)); }
                    checked_rows += 1;
                }
            }
        }
        assert!(motion && checked_rows > 0);
        assert_eq!(world_records, BTreeSet::from([(2, 0), (2, 1), (4, 0)]));
        assert_eq!(relative_records, BTreeSet::from([(6, 0), (8, 0), (8, 1)]));
        assert_eq!(drawn_relative, BTreeSet::from([(6, 0), (8, 0), (8, 1)]));
        d2r_particles::pvm::funcs::flush_trace();
        println!("BE5 Lower Resist mounted head: world renderer pairs={world_records:?}, relative draw pairs={drawn_relative:?}, checked rows={checked_rows}");
    }

    #[test]
    #[ignore = "requires original Knight animation, curse rounds and receiver overlays"]
    fn installed_knight_curse_state_and_area_playback() {
        use super::super::{DECREPIFY, KNIGHT_STATES, MON_CURSE};
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let root = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&root);
        let actor = crate::bestiary_view::load_preview_actor(repo, "doomknight3", None, None, &wgpu::Limits::default()).unwrap();
        let mut admitted = BTreeSet::new();
        for monster in ["doomknight3", "dkmag1", "dkmag2", "dkmag3"] {
            let decrepify = CurseCast::load(&read, monster, DECREPIFY, &actor.entity_path, &actor.set).unwrap();
            assert_eq!((decrepify.slot, decrepify.clip.as_str(), decrepify.client.area.id, decrepify.state_frames), (4, "skill2", 189, 130));
            assert_eq!(decrepify.action_s, 11.0 / 25.0);
            for (variant, frames) in KNIGHT_STATES.into_iter().zip([350, 470, 520, 130, 600]) {
                let cast = CurseCast::load_variant(&read, monster, MON_CURSE, variant, &actor.entity_path, &actor.set).unwrap();
                assert_eq!((cast.slot, cast.clip.as_str(), cast.client.area.id, cast.state_frames), (6, "skill2", 142, frames));
                assert_eq!(cast.state_modifier, super::super::CurseState::Knight { skill: variant });
                assert_eq!(cast.client.wave_ticks().collect::<Vec<_>>(), [0, 3, 6]);
                assert_eq!(cast.action_s, decrepify.action_s);
                admitted.insert((monster, cast.slot, variant));
            }
        }
        assert_eq!(admitted.len(), 20);

        let fixed = CurseCast::load(&read, "doomknight3", DECREPIFY, &actor.entity_path, &actor.set).unwrap();
        let fixed_resources = CurseResources::load(repo, &fixed, &actor.set).unwrap();
        let group = CurseGroup::load_knight(repo, &read, "doomknight3", &actor.entity_path, &actor.set).unwrap();
        let serial = 83;
        let first = group.cycle(serial, 0.0).unwrap();
        let mut seed = D2Seed::for_unit(serial, u64::from(MON_CURSE));
        assert_eq!(first.variant, (seed.roll() as u32 % 5) as usize);
        let first_end = group.variants[first.variant].0.period();
        assert_eq!(group.cycle(serial, first_end - 0.001).unwrap().index, 0);
        let next = group.cycle(serial, first_end).unwrap();
        assert_eq!(next.index, 1);
        assert_eq!(next.variant, (seed.roll() as u32 % 5) as usize);
        assert_eq!(group.cycle(serial, 0.0).unwrap().variant, first.variant);

        let caster = Mat4::IDENTITY.to_cols_array();
        let target = CurseTarget { position_hd: [0.0, 0.0, 14.0], head_shift_hd: [0.0; 3], yaw: std::f32::consts::PI,
            alive: true, hostile: true, can_be_attacked: true, valid_target: true, targetable: true };
        for (cast, resources) in std::iter::once((&fixed, &fixed_resources)).chain(group.variants.iter().map(|(cast, res)| (cast, res))) {
            let mut playback = Playback::new(resources.sources(), serial).unwrap();
            let mut roles = BTreeSet::new();
            let mut followed = false;
            let mut states = BTreeSet::new();
            let mut retired_first = false;
            let fixed_case = cast.id == DECREPIFY;
            let frame_limit = ((cast.period() + cast.action_s + 0.1) * HZ).ceil() as u32;
            for frame in 0..=frame_limit {
                let elapsed = f64::from(frame) / HZ;
                let mut target = target;
                if frame > 40 { target.head_shift_hd = [0.1, 0.4, -0.1]; }
                let eye = Vec3::new(if frame % 2 == 0 { 8.0 } else { -8.0 }, 14.0, -24.0);
                let view = Mat4::look_at_rh(eye, Vec3::Z * 7.0, Vec3::Y).to_cols_array();
                let draws = playback.advance(cast, resources, &caster, &[], target, (elapsed, 0.0), &view, &caster).unwrap();
                for effect in &playback.effects {
                    let (_, _, role) = effect.source(cast, resources);
                    if draws.iter().any(|draw| draw.instance == effect.serial) { roles.insert(role); }
                    followed |= role == "state" && frame > 40 && effect.at == target.state_anchor();
                    if role == "state" { states.insert(effect.cycle); }
                }
                if elapsed > cast.period() + 1.0 / HZ {
                    retired_first |= playback.effects.iter().filter(|effect| matches!(effect.placement, Placement::Target { .. })
                        && effect.cycle == 0).all(|effect| effect.live.inst.is_stopped());
                }
            }
            assert_eq!(roles, BTreeSet::from(["cast", "area", "application", "state"]));
            assert!(followed);
            assert!(retired_first && states == BTreeSet::from([0, 1]));
            let reset = Playback::new(resources.sources(), serial + 1).unwrap();
            assert!(reset.effects.is_empty() && reset.emitter.is_none() && reset.stream.instances.is_empty());
            if fixed_case {
                let mut rejected = Playback::new(resources.sources(), serial + 2).unwrap();
                let invalid = CurseTarget { hostile: false, ..target };
                let draws = rejected.advance(cast, resources, &caster, &[], invalid, (cast.action_s + 0.2, 0.0), &caster, &caster).unwrap();
                assert!(!draws.is_empty());
                assert!(rejected.effects.iter().all(|effect| !matches!(effect.placement, Placement::Target { .. } | Placement::Application { .. })));
            }
            println!("BE5 Knight curse {:?} area={} life={} rendered roles={roles:?}", cast.state_modifier, cast.client.area.id, cast.state_frames);
        }
    }

    #[test]
    #[ignore = "requires the installed Summoner and original Weaken programs"]
    fn installed_summoner_weaken_complete_playback() {
        use d2r_render::map_particles::castapi::diabclip::OBJFX_SIDE;

        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let root = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&root);
        let actor = crate::bestiary_view::load_preview_actor(repo, "summoner", None, None, &wgpu::Limits::default()).unwrap();
        let cast = CurseCast::load(&read, "summoner", 72, &actor.entity_path, &actor.set).unwrap();
        let event = cast.pulse.as_ref().unwrap();
        assert_eq!((cast.slot, cast.clip.as_str(), cast.state_frames, cast.client.aura_subtiles,
            cast.client.drop_radius_subtiles(), cast.client.area.id), (5, "skill1", 530, 12, 9, 183));
        assert_eq!(cast.client.wave_ticks().collect::<Vec<_>>(), [0, 3, 6]);
        assert!((cast.action_s - 0.5555556).abs() < 1e-5 && event.time_s == 0.0);
        assert!((event.life_s - 0.4267).abs() < 1e-5 && !event.hard_kill);
        let resources = CurseResources::load(repo, &cast, &actor.set).unwrap();
        assert_eq!(resources.sources().catalogue().effects.len(), 5);
        let skeleton = crate::bestiary_view::load_preview_actor(repo, "skeleton1", Some(("RH".into(), "scm".into())), None, &wgpu::Limits::default()).unwrap();
        assert!(skeleton.weapon.is_some() && skeleton.shield.is_none());
        let idle = skeleton.clip_aliases.get("neutral").map_or("neutral", String::as_str);
        let head = crate::bestiary_view::preview_head_socket(&skeleton.set.bone_names()).unwrap();
        let neutral = skeleton.set.pose_matrices(idle, 0.).unwrap().world[head];
        let neutral_seconds = skeleton.set.duration(idle).unwrap();
        let mut playback = Playback::new(resources.sources(), 93).unwrap();
        let caster = Mat4::IDENTITY.to_cols_array();
        let target = CurseTarget { position_hd: [0.0, 0.0, 14.0], head_shift_hd: [0.0; 3], yaw: std::f32::consts::PI,
            alive: true, hostile: true, can_be_attacked: true, valid_target: true, targetable: true };
        let mut roles = BTreeSet::new();
        let mut cues = Vec::new();
        let mut object_pose = None;
        let mut object_animated = false;
        let mut receiver_moves = false;
        for frame in 0..=((cast.period() + 0.1) * HZ).ceil() as usize {
            let now = frame as f64 / HZ;
            let current = skeleton.set.pose_matrices(idle, (now as f32).rem_euclid(neutral_seconds)).unwrap().world[head];
            let head_delta = Vec3::from_array(std::array::from_fn(|axis| current[12 + axis] - neutral[12 + axis]));
            let target = CurseTarget { head_shift_hd: (Quat::from_rotation_y(target.yaw) * head_delta).to_array(), ..target };
            let sign = if frame % 2 == 0 { 1.0 } else { -1.0 };
            let view = Mat4::look_at_rh(Vec3::new(sign * 18.0, 28.0, -27.0), Vec3::Z * 8.0, Vec3::Y).to_cols_array();
            let pose = actor.set.pose_matrices(&cast.clip, cast.pose_seconds(now)).unwrap();
            let mut draws = playback.advance(&cast, &resources, &caster, &pose.world, target, (now, 0.0), &view, &caster).unwrap();
            playback.advance_pulse(&cast, &resources, &caster, &pose.skin, now, &view, &mut draws).unwrap();
            cues.append(&mut playback.cues);
            for entry in &playback.effects {
                let (_, _, role) = entry.source(&cast, &resources);
                if !draws.iter().any(|draw| draw.instance == entry.serial) { continue; }
                if role == "state" || role == "application" {
                    assert_eq!(entry.at, target.state_anchor());
                    receiver_moves |= target.head_shift_hd.iter().any(|v| v.abs() > 1e-4);
                }
                if role == "area" { assert!(matches!(&entry.source_owner, Some(CurseSourceOwner::Drop(_)))); }
                if role == "state" { assert!(!entry.live.inst.cfg.allow_reference_stubs); }
                roles.insert((entry.cycle, role));
            }
            if let Some(object) = &playback.pulse {
                for data in draws.iter().filter(|draw| draw.instance == object.serial).filter_map(|draw| draw.data.as_ref()) {
                    if let Some(side) = data.side.get(OBJFX_SIDE) {
                        roles.insert((playback.cycle.unwrap(), "pulse"));
                        if let Some(old) = &object_pose { object_animated |= old != side; }
                        object_pose = Some(side.clone());
                    }
                }
            }
        }
        for role in ["pulse", "cast", "area", "state", "application"] { assert!(roles.contains(&(0, role)), "missing {role}"); }
        assert!(object_animated && receiver_moves && roles.contains(&(1, "pulse")));
        assert!(!playback.effects.iter().any(|effect| effect.cycle == 0));
        assert_eq!(cues.iter().map(|cue| cue.0.as_str()).collect::<Vec<_>>(),
            ["necromancer_curse_cast", "necromancer_weaken", "necromancer_curse_cast"]);
        let mut rejected = Playback::new(resources.sources(), 94).unwrap();
        let now = cast.action_s + 0.15;
        let hostile = CurseTarget { hostile: false, ..target };
        rejected.advance(&cast, &resources, &caster, &[], hostile, (now, 0.0), &caster, &caster).unwrap();
        assert!(!rejected.effects.iter().any(|e| matches!(e.placement, Placement::Target { .. } | Placement::Application { .. })));
        assert!(rejected.effects.iter().any(|e| matches!(&e.source_owner, Some(CurseSourceOwner::Drop(_)))));
        assert_eq!(rejected.cues.len(), 1);
        println!("BE5 Summoner Weaken original packet roles={roles:?} expiry={} cues={:?}", cast.period(), cues);
    }

    fn ribbon_pair_counts(program: &Program, instance: &d2r_particles::pvm::EffectInstance) -> Vec<(usize, u64, usize, usize)> {
        use d2r_particles::pvm::capture::{plan, source_identity_words};
        use d2r_render::map_particles::live_particles::{InputRow, RibbonPoint, ribbon_segments};

        let plans = plan(&program.effect.program).unwrap();
        let mut seen = BTreeSet::new();
        let mut counts = Vec::new();
        for (record, mode) in program.effect.configs.iter().zip(&program.effect.ribbons) {
            let Some(mode) = mode else { continue };
            if !seen.insert((record.layer, record.renderer)) { continue; }
            let pool = &instance.pools[record.layer];
            let inputs = &plans[record.layer].inputs;
            let rows: Vec<_> = pool.particles.iter().enumerate().filter(|(_, p)| !p.is_dead()).map(|(slot, p)| {
                let rows: Vec<_> = inputs.iter().filter(|row| row.renderer as u64 == record.renderer).map(|input| {
                    let storage = input.slot.filter(|index| (*index as usize) < pool.ext_count);
                    let value = storage.map(|index| pool.ext[slot * pool.ext_count + index as usize].l)
                        .or(input.constant).or_else(|| source_identity_words(input, p.source_identity));
                    InputRow { renderer: Some(record.renderer), semantic: input.semantic as u64, name: &input.name,
                        resolved: value.is_some(), words: value.unwrap_or_default() }
                }).collect();
                (p.self_id, p.parent_self_id, rows)
            }).collect();
            let points: Vec<RibbonPoint> = rows.iter().map(|(id, parent, rows)| (*id, *parent, rows.as_slice())).collect();
            let (segments, pairs) = ribbon_segments(&points, record.renderer, *mode, instance.view_camera().map(f64::from)).unwrap();
            counts.push((record.layer, record.renderer, pairs, segments.len()));
        }
        counts
    }

    #[test]
    #[ignore = "requires the original installed curse renderer records and translator"]
    fn installed_curse_cast_state_and_necklace_native_packet_sources() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        let mut errors = Vec::new();
        for (monster, hd, skill) in [("succubus1", "succubus1", 309), ("succubuswitch1", "succubuswitch1", 310),
            ("baalthrone", "baalthrone", 309)]
        {
            let actor = crate::bestiary_view::load_preview_actor(repo, hd, None, None, &wgpu::Limits::default()).unwrap();
            let cast = CurseCast::load(&read, monster, skill, &actor.entity_path, &actor.set).unwrap();
            let programs = if let Some(flash) = &cast.flash {
                vec![load_program(repo, "necklace", &flash.effect, Sim::Flash { active_s: flash.life_s as f32 }, flash.life_s).unwrap()]
            } else {
                let cast_life = seconds(cast.client.cast.lifetime_ticks);
                let state_life = seconds(cast.state_frames);
                vec![load_program(repo, "cursecast", &cast.cast, Sim::CurseMissileFlight {
                    speed: classic_subtiles_per_frame(cast.client.cast_velocity) * HD_PER_SUBTILE * CLASSIC_HZ,
                    range_frames: cast.client.cast.lifetime_ticks as f32, offset: cast.cast.offset,
                }, cast_life).unwrap(), load_program(repo, "overlay", &cast.overlay,
                    Sim::Flash { active_s: state_life as f32 }, state_life).unwrap()]
            };
            let catalogue = Arc::new(Catalogue { effects: programs.iter()
                .map(|p| (p.effect.effect.key.clone(), p.effect.effect.clone())).collect() });
            PreviewSources::prepare(repo, catalogue.clone()).unwrap();
            for program in programs {
                let view = Mat4::look_at_rh(Vec3::new(10.0, 18.0, -20.0), Vec3::Z * 7.0, Vec3::Y).to_cols_array();
                let mut live = Live::new(&program, 0.0).unwrap();
                let mut stream = ParticleStreamer::new(catalogue.clone(), BTreeMap::new()).unwrap();
                let mut rendered = 0;
                let mut drawn_frames = 0;
                for frame in 0..=(HZ as u32) {
                    let elapsed = f64::from(frame) / HZ;
                    if let Err(error) = live.tick(&program, elapsed, [0.0; 3], &view, |inst, age| program.sim.pose(inst, age as f32)) {
                        errors.push(format!("{monster} {skill} frame={frame}: {error} actual_pairs_drawn={:?}", ribbon_pair_counts(&program, &live.inst)));
                        break;
                    }
                    let mut draws = Vec::new();
                    live.draw(&program, 1, [0.0; 3], &mut stream, &mut draws).unwrap();
                    rendered = rendered.max(draws.len());
                    drawn_frames += u32::from(!draws.is_empty());
                }
                assert!(rendered > 0 && drawn_frames > 0);
                println!("BE5 curse original renderer {monster} skill={skill} packet={} capacity={} peak={rendered} visible_cpu_frames={drawn_frames} packet_bounds={:?} framing={:?}",
                    program.effect.effect.key, program.effect.configs.len(), program.effect.effect.bounds, captured_extent(&program));
                if matches!(program.sim, Sim::CurseMissileFlight { .. }) {
                    let idle_ribbon_records: BTreeSet<_> = program.effect.effect.records.iter().zip(&program.effect.ribbons).enumerate()
                        .filter(|(_, (record, mode))| mode.is_some() && (0..record.frames).all(|frame| !record.enabled(frame)))
                        .map(|(record, _)| record).collect();
                    assert!(!idle_ribbon_records.is_empty());
                    let pivot = Vec3::new(0.0, 2.0, 7.0);
                    let mut moving_camera = Live::new(&program, 0.0).unwrap();
                    let mut spares_activated = BTreeSet::new();
                    for heading in 0..12 {
                        let angle = heading as f32 * std::f32::consts::TAU / 12.0;
                        let distance = 12.0 + heading as f32;
                        let camera = |t: f32| {
                            let (sin, cos) = t.sin_cos();
                            let eye = pivot + Vec3::new(distance * sin, distance * 0.65, distance * cos);
                            Mat4::look_at_rh(eye, pivot, Vec3::Y).to_cols_array()
                        };
                        let mut fixed_camera = Live::new(&program, 0.0).unwrap();
                        for frame in 0..=289u32 {
                            let elapsed = f64::from(frame) / HZ;
                            if let Err(error) = fixed_camera.tick(&program, elapsed, [0.0; 3], &camera(angle), |inst, age| program.sim.pose(inst, age as f32)) {
                                errors.push(format!("{monster} {skill} heading={heading} frame={frame}: {error}"));
                                break;
                            }
                        }
                        let elapsed = f64::from(heading + 1) / 12.0;
                        if let Err(error) = moving_camera.tick(&program, elapsed, [0.0; 3], &camera(angle), |inst, age| program.sim.pose(inst, age as f32)) {
                            errors.push(format!("{monster} {skill} moving view at {elapsed}: {error}"));
                            break;
                        }
                        let mut draws = Vec::new();
                        moving_camera.draw(&program, 1, [0.0; 3], &mut stream, &mut draws).unwrap();
                        spares_activated.extend(draws.into_iter().filter_map(|draw| idle_ribbon_records.contains(&draw.record).then_some(draw.record)));
                    }
                    println!("BE5 curse ribbon capacity {skill} spare_zero_records={} live_spares_used={}", idle_ribbon_records.len(), spares_activated.len());
                }
            }
        }
        assert!(errors.is_empty(), "original curse role errors: {errors:#?}");
    }

    #[test]
    #[ignore = "requires original curse particle renderer packets and both monster rigs"]
    fn installed_curse_render_packets_state_follow_and_retirement() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        let target = CurseTarget { position_hd: [1.0, 0.0, 15.0], head_shift_hd: [0.0; 3], yaw: 0.0, alive: true, hostile: true,
            can_be_attacked: true, valid_target: true, targetable: true };
        let caster = Mat4::from_translation(Vec3::new(1.0, 0.0, 1.0)).to_cols_array();
        let mut errors = Vec::new();
        for (serial, monster, hd, skill) in [(1, "succubus1", "succubus1", 309), (2, "succubuswitch1", "succubuswitch1", 310)] {
            let actor = crate::bestiary_view::load_preview_actor(repo, hd, None, None, &wgpu::Limits::default()).unwrap();
            let cast = CurseCast::load(&read, monster, skill, &actor.entity_path, &actor.set).unwrap();
            for (role, result) in ["cast", "area", "state"].into_iter().zip(load_programs(repo, &cast)) {
                match result {
                    Ok(program) => println!("BE5 curse packet {monster} {skill} role={role} records={}", program.effect.configs.len()),
                    Err(error) => errors.push(format!("{monster} {skill} {role}: {error}")),
                }
            }
            if !errors.is_empty() { continue; }
            let resources = CurseResources::load(repo, &cast, &actor.set).unwrap();
            assert_eq!(resources.sources.catalogue().effects.len(), 3);
            println!("BE5 curse complete framing {monster} {skill} extents={:?}", resources.framing_extents());
            let mut playback = Playback::new(resources.sources(), serial).unwrap();
            let mut first_roles = BTreeSet::new();
            let mut state_ids = BTreeSet::new();
            let mut state_follow = false;
            let mut state_retired = false;
            let until = (cast.period() + cast.action_s + 0.5) * HZ;
            for n in 0..=until.ceil() as usize {
                let t = n as f64 / HZ;
                let mut target = target;
                if t >= cast.action_s + 0.5 { target.head_shift_hd = [0.25, 0.5, -0.25]; }
                let eye = if n % 2 == 0 { Vec3::new(10.0, 18.0, -20.0) } else { Vec3::new(-14.0, 11.0, -8.0) };
                let view = Mat4::look_at_rh(eye, Vec3::Z * 7.0, Vec3::Y).to_cols_array();
                let draws = playback.advance(&cast, &resources, &caster, &[], target, (t, 0.0), &view, &Mat4::IDENTITY.to_cols_array()).unwrap();
                for draw in &draws {
                    let effect = playback.effects.iter().find(|e| e.serial == draw.instance);
                    if let Some(effect) = effect {
                        let (_, _, role) = effect.source(&cast, &resources);
                        first_roles.insert(role);
                    }
                }
                for effect in &playback.effects {
                    if matches!(effect.placement, Placement::Target { .. }) {
                        state_ids.insert(effect.serial);
                        if t < cast.period() && target.head_shift_hd != [0.0; 3]
                            && effect.at == target.state_anchor() && effect.at != target.position_hd
                        {
                            state_follow = true;
                        }
                    }
                }
                if t > cast.period() && t < cast.period() + cast.action_s && !state_ids.is_empty() {
                    state_retired |= playback.effects.iter().all(|effect| {
                        !matches!(effect.placement, Placement::Target { .. }) || effect.live.inst.is_stopped()
                    });
                }
            }
            assert_eq!(first_roles, BTreeSet::from(["cast", "area", "state"]));
            assert!(state_follow && state_retired);
            assert_eq!(state_ids.len(), 2);

            let mut rejected = Playback::new(resources.sources(), serial).unwrap();
            let invalid = CurseTarget { targetable: false, ..target };
            for n in 0..90 {
                rejected.advance(&cast, &resources, &caster, &[], invalid, (f64::from(n) / HZ, 0.0), &Mat4::IDENTITY.to_cols_array(), &Mat4::IDENTITY.to_cols_array()).unwrap();
                assert!(rejected.effects.iter().all(|effect| !matches!(effect.placement, Placement::Target { .. })));
            }
            assert!(rejected.draw_serial > 1);
            let reset = Playback::new(resources.sources(), serial + 2).unwrap();
            assert!(reset.effects.is_empty() && reset.stream.instances.is_empty() && reset.emitter.is_none());
        }
        assert!(errors.is_empty(), "original curse packet errors: {errors:#?}");
    }

    #[test]
    #[ignore = "requires both original S2 rigs and their translated curse packets"]
    fn installed_curse_generic_s2_alternates_and_keeps_retiring_source_roles() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        let serial = 83;
        let caster = Mat4::IDENTITY.to_cols_array();
        let target = CurseTarget { position_hd: [0.0, 0.0, 14.0], head_shift_hd: [0.0; 3], yaw: 0.0, alive: true, hostile: true,
            can_be_attacked: true, valid_target: true, targetable: true };

        for monster in ["succubus1", "succubuswitch1"] {
            let actor = crate::bestiary_view::load_preview_actor(repo, monster, None, None, &wgpu::Limits::default()).unwrap();
            let group = CurseGroup::load(repo, &read, monster, &actor.entity_path, &actor.set).unwrap();
            let keys: BTreeSet<_> = group.variants.iter().flat_map(|(_, res)| res.programs.effects())
                .map(|effect| effect.key.as_str()).collect();
            assert_eq!(group.sources().catalogue().effects.len(), keys.len());
            assert!(keys.len() >= 5);
            let select = |index: usize| {
                let (cast, resources) = &group.variants[index];
                (cast, resources)
            };
            let first = group.cycle(serial, 0.).unwrap().variant;
            let first_duration = select(first).0.period();
            let pair = first_duration + select(first ^ 1).0.period();
            assert_eq!(group.selection(serial, first_duration - 0.001).unwrap().cast.id, select(first).0.id);
            assert_eq!(group.selection(serial, first_duration).unwrap().cast.id, select(first ^ 1).0.id);
            assert_eq!(group.selection(serial, pair).unwrap().cast.id, select(first).0.id);
            assert_eq!(group.selection(serial, pair).unwrap().local_s, 0.0);
            assert!(group.framing_extents().2.is_none());
            let mut playback = Playback::new(group.sources(), serial).unwrap();
            let mut draws_by_cycle = [BTreeSet::new(), BTreeSet::new()];
            let mut stopped = BTreeSet::new();
            let mut states = [None; 2];
            for n in 0..=((pair + 0.1) * HZ).ceil() as usize {
                let elapsed = n as f64 / HZ;
                let cycle = group.cycle(serial, elapsed).unwrap();
                let view = Mat4::look_at_rh(Vec3::new(8., 12., -20.), Vec3::Z * 7., Vec3::Y).to_cols_array();
                let draws = playback.advance_cycle(select, cycle, &caster, &[], target, (elapsed, 0.0), &view, &caster).unwrap();
                for effect in &playback.effects {
                    if effect.cycle < 2 {
                        let expected = first ^ effect.cycle as usize;
                        assert_eq!(effect.variant, expected);
                        let (cast, resources) = select(expected);
                        let (_, _, role) = effect.source(cast, resources);
                        if draws.iter().any(|draw| draw.instance == effect.serial) {
                            draws_by_cycle[effect.cycle as usize].insert(role);
                        }
                        if role == "state" {
                            states[effect.cycle as usize] = Some((effect.serial, effect.ends, cast.overlay.hard_kill));
                            if effect.live.inst.is_stopped() {
                                stopped.insert(effect.cycle);
                            }
                        }
                    }
                }
                for (index, state) in states.iter().enumerate() {
                    if let Some((id, ends, true)) = state && elapsed >= *ends
                        && !playback.effects.iter().any(|effect| effect.serial == *id)
                    {
                        stopped.insert(index as u64);
                    }
                }
            }
            for roles in draws_by_cycle { assert_eq!(roles, BTreeSet::from(["cast", "area", "state"])); }
            assert_eq!(stopped, BTreeSet::from([0, 1]));
        }
    }

}
