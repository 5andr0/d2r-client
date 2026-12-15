//! Preview-owned playback of the reused installed cast, missile and contact programs.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use d2r_assets::source::ExtractedFolder;
use d2r_render::map_actor::ModelInstances;
use d2r_render::map_particles::{Catalogue, ParticleDraw, M4, ParticleStreamer, mat};
use d2r_render::map_particles::castapi::modelmissile::flight_world;
use d2r_render::map_particles::cast::{AFTER_RANGE_CAP_S, MissilePlan, missile_instance_config, new_instance};
use d2r_render::map_particles::hitend::impact_host;
use d2r_render::map_particles::castapi::hydra::quat_of;
use d2r_render::map_particles::diablo::heading_quat;
use d2r_render::map_particles::particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources};

use super::{CYCLE_IDS, FIRST_CHILD_ID, FlightModel, ReuseCast, StaffFlash};
use super::super::cast_repeat::CastRepeat;
use super::super::effect_preview::{FlightPath, HZ, Live, MissileImpact as Impact, Program, Sim};
use super::super::skull::{PreviewAim, PreviewTarget, SkullFlight, SkullSpawn, fx::{PreviewFrame, SkullCue}};

const SCOPE: &str = "bestiary-reuse";

pub(in crate::bestiary_view) struct ReuseResources {
    flash: Option<Program>,
    overlay: Option<Program>,
    /// None: the flight program is the layerless dummy, which is neither packed nor spawned
    /// (engine volcano / shatter rule); the flight path, contact and children still run.
    flight: Option<Program>,
    children: Vec<Program>,
    sources: Arc<PreviewSources>,
    /// The flight entity's missile model (one shared model, one instance), if the cast has one.
    pub(in crate::bestiary_view) models: Option<ModelInstances>,
}

/// World matrix of the flight's missile model at flight age `age` s, None outside the flight
/// (the gameplay model missile is hidden at its end). The transform is modelmissile's
/// `flight_world` (unit heading, entity transform x unit world) placed so its entity offset
/// blends from the release emitter over the model's own TrackReleasePoint time (skull rule).
pub(super) fn model_world(model: &FlightModel, path: &SkullFlight, age: f64) -> Result<Option<M4>, String> {
    if !age.is_finite() || age < 0.0 || age > path.contact.time_s() {
        return Ok(None);
    }
    let dir = path.heading_at(age);
    let unit = flight_world(&model.row, [0.0; 3], dir, 0.0, 0.0, 0.0).ok_or("missile model transform unavailable")?;
    let offset = [unit[12], unit[13], unit[14]];
    let at = path.tracked_position(offset, model.track, age);
    let origin = std::array::from_fn(|i| at[i] - offset[i]);
    flight_world(&model.row, origin, dir, 0.0, 0.0, 0.0).map(Some).ok_or_else(|| "missile model transform unavailable".to_owned())
}

fn flash_sim(flash: &StaffFlash) -> Sim {
    match flash.life_s {
        Some(active_s) => Sim::Flash { active_s },
        None => Sim::NativeFlash { active_s: f32::INFINITY,
            root_word: d2r_particles::pvm::set::root_word_policy(&flash.event.program, 0) },
    }
}

/// Size both the full source Range and the gameplay after-Range run-out.
fn capture_frames(plan: &MissilePlan) -> usize {
    (f64::from(plan.range_s() + AFTER_RANGE_CAP_S) * HZ).ceil() as usize + 1
}

impl ReuseResources {
    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &ReuseCast) -> Result<Self, String> {
        let label = cast.name;
        let missile = |phase: String, plan: &MissilePlan| Program::load_with_capture_frames(repo, SCOPE, label, &phase,
            &plan.program, Sim::native_missile(plan), capture_frames(plan));
        let joined = |name: &str| format!("{label} {name} preparation stopped");
        let (flash, overlay, flight, children) = std::thread::scope(|scope| {
            // The Summoner staff flash is the same prepared program as its Glacial Spike cast;
            // the Hydra muzzle is this preview's own.
            // The Vampire cast wrist is one prepared program for all nine Vampire rows.
            let flash = cast.flash.as_ref().map(|flash| scope.spawn(move || if flash.oriented {
                Program::load_in(repo, SCOPE, label, "muzzle", &flash.event.program, flash_sim(flash))
            } else if flash.wrist.is_some() {
                Program::load_in(repo, SCOPE, "Vampire cast", "wrist", &flash.event.program, flash_sim(flash))
            } else {
                Program::load_in(repo, "bestiary-glacial", "Glacial Spike", "flash", &flash.event.program, flash_sim(flash))
            }));
            let overlay = cast.overlay.as_ref().map(|overlay| scope.spawn(move ||
                Program::load_in(repo, SCOPE, label, "caster", &overlay.program, Sim::Flash { active_s: cast.duration })));
            // Contact children use the gameplay missile pack, which carries the hit-effect host profile.
            let children: Vec<_> = cast.children.iter()
                .map(|child| scope.spawn(move ||
                    Program::load_gameplay_missile(repo, SCOPE, &format!("impact-{}", child.plan.missile), &child.plan)))
                .collect();
            // A flight whose only reference stub is the verified side axis runs under the source
            // SceneCtx with the live View, as the gameplay pack starts it (native_particles source_scene_view;
            // mode-missile: poison_nova of the skmage_pois family).
            let dummy = cast.flight.program.ends_with(DUMMY_PROGRAM);
            let flight = (!dummy).then(|| missile("flight".into(), &cast.flight).map(|mut program| {
                let source = &program.effect.program;
                if source.probe_host_functions.is_empty() && source.reference_stubs.as_slice() == ["view.axisSide_int_SceneCtx"] {
                    program.sim = Sim::source_view_missile(&cast.flight);
                }
                program
            })).transpose();
            let flash = flash.map(|job| job.join().map_err(|_| joined("flash"))?).transpose();
            let overlay = overlay.map(|job| job.join().map_err(|_| joined("overlay"))?).transpose();
            let children = children.into_iter().map(|job| job.join().map_err(|_| joined("contact"))?)
                .collect::<Result<Vec<_>, String>>();
            Ok::<_, String>((flash?, overlay?, flight?, children?))
        })?;
        let effects = flash.iter().chain(&overlay).chain(&flight).chain(&children)
            .map(|program| (program.effect.effect.key.clone(), program.effect.effect.clone()))
            .collect();
        let sources = PreviewSources::prepare(repo, Arc::new(Catalogue { effects }))
            .map_err(|error| error.to_string())?;
        // The installed model, read as the arrow preview reads its model (bestiary_arrow).
        let models = cast.model.as_ref().map(|model| {
            let mut source = ExtractedFolder::new(repo.join(".local/extracted")).map_err(|error| error.to_string())?;
            ModelInstances::load(&mut source, &[model.row.model.as_str()]).map_err(|error| error.to_string())
        }).transpose()?;
        Ok(Self { flash, overlay, flight, children, sources: Arc::new(sources), models })
    }

    pub(in crate::bestiary_view) fn sources(&self) -> &Arc<PreviewSources> { &self.sources }
}

struct Attached { live: Live, cycle: u64 }

/// A stationary contact child as the gameplay wall-hit unit starts it: the native missile
/// instance profile plus the program's hit-effect host profile (hitend).
fn child_live(plan: &MissilePlan, program: &Program, born: f64, sequence: u64) -> Result<Live, String> {
    let root_word = d2r_particles::pvm::set::root_word_policy(&program.effect.effect.key, sequence);
    let mut cfg = missile_instance_config(root_word, sequence, plan.range_frames);
    impact_host(&plan.program, &mut cfg);
    let inst = new_instance(program.effect.program.clone(), cfg).map_err(|error| error.0)?;
    Ok(Live::from_source_instance(inst, born))
}

/// The traced flight with the entity's TrackReleasePoint blend from the release emitter
/// to the entity offset (the gameplay cast adapter and the Doom Knight skull preview rule).
struct Tracked(SkullFlight);

impl FlightPath for Tracked {
    fn start(&self) -> [f32; 3] { self.0.start() }
    fn duration(&self) -> f64 { self.0.contact.time_s() }
    fn position(&self, plan: &MissilePlan, age: f64) -> [f32; 3] {
        self.0.tracked_position(plan.offset, plan.track_transition, age)
    }
    fn movement(&self, plan: &MissilePlan, age: f64) -> ([f32; 3], [f32; 3]) {
        let dir = self.0.heading_at(age);
        (dir, dir.map(|axis| axis * plan.speed_world_per_s))
    }
}

/// The layerless dummy program (mode-missile: greater_mummy_breath, the Unraveler breath).
const DUMMY_PROGRAM: &str = "/vfx_dummy_suppress2doverlay.particles";

/// A launched flight: the effect_preview MissileFlight rule with an optional live program, absent
/// for the layerless dummy flight.
struct Flight { live: Option<Live>, born: f64, path: Tracked, cycle: u64, contacted: bool }

impl Flight {
    fn position(&self, plan: &MissilePlan, age: f64) -> [f32; 3] { self.path.position(plan, age) }

    fn contact_time(&self) -> f64 { self.born + self.path.duration() }

    fn retired(&self, elapsed: f64) -> bool {
        self.finished(elapsed)
            && (self.live.as_ref().is_none_or(Live::unoccupied) || elapsed >= self.contact_time() + f64::from(AFTER_RANGE_CAP_S))
    }

    fn finished(&self, elapsed: f64) -> bool {
        elapsed >= self.contact_time() && self.live.as_ref().is_none_or(|live| live.inst.stopped_and_drained())
    }

    fn tick(&mut self, plan: &MissilePlan, program: Option<&Program>, elapsed: f64, view: &M4) -> Result<(), String> {
        let (Some(live), Some(program)) = (self.live.as_mut(), program) else { return Ok(()) };
        let anchor = self.path.start();
        let path = &self.path;
        live.tick(program, elapsed, anchor, view, |inst, age| {
            let (dir, velocity) = path.movement(plan, age);
            let at = path.position(plan, age);
            inst.set_owner_pose(std::array::from_fn(|i| at[i] - anchor[i]), heading_quat(dir));
            if age < path.duration() {
                inst.set_owner_velocity(velocity);
            } else {
                inst.set_owner_velocity([0.0; 3]);
                if !inst.is_stopped() { inst.stop_effect(); }
            }
        })
    }
}

struct Child { plan: usize, id: u64, impact: Impact, speed: f32 }

pub(in crate::bestiary_view) struct ReusePreview {
    playback: Playback,
    gpu: MapParticlesGpu,
    donor: Option<String>,
    lights: d2r_render::map_lights::MapLightSources,
}

struct Playback {
    repeat: CastRepeat,
    serial: u64,
    stream: ParticleStreamer,
    current_cycle: Option<u64>,
    flash_started: bool,
    launch_cycle: Option<u64>,
    flash: Option<Attached>,
    overlay: Option<Attached>,
    flights: Vec<Flight>,
    children: Vec<Child>,
    /// This frame's missile model instance (index, world), if a flight carries one.
    model: Option<(usize, M4)>,
    /// This frame's Vampire cast wrist draw frame, for its cast light.
    flash_world: Option<M4>,
}

impl Playback {
    fn new(resources: &ReuseResources, serial: u64) -> Result<Self, String> {
        let stream = ParticleStreamer::new(resources.sources.catalogue().clone(), BTreeMap::new())
            .map_err(|error| error.to_string())?;
        Ok(Self { repeat: Default::default(), serial, stream, current_cycle: None, flash_started: false,
            launch_cycle: None, flash: None, overlay: None, flights: Vec::new(), children: Vec::new(), model: None, flash_world: None })
    }

    #[allow(clippy::too_many_arguments)]
    fn advance(&mut self, cast: &ReuseCast, res: &ReuseResources, world: &M4, bones: &[M4], elapsed: f64, camera: &M4,
        target: Option<PreviewTarget>, mut sound: impl FnMut(SkullCue<'_>), mut cast_sound: impl FnMut(&str, [f32; 3]))
        -> Result<Vec<ParticleDraw>, String>
    {
        if !elapsed.is_finite() || elapsed < 0.0 {
            return Err(format!("invalid {} playback time", cast.name));
        }
        let name = cast.name;
        let heading = PreviewAim::actor_forward(world)?;
        let facing = heading_quat([heading[0], 0.0, heading[1]]);
        let serial = self.serial;
        let (cycle, cycle_start) = self.repeat.begin(elapsed, cast.duration);
        let origin = [world[12], world[13], world[14]];
        self.stream.instances.clear();
        self.model = None;
        self.flash_world = None;
        let mut draws = Vec::new();

        if self.current_cycle != Some(cycle) {
            self.current_cycle = Some(cycle);
            self.flash_started = false;
            if let Some(start) = &cast.start_sound { cast_sound(start, origin); }
            // castoverlay: one instance on the caster from SkillStarted to the cast clip end.
            if let Some(program) = &res.overlay {
                self.overlay = Some(Attached { live: Live::new(program, cycle_start)?, cycle });
            }
        }
        if let (Some(spec), Some(program), Some(overlay)) = (&cast.overlay, &res.overlay, &mut self.overlay) {
            let life = f64::from(cast.duration);
            let anchor = origin;
            overlay.live.tick(program, elapsed, anchor, camera, |inst, age| {
                inst.set_owner_pose(spec.offset, facing);
                inst.set_effect_running(age < life);
            })?;
            let age = elapsed - overlay.live.born;
            if age >= life && (spec.hard_kill || overlay.live.unoccupied()) {
                self.overlay = None;
            } else if let Some(count) = overlay.live.draw(program, overlay.cycle * CYCLE_IDS + 2, anchor, &mut self.stream, &mut draws)? {
                println!("906 bestiary {name} overlay serial={serial} cycle={} overlay={} records={count}", overlay.cycle, spec.name);
            }
        }
        if let (Some(spec), Some(program)) = (&cast.flash, &res.flash) {
            let flash_at = cycle_start + f64::from(spec.event.time);
            if elapsed >= flash_at && !self.flash_started {
                self.flash_started = true;
                let live = if spec.life_s.is_some() { Live::new(program, flash_at)? } else { Live::new_native(program, flash_at, cycle)? };
                self.flash = Some(Attached { live, cycle });
            }
            if let (Some(flash), Some(track)) = (&mut self.flash, &spec.wrist) {
                // The raw SC host's wrist mount (fx vampire_cast): owner pose and velocity of the original
                // cast clip's wrist per 60 Hz tick, in actor space; the draw frame carries the socket scale.
                let due = ((elapsed - flash.live.born).max(0.0) * HZ).floor() as u64 + 1;
                let frame = track.advance(&mut flash.live.inst, world, camera, due)?;
                program.verify_capacity(&flash.live.inst)?;
                self.flash_world = Some(frame);
                if let Some(count) = flash.live.draw_world(program, flash.cycle * CYCLE_IDS + 1, frame, &mut self.stream, &mut draws)? {
                    println!("906 bestiary {name} wrist serial={serial} cycle={} joint={} records={count}", flash.cycle, spec.event.bone);
                }
            } else if let Some(flash) = &mut self.flash {
                let bone = bones.get(spec.joint).ok_or_else(|| format!("{name} flash joint has no current pose"))?;
                let socket = mat(bone, world);
                let anchor = [socket[12], socket[13], socket[14]];
                // The Hydra muzzle follows its bone's rotation (sorcfire bone motion).
                let rotation = if spec.oriented { quat_of(&socket) } else { facing };
                flash.live.tick(program, elapsed, anchor, camera, |inst, age| {
                    inst.set_owner_pose([0.0; 3], rotation);
                    if let Some(life) = spec.life_s { inst.set_effect_running(age < f64::from(life)); }
                })?;
                let age = elapsed - flash.live.born;
                if spec.life_s.is_some_and(|life| age >= f64::from(life) && (spec.event.hard_kill || flash.live.unoccupied())) {
                    self.flash = None;
                } else if let Some(count) = flash.live.draw(program, flash.cycle * CYCLE_IDS + 1, anchor, &mut self.stream, &mut draws)? {
                    println!("906 bestiary {name} flash serial={serial} cycle={} joint={} at={anchor:?} records={count}", flash.cycle, spec.event.bone);
                }
            }
        }

        let launch_at = cycle_start + f64::from(cast.launch_s);
        if elapsed >= launch_at && self.launch_cycle != Some(cycle) {
            self.launch_cycle = Some(cycle);
            let aim = PreviewAim::from_actor_world(world, cast.target_hd)?.with_receiver(target)?;
            let path = Tracked(SkullFlight::trace_aim(&cast.row, origin, aim)?
                .with_release(SkullSpawn { origin, release: cast.release_at(world) }));
            let live = res.flight.as_ref().map(|program| Live::new_native(program, launch_at, cycle)).transpose()?;
            let flight = Flight { live, born: launch_at, path, cycle, contacted: false };
            let at = flight.position(&cast.flight, 0.0);
            println!("906 bestiary {name} launch serial={serial} cycle={cycle} missile={} at={at:?}", cast.flight.missile);
            if !cast.row.travel_sound.is_empty() && elapsed < flight.contact_time() {
                sound(SkullCue::Launch { cycle, name: &cast.row.travel_sound, at });
            }
            self.flights.push(flight);
        }
        for flight in &mut self.flights {
            let cycle = flight.cycle;
            flight.tick(&cast.flight, res.flight.as_ref(), elapsed, camera)?;
            // hardKillOnDestroy removes the flight's particles at its end.
            let destroyed = cast.flight_hard_kill && elapsed >= flight.contact_time();
            if !destroyed && !flight.retired(elapsed)
                && let (Some(live), Some(program)) = (flight.live.as_mut(), res.flight.as_ref())
                && let Some(count) = live.draw(program, cycle * CYCLE_IDS + 3, flight.path.start(), &mut self.stream, &mut draws)?
            {
                let frame = live.inst.frame;
                let at = flight.position(&cast.flight, elapsed - flight.born);
                println!("906 bestiary {name} flight draw serial={serial} cycle={cycle} records={count} vm_frame={frame} at={at:?}");
            }
            if let Some(model) = cast.model.as_ref().filter(|_| self.model.is_none())
                && let Some(world) = model_world(model, &flight.path.0, elapsed - flight.born)?
            {
                self.model = Some((0, world));
            }
            if elapsed < flight.contact_time() {
                sound(SkullCue::Follow { cycle, at: flight.position(&cast.flight, elapsed - flight.born) });
            } else if !flight.contacted {
                flight.contacted = true;
                let born = flight.contact_time();
                let spawns = cast.contact_spawns_seeded(&flight.path.0, cycle, |cell, start| {
                    println!("906 bestiary {name} empty disc binding cycle={cycle} cell={cell:?} rand_start={start}");
                })?;
                let explosion = flight.path.0.hit.explosion.as_ref().and_then(|x| cast.children.iter().find(|c| c.plan.missile == x.name));
                let (offset, track) = explosion.map_or((cast.flight.offset, cast.flight.track_transition), |child| (child.plan.offset, None));
                let at = flight.path.0.tracked_position(offset, track, flight.path.0.contact.time_s());
                sound(SkullCue::Contact { cycle, hit_sound: flight.path.0.hit.hit_sound.as_deref(), at,
                    receiver_hit: flight.path.0.hits_receiver().then_some(born) });
                let dir = flight.path.0.heading_at(flight.path.0.contact.time_s());
                for (index, spawn) in spawns.iter().enumerate() {
                    // HOST POLICY: one native seed sequence per child of the cycle.
                    let sequence = cycle * CYCLE_IDS + index as u64;
                    let live = child_live(&cast.children[spawn.child].plan, &res.children[spawn.child], born, sequence)?;
                    self.children.push(Child { plan: spawn.child, id: cycle * CYCLE_IDS + FIRST_CHILD_ID + index as u64,
                        impact: Impact { live, at: spawn.at, dir: spawn.dir.unwrap_or(dir), cycle }, speed: spawn.speed });
                }
                println!("906 bestiary {name} contact serial={serial} cycle={cycle} tick={} reason={:?} at={at:?} children={}",
                    flight.path.0.contact.tick, flight.path.0.contact.end, spawns.len());
            }
        }
        self.flights.retain(|flight| !(flight.retired(elapsed) || (cast.flight_hard_kill && flight.contacted)));
        for child in &mut self.children {
            let (plan, program) = (&cast.children[child.plan].plan, &res.children[child.plan]);
            child.impact.tick_drifting(plan, program, elapsed, camera, child.speed)?;
            let destroyed = cast.children[child.plan].hard_kill && elapsed >= child.impact.live.born + f64::from(plan.range_s());
            if !destroyed && let Some(count) = child.impact.live.draw(program, child.id, child.impact.at, &mut self.stream, &mut draws)? {
                println!("906 bestiary {name} child draw serial={serial} cycle={} missile={} records={count} at={:?}",
                    child.impact.cycle, plan.missile, child.impact.at);
            }
        }
        self.children.retain(|child| {
            let spec = &cast.children[child.plan];
            let end = child.impact.live.born + f64::from(spec.plan.range_s());
            !(child.impact.retired(&spec.plan, elapsed) || (spec.hard_kill && elapsed >= end))
        });
        if self.launch_cycle == Some(cycle)
            && self.flights.iter().all(|f| f.contacted && f.finished(elapsed))
            && self.children.iter().all(|c| c.impact.finished(&cast.children[c.plan].plan, elapsed)) {
            self.repeat.finish(elapsed);
        }
        Ok(draws)
    }
}

impl ReusePreview {
    pub(in crate::bestiary_view) fn new(_cast: &ReuseCast, resources: &ReuseResources, serial: u64, _center: [f32; 2],
        _target: [f32; 2], gpu: MapParticlesGpu) -> Result<Self, String>
    {
        Ok(Self { playback: Playback::new(resources, serial)?, gpu, donor: None, lights: Default::default() })
    }

    pub(in crate::bestiary_view) fn repeat(&self) -> CastRepeat { self.playback.repeat }

    /// The cast's world point lights this frame (the Vampire cast wrist light).
    pub(in crate::bestiary_view) fn world_lights(&self) -> &[d2r_render::map_lights::WorldPointLight] {
        &self.lights.points
    }

    /// The missile model instance staged by the last `stage`, for `ReuseResources::models`.
    pub(in crate::bestiary_view) fn model_world(&self) -> Option<(usize, M4)> { self.playback.model }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::bestiary_view) fn stage(&mut self, cast: &ReuseCast, res: &ReuseResources, world: &M4, bones: &[M4],
        elapsed: f64, view: &PreviewFrame<'_>, sound: impl FnMut(SkullCue<'_>), cast_sound: impl FnMut(&str, [f32; 3]))
        -> Result<ParticleGpuStats, String>
    {
        let camera = &view.authored.view;
        let draws = self.playback.advance(cast, res, world, bones, elapsed, camera, view.target, sound, cast_sound)?;
        // The Vampire cast wrist's authored point light, admitted as the raw SC timeline host admits it.
        wrist_lights(&self.playback, res, &mut self.lights, elapsed);
        if self.gpu.lit() {
            let light = view.lighting.as_ref().ok_or_else(|| format!("missing original {} particle lighting", cast.name))?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = (*light.images).clone();
                self.gpu.set_lit_images(a, b).map_err(|error| error.to_string())?;
                self.donor = Some(light.donor.into());
            }
            self.gpu.set_environment(view.queue, light.bank, light.lights).map_err(|error| error.to_string())?;
        }
        let stats = self.gpu.update(view.device, view.queue, &self.playback.stream, &draws, camera, &view.authored.projection)
            .map_err(|error| error.to_string())?;
        drop(self.gpu.take_released());
        Ok(stats)
    }

    pub(in crate::bestiary_view) fn encode(&self, enc: &mut wgpu::CommandEncoder, view: &PreviewFrame<'_>,
        stats: &mut ParticleGpuStats) -> Result<Option<wgpu::TextureView>, String>
    {
        self.gpu.encode(enc, view.hdr, view.hdr_view, view.depth, None, stats).map_err(|error| error.to_string())?;
        Ok(self.gpu.preview_transmission())
    }

    /// The skill pass as the guest of the actor's ambient effects (`ambient` hosts): one particle
    /// frame in the original order, soft depth and opaque of both, ONE weighted accumulation with
    /// both instances' weighted items, the host's resolve, then both additives. `stats` is the
    /// ambient's and receives the guest's weighted draws. A refusal (different extents, reduced
    /// Transparency Quality levels) is checked before anything is encoded, so the caller can still
    /// draw both effects on their own passes.
    pub(in crate::bestiary_view) fn encode_over(&self, ambient: &MapParticlesGpu, enc: &mut wgpu::CommandEncoder,
        view: &PreviewFrame<'_>, stats: &mut ParticleGpuStats) -> Result<Joint, String>
    {
        match ambient.encode_joint_preview(&self.gpu, enc, view.hdr, view.hdr_view, view.depth, stats) {
            Ok(transmission) => Ok(Joint::Drawn(transmission)),
            Err(d2r_render::Error::Invalid(reason)) if joint_refusal(&reason) => Ok(Joint::Refused(reason)),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// Outcome of [`ReusePreview::encode_over`].
pub(in crate::bestiary_view) enum Joint {
    /// Both effects are in the HDR target; the single reveal for the composite.
    Drawn(Option<wgpu::TextureView>),
    /// Nothing was encoded; draw the ambient and the skill pass on their own.
    Refused(String),
}

/// particle_gpu `encode_joint_preview` refuses before encoding when the two preview extents differ or
/// either instance has reduced Transparency Quality levels this frame. Any other error comes from
/// encoding itself and is reported like the separate passes' errors.
fn joint_refusal(reason: &str) -> bool {
    ["joint: preview extents differ", "joint: a preview instance has reduced Transparency Quality levels"]
        .iter().any(|refusal| reason.contains(refusal))
}

/// Records the program draws for `live` on its current frame (enabled frames).
fn visible(program: &Program, live: &Live) -> usize {
    use d2r_render::map_particles::live_skull::enabled;
    program.effect.frames(&live.inst).map_or(0, |frames| frames.iter().filter(|frame| enabled(frame)).count())
}

/// mode-missile client report (`mode_missile_seam`): two replay cycles of `cast` on the CPU at
/// 60 Hz with a receiver 12 HD units ahead, through the playback the view runs. Err when a cycle
/// does not launch once on its schedule or does not reach its contact; Ok: the launches, contacts,
/// model frames and the most enabled records of the flash, flight and contact children.
pub(in crate::bestiary_view) fn mode_playback(repo: &Path, cast: &ReuseCast, actor: &d2r_render::map_actor::ActorSet,
    world0: &M4) -> Result<String, String>
{
    const RATE: f64 = 60.0;
    let res = ReuseResources::load(repo, cast)?;
    let view = glam::Mat4::look_at_rh(glam::Vec3::new(14.0, 18.0, -26.0), glam::Vec3::Y * 4.0, glam::Vec3::Y).to_cols_array();
    let aim = PreviewAim::from_actor_world(world0, cast.target_hd)?;
    let receiver = PreviewTarget {
        position_hd: [aim.center[0] + 12. * aim.forward[0], world0[13], aim.center[1] + 12. * aim.forward[1]],
        size: 2, alive: true, hostile: true, attackable: true };
    let mut play = Playback::new(&res, 17)?;
    let (mut launches, mut contacts, mut peaks, mut model_frames) = (Vec::new(), Vec::new(), [0usize; 3], 0usize);
    for frame in 0..(30. * RATE) as usize {
        let time = frame as f64 / RATE;
        let (cycle, start) = play.repeat.sample(time, cast.duration);
        if cycle == 2 { break; }
        let pose = actor.pose_matrices(cast.clip(), play.repeat.pose(time, cast.duration, cast.duration)).map_err(|error| error.to_string())?;
        play.advance(cast, &res, world0, &pose.world, time, &view, Some(receiver), |cue| {
            if let SkullCue::Contact { cycle, .. } = cue { contacts.push(cycle); }
        }, |_, _| {})?;
        if play.launch_cycle == Some(cycle) && launches.len() == cycle as usize {
            let scheduled = start + f64::from(cast.launch_s);
            if !(scheduled..scheduled + 1. / RATE + 1e-6).contains(&time) {
                return Err(format!("cycle {cycle} launched at {time:.4} s, scheduled {scheduled:.4} s"));
            }
            launches.push(time);
        }
        model_frames += usize::from(play.model.is_some());
        if let (Some(flash), Some(program)) = (&play.flash, &res.flash) { peaks[0] = peaks[0].max(visible(program, &flash.live)); }
        if let Some(program) = &res.flight {
            for live in play.flights.iter().filter_map(|flight| flight.live.as_ref()) { peaks[1] = peaks[1].max(visible(program, live)); }
        }
        for child in &play.children { peaks[2] = peaks[2].max(visible(&res.children[child.plan], &child.impact.live)); }
    }
    if launches.len() != 2 || contacts != [0, 1] {
        return Err(format!("playback launches {launches:?} contacts {contacts:?}"));
    }
    Ok(format!("playback60=launches{launches:.4?} contacts={contacts:?} model_frames={model_frames} peaks[flash,flight,children]={peaks:?}"))
}

/// The cast light of this frame's Vampire cast wrist (ReusePreview::stage and the CPU seam).
fn wrist_lights(play: &Playback, res: &ReuseResources, lights: &mut d2r_render::map_lights::MapLightSources, elapsed: f64) {
    if let (Some(frame), Some(flash), Some(program)) = (play.flash_world, &play.flash, &res.flash)
        && d2r_render::map_particle_lights::cast_lights_enabled()
    {
        let effect = program.effect.as_ref();
        d2r_render::map_particle_lights::cast_lights(
            std::iter::once((effect.effect.key.as_str(), effect, &flash.live.inst, frame)), lights, (elapsed * HZ) as u64);
    } else {
        lights.points.clear();
    }
}

/// The first cast and its replay at 60 Hz with a receiver ahead, CPU only.
pub(in crate::bestiary_view) fn cpu_run(cast: &ReuseCast, res: &ReuseResources, actor: &d2r_render::map_actor::ActorSet,
    world: &M4) -> Result<crate::bestiary_view::monster_fx_seam::ReuseRun, String>
{
    let mut out = crate::bestiary_view::monster_fx_seam::ReuseRun {
        slot: cast.slot, name: cast.name.into(), duration: cast.duration, launch_s: cast.launch_s,
        flight: (cast.flight.missile.clone(), cast.flight.entity.clone(), cast.flight.track_transition),
        flash: cast.flash.as_ref().map(|flash| (flash.event.bone.clone(), flash.event.time, flash.wrist.is_some())),
        children: cast.children.iter().map(|child| child.plan.missile.clone()).collect(),
        withheld: cast.withheld.clone(),
        model: cast.model.as_ref().map(|model| (model.row.model.clone(), model.track)),
        omissions: cast.omissions.clone(),
        ..Default::default()
    };
    let eye = [world[12] + 14.0, world[13] + 18.0, world[14] - 26.0];
    let view = glam::Mat4::look_at_rh(eye.into(), glam::Vec3::new(world[12], world[13] + 4.0, world[14]), glam::Vec3::Y).to_cols_array();
    let aim = PreviewAim::from_actor_world(world, cast.target_hd)?;
    let receiver = PreviewTarget {
        position_hd: [aim.center[0] + 12. * aim.forward[0], world[13], aim.center[1] + 12. * aim.forward[1]],
        size: 2, alive: true, hostile: true, attackable: true };
    let origin = [world[12], world[13], world[14]];
    let inactive = PreviewTarget { alive: false, ..receiver };
    for path in [
        SkullFlight::trace_aim(&cast.row, origin, aim.with_receiver(Some(receiver))?)?,
        SkullFlight::trace_aim(&cast.row, origin, aim)?,
        SkullFlight::open_receiver(&cast.row, origin, aim.target, inactive)?,
    ] {
        let cell = d2r_game::missile_collision::cell_of(path.contact.pos_q16);
        let mut empty: [Vec<_>; 2] = Default::default();
        for (cycle, requests) in empty.iter_mut().enumerate() {
            cast.contact_spawns_seeded(&path, cycle as u64, |[x, z], start| {
                requests.push(([x - cell[0], z - cell[1]], start));
            })?;
        }
        let spawns = cast.contact_spawns(&path)?.into_iter()
            .map(|spawn| (cast.children[spawn.child].plan.program.clone(), spawn.at)).collect();
        if let Some(model) = &cast.model {
            if model_world(model, &path, 0.)?.is_none() || model_world(model, &path, path.contact.time_s() + 0.01)?.is_some() {
                return Err("missile model lifetime differs from flight".into());
            }
        }
        out.ends.push(crate::bestiary_view::monster_fx_seam::Contact {
            end: path.contact.end.kind(), tick: path.contact.tick, impact: path.impact, spawns, empty,
        });
    }
    let mut play = Playback::new(res, 17)?;
    let mut lights = d2r_render::map_lights::MapLightSources::default();
    let mut contacts = Vec::new();
    let mut start_sounds = 0;
    let mut seen_children = std::collections::BTreeSet::new();
    for frame in 0..(30. * HZ) as usize {
        let time = frame as f64 / HZ;
        let (cycle, start) = play.repeat.sample(time, cast.duration);
        if cycle == 2 { break; }
        let pose = actor.pose_matrices(cast.clip(), play.repeat.pose(time, cast.duration, cast.duration)).map_err(|e| e.to_string())?;
        let launched_before = play.launch_cycle;
        let draws = play.advance(cast, res, world, &pose.world, time, &view, Some(receiver), |cue| {
            if let SkullCue::Contact { cycle, receiver_hit, .. } = cue {
                contacts.push(cycle);
                out.receiver_hits += usize::from(receiver_hit.is_some());
            }
        }, |_, _| start_sounds += 1)?;
        out.model_frames += usize::from(play.model.is_some());
        if play.launch_cycle != launched_before {
            let scheduled = start + f64::from(cast.launch_s);
            if !(scheduled..scheduled + 1. / HZ + 1e-6).contains(&time) {
                return Err(format!("cycle {cycle}: launch at {time}, scheduled {scheduled}"));
            }
            out.launches.push(time);
            if cycle == 0 && let Some(flight) = play.flights.last() {
                let at = flight.position(&cast.flight, 0.0);
                out.flight_start = Some(std::array::from_fn(|i| at[i] - world[12 + i]));
            }
        }
        for child in &play.children {
            if seen_children.insert(child.id) {
                *out.spawned.entry(cast.children[child.plan].plan.missile.clone()).or_default() += 1;
            }
        }
        wrist_lights(&play, res, &mut lights, time);
        if !lights.points.is_empty() { out.light_frames += 1; }
        out.peak_lights = out.peak_lights.max(lights.points.len());
        if let Some(flash) = play.flash.as_ref().filter(|flash| flash.cycle == 0) {
            out.wrist_ticks = flash.live.inst.frame;
        }
        // Count the actual enabled draws returned by Playback, including dynamic direct-PVM records.
        let mut counts = [0; 4];
        for draw in draws {
            let group = match draw.instance % CYCLE_IDS {
                1 => 0,
                2 => 1,
                3 => 2,
                _ => 3,
            };
            counts[group] += 1;
        }
        for (peak, count) in out.peaks.iter_mut().zip(counts) { *peak = (*peak).max(count); }
    }
    out.contacts = contacts;
    out.start_sounds = start_sounds;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use glam::{Mat4, Vec3};
    use d2r_render::map_particles::live_skull::enabled;

    use super::*;
    use super::super::tests::ROWS;

    /// Only particle_gpu's two pre-encode refusals fall back to the separate passes; an encoding error
    /// (a dropped group, a missing ring) still fails the frame as the separate passes do.
    #[test]
    fn joint_refusals_fall_back_and_encode_errors_do_not() {
        assert!(joint_refusal("map_particles: joint: preview extents differ ([640, 480] and [320, 240])"));
        assert!(joint_refusal("map_particles: joint: a preview instance has reduced Transparency Quality levels this frame"));
        assert!(!joint_refusal("map_particles: shared draw group dropped between update and encode"));
        assert!(!joint_refusal("map_particles: batch vertex ring"));
    }

    fn visible(program: &Program, live: &Live) -> usize {
        program.effect.frames(&live.inst).unwrap().iter().filter(|frame| enabled(frame)).count()
    }

    /// Every covered row at three frame rates, with and without the receiver: launch once per
    /// cycle on the source action, contact children on every contact, and the repeat restart
    /// (replay) only after the previous cast drained.
    #[test]
    #[ignore = "requires the installed casters, missile programs and prepared entries"]
    fn installed_reuse_playback_replay_and_contacts() {
        use super::super::super::skull::PreviewTarget;
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let root = std::env::var_os("D2R_ROOT").expect("repository with installed capture inputs");
        let repo = Path::new(&root);
        let mut actors = BTreeMap::new();
        let mut prepared = BTreeMap::new();
        for (monster, id, rig) in ROWS.into_iter().filter(|(monster, id, _)| super::super::slot(monster, *id).is_some()) {
            let actor = actors.entry(rig).or_insert_with(||
                crate::bestiary_view::load_preview_actor(repo, rig, None, None, &wgpu::Limits::default()).unwrap());
            let cast = ReuseCast::load(&read, monster, id, &actor.entity_path, &actor.set).unwrap();
            let res = prepared.entry((id, cast.flight.missile.clone()))
                .or_insert_with(|| ReuseResources::load(repo, &cast).unwrap());
            assert_eq!(res.children.len(), cast.children.len());
            assert_eq!([res.flash.is_some(), res.overlay.is_some()], [cast.flash.is_some(), cast.overlay.is_some()]);
            for (child, program) in cast.children.iter().zip(&res.children) {
                let view = Mat4::look_at_rh(Vec3::new(14.0, 18.0, -26.0), Vec3::ZERO, Vec3::Y).to_cols_array();
                let mut impact = Impact { live: child_live(&child.plan, program, 0.0, 0).unwrap(), at: [0.0; 3], dir: [0.0, 0.0, 1.0], cycle: 0 };
                let mut trace = Vec::new();
                for frame in 0..90 {
                    impact.tick(&child.plan, program, frame as f64 / HZ, &view).unwrap();
                    let alive: usize = (0..impact.live.inst.pools.len()).map(|n| impact.live.inst.alive(n)).sum();
                    trace.push((visible(program, &impact.live), alive));
                }
                println!("BE child {monster} {} program={} range_s={} hard_kill={} [visible,alive] by frame={trace:?}",
                    child.plan.missile, child.plan.program, child.plan.range_s(), child.hard_kill);
                assert!(trace.iter().any(|(visible, _)| *visible > 0), "{monster} {} draws nothing in isolation", child.plan.missile);
            }
            let view = Mat4::look_at_rh(Vec3::new(14.0, 18.0, -26.0), Vec3::Y * 4.0, Vec3::Y).to_cols_array();
            let aim = PreviewAim::from_actor_world(&actor.world0, cast.target_hd).unwrap();
            let receiver = PreviewTarget {
                position_hd: [aim.center[0] + 12. * aim.forward[0], actor.world0[13], aim.center[1] + 12. * aim.forward[1]],
                size: 2, alive: true, hostile: true, attackable: true };
            for (rate, target) in [(24., None), (60., Some(receiver)), (120., None)] {
                let mut play = Playback::new(res, 17).unwrap();
                let mut launches = [None; 2];
                let mut contacts = Vec::new();
                let mut peaks = [0usize; 4];
                let mut start_sounds = 0;
                let mut previous_end = None;
                for frame in 0..(30. * rate) as usize {
                    let time = frame as f64 / rate;
                    let (cycle, start) = play.repeat.sample(time, cast.duration);
                    if cycle == 2 { break; }
                    if start == time && cycle > 0 {
                        assert!(previous_end.is_some_and(|end| time > end && time - end <= 1. / rate + 1e-6), "{monster} replay restart");
                    }
                    let pose = actor.set.pose_matrices(cast.clip(), play.repeat.pose(time, cast.duration, cast.duration)).unwrap();
                    play.advance(&cast, res, &actor.world0, &pose.world, time, &view, target, |cue| {
                        if let SkullCue::Contact { cycle, receiver_hit, .. } = cue {
                            assert_eq!(receiver_hit.is_some(), target.is_some());
                            contacts.push(cycle);
                        }
                    }, |_, _| start_sounds += 1).unwrap();
                    if play.launch_cycle == Some(cycle) && launches[cycle as usize].is_none() {
                        let scheduled = start + f64::from(cast.launch_s);
                        assert!((scheduled..scheduled + 1. / rate + 1e-6).contains(&time), "{monster} launch {time} vs {scheduled}");
                        launches[cycle as usize] = Some(time);
                    }
                    if let (Some(flash), Some(program)) = (&play.flash, &res.flash) { peaks[0] = peaks[0].max(visible(program, &flash.live)); }
                    if let (Some(overlay), Some(program)) = (&play.overlay, &res.overlay) { peaks[1] = peaks[1].max(visible(program, &overlay.live)); }
                    if let Some(program) = &res.flight {
                        for live in play.flights.iter().filter_map(|flight| flight.live.as_ref()) { peaks[2] = peaks[2].max(visible(program, live)); }
                    }
                    for child in &play.children { peaks[3] = peaks[3].max(visible(&res.children[child.plan], &child.impact.live)); }
                    if play.launch_cycle == Some(cycle) && play.flights.iter().all(|f| f.contacted && f.finished(time))
                        && play.children.iter().all(|c| c.impact.finished(&cast.children[c.plan].plan, time)) {
                        previous_end = Some(time);
                    }
                }
                assert!(launches.iter().all(Option::is_some), "{monster} {rate}Hz launches {launches:?}");
                assert_eq!(contacts, [0, 1], "{monster} {rate}Hz");
                assert_eq!(start_sounds, if cast.start_sound.is_some() { 2 } else { 0 });
                assert!(peaks[2] > 0, "{monster} {rate}Hz flight peaks {peaks:?}");
                assert_eq!(peaks[3] > 0, !cast.children.is_empty(), "{monster} {rate}Hz children peaks {peaks:?}");
                assert_eq!(peaks[0] > 0, cast.flash.is_some(), "{monster} flash peaks {peaks:?}");
                assert_eq!(peaks[1] > 0, cast.overlay.is_some(), "{monster} overlay peaks {peaks:?}");
                println!("BE playback {monster} {} {rate}Hz receiver={} launches={launches:?} end={previous_end:?} peaks[flash,overlay,flight,children]={peaks:?}",
                    cast.name, target.is_some());
            }
        }
    }
}
