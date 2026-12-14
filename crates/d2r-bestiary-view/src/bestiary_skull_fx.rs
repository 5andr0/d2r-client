//! Original skull particle and Standard mesh draw data for a private Bestiary pass.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use glam::{Mat4, Quat, Vec3};
use d2r_assets::prepared;
use d2r_assets::source::ExtractedFolder;
use d2r_particles::pvm::{EffectInstance, runtime::ViewInput};
use d2r_render::map_actor::{ActorSet, ModelInstances};
use d2r_render::map_particles::{Catalogue, ParticleDraw, ParticleEffect, ParticleInstance, M4, ParticleStreamer, mat, scale, translate};
use d2r_render::map_particles::cast::Release;
use d2r_render::map_particles::diablo::heading_quat;
use d2r_render::map_particles::particle_gpu::{ParticleGpuStats, MapParticlesGpu};
use d2r_render::map_particles::live_skull::{Core, LiveSkull, enabled};
use d2r_render::map_particles::native_particles::NativeEffect;
use d2r_render::map_particles::skull::{SKULL_BUNDLES, SKULL_CORES};
use d2r_render::prepared::{SKULLS, skull::Skulls};

use super::{PreviewAim, ShowcaseWall, SkullCast, SkullFlight, SkullFrame, SkullPlayback, SkullSpawn, SkullVariant};

#[path = "bestiary_knight_hands.rs"]
mod hands;

struct Original {
    live: LiveSkull,
    core: Core,
    model: usize,
    hands: Vec<Result<Arc<NativeEffect>, String>>,
}

pub(in crate::bestiary_view) struct LoadedSkulls {
    pub models: ModelInstances,
    variants: Vec<Original>,
    catalogue: Arc<Catalogue>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::bestiary_view) struct SkullSelection {
    pub cycle: u64,
    pub variant: usize,
    pub local_s: f64,
}

fn select_cast(cast: &SkullCast, pinned: Option<usize>, cycle: u64, local_s: f64) -> SkullSelection {
    SkullSelection { cycle, variant: pinned.unwrap_or_else(|| (cycle % cast.variants.len() as u64) as usize), local_s }
}

impl LoadedSkulls {
    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &SkullCast) -> Result<Self, String> {
        let source_root = repo.join(".local/extracted");
        let direct = d2r_render::prepared::packaging::direct::bestiary_direct_pvm_on();
        let direct_session = if direct {
            Some(
                d2r_render::prepared::packaging::direct::DirectSession::shared(&source_root)
                    .map_err(|e| e.0)?,
            )
        } else {
            None
        };
        let prepared = if direct {
            None
        } else {
            Some(
                prepared::get(SKULLS)
                    .cloned()
                    .map(Ok)
                    .unwrap_or_else(|| {
                        let cache = prepared::Cache::open(&prepared::default_dir(), prepared::mode())?;
                        let source = prepared::source_or(vec![source_root.clone()]);
                        cache.ensure(&Skulls, source.as_ref())
                    })
                    .map_err(|e| e.to_string())?,
            )
        };
        let mut source = ExtractedFolder::new(&source_root).map_err(|e| e.to_string())?;
        let mut model_paths = Vec::new();
        let mut effects = BTreeMap::new();
        let mut variants = Vec::new();
        let mut hand_programs = BTreeMap::new();
        let direct_specs = if direct {
            d2r_render::prepared::skull::specs()
        } else {
            Vec::new()
        };
        let direct_opts = d2r_render::prepared::skull::options();
        for var in &cast.variants {
            let effect = if let Some(session) = &direct_session {
                let spec = direct_specs
                    .iter()
                    .find(|s| s.source.eq_ignore_ascii_case(&var.program))
                    .ok_or_else(|| format!("{}: no original skull renderer spec", var.program))?;
                d2r_render::prepared::packaging::direct::bind_direct_effect_in(
                    session,
                    spec,
                    &direct_opts,
                    None,
                    "bestiary-skulls",
                )
                .map_err(|e| e.0)?
            } else {
                let prepared = prepared.as_ref().unwrap();
                let (_, _, bundle) = SKULL_BUNDLES.iter().find(|(_, program, _)| program.eq_ignore_ascii_case(&var.program))
                    .ok_or_else(|| format!("{}: no original skull renderer packet", var.program))?;
                let bundle = prepared.dir.join("bundles").join(bundle.rsplit('/').next().unwrap());
                // ParticleEffect's generic read of this freshly prepared packet leaves the installed palette
                // intact. The pickup skull's optional orb recolour belongs to gameplay's orb adapter.
                ParticleEffect::load(&var.program, &bundle, &prepared.dir).map_err(|e| e.to_string())?
            };
            let live = LiveSkull::load(&source_root, effect.clone()).map_err(|e| e.to_string())?;
            let core = Core::find(&live.effect.program).map_err(|e| e.to_string())?;
            let (_, model_path, _) = SKULL_CORES.iter().find(|(program, _, _)| program.eq_ignore_ascii_case(&var.program))
                .ok_or_else(|| format!("{}: no original Standard skull core", var.program))?;
            let model = model_paths.iter().position(|p| p == model_path).unwrap_or_else(|| {
                model_paths.push(*model_path);
                model_paths.len() - 1
            });
            let hands = var.hands.iter().map(|hand| {
                let effect = hand_programs.entry(hand.program.clone()).or_insert_with(|| hands::load(repo, &hand.program));
                if let Ok(effect) = effect {
                    effects.insert(hand.program.clone(), effect.effect.clone());
                }
                effect.clone()
            }).collect();
            variants.push(Original { live, core, model, hands });
            effects.insert(var.program.clone(), effect);
        }
        let models = ModelInstances::load(&mut source, &model_paths).map_err(|e| e.to_string())?;
        Ok(Self { models, variants, catalogue: Arc::new(Catalogue { effects }) })
    }

    /// Prefer an installed element whose original hands and projectile both prepared successfully.
    /// Explicit variant picks still retain their source element and its individual support status.
    pub(in crate::bestiary_view) fn default_variant(&self) -> usize {
        self.variants.iter().position(|variant| !variant.hands.is_empty() && variant.hands.iter().all(Result::is_ok)).unwrap_or(0)
    }

    #[cfg(test)]
    pub(in crate::bestiary_view) fn verify_flight(&self, index: usize, variant: &SkullVariant, flight: &SkullFlight) -> Result<(), String> {
        let source = &self.variants[index];
        let mut inst = source.live.start(None).map_err(|e| e.to_string())?;
        let sample_s = flight.contact.time_s() * 0.75;
        let basis = flight_basis(variant, flight, sample_s);
        advance_flight(&mut inst, flight, sample_s)?;
        let row = source.core.row(&inst);
        let xform = Mat4::from_cols_array(&basis);
        let world = xform.transform_point3(Vec3::Z * flight_distance(flight, flight_tick_s(sample_s)));
        let expected = Vec3::from_array(flight.emitter_at(variant, sample_s));
        assert!(world.distance(expected) < 0.001, "world={world:?} expected={expected:?}");
        assert!(row.enabled, "{} Standard core not live at {sample_s:.3} s", variant.entity);
        assert!(source.live.effect.frames(&inst).map_err(|e| e.to_string())?.iter().any(enabled));
        Ok(())
    }

    pub(in crate::bestiary_view) fn bind(&self, device: &wgpu::Device, queue: &wgpu::Queue, repo: &Path, depth: &wgpu::TextureView, projection: &M4, extent: [u32; 2]) -> Result<SkullGpu, String> {
        let gpu = MapParticlesGpu::prepare_preview(device, queue, repo, &self.catalogue, depth, projection, extent).map_err(|e| e.to_string())?;
        let stream = ParticleStreamer::new(self.catalogue.clone(), BTreeMap::new()).map_err(|e| e.to_string())?;
        Ok(SkullGpu { gpu, stream, instance: None, extent, lit_donor: None })
    }
}

struct Active {
    serial: u64,
    cycle: u64,
    variant: usize,
    inst: EffectInstance,
    records: Vec<(usize, d2r_render::map_particles::ParticleFrame)>,
}

pub(in crate::bestiary_view) struct SkullGpu {
    gpu: MapParticlesGpu,
    stream: ParticleStreamer,
    instance: Option<Active>,
    pub extent: [u32; 2],
    lit_donor: Option<String>,
}

pub(in crate::bestiary_view) struct SkullDraw {
    pub core: Option<(usize, M4)>,
    pub particles: ParticleGpuStats,
}

pub(in crate::bestiary_view) enum SkullCue<'a> {
    Launch { cycle: u64, name: &'a str, at: [f32; 3] },
    Follow { cycle: u64, at: [f32; 3] },
    ReceiverHit(f64),
    Contact { cycle: u64, hit_sound: Option<&'a str>, at: [f32; 3], receiver_hit: Option<f64> },
}

/// Selection-local visual and trajectory state. Drop it on activity changes or stage exit.
pub(in crate::bestiary_view) struct SkullPreview {
    pub(in crate::bestiary_view) repeat: super::super::cast_repeat::CastRepeat,
    playback: SkullPlayback,
    gpu: SkullGpu,
    pinned: Option<usize>,
    hand_cycle: Option<u64>,
    hands: Option<Vec<hands::ActiveHand>>,
}

/// Private target and camera for this frame; the host supplies the actor/stage depth already
/// resolved into the same preview extent. The skull's own qualified shaders use no lit rows.
pub(in crate::bestiary_view) struct PreviewFrame<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub authored: &'a d2r_render::standard_rock_component::AuthoredFrame,
    pub hdr: &'a wgpu::Texture,
    pub hdr_view: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub lighting: Option<PreviewLighting<'a>>,
    pub target: Option<super::PreviewTarget>,
    pub ground_aim: [f32; 3],
}

impl PreviewFrame<'_> {
    pub(in crate::bestiary_view) fn cast_target(&self) -> super::PreviewTarget {
        self.target.unwrap_or_else(|| super::PreviewTarget::ground(self.ground_aim))
    }
}

pub(in crate::bestiary_view) struct PreviewLighting<'a> {
    pub donor: &'a str,
    pub images: &'a [(String, wgpu::TextureView); 2],
    pub bank: &'a [u8],
    pub lights: &'a d2r_render::map_lights::LightGrid,
}

impl SkullPreview {
    pub(in crate::bestiary_view) fn new(
        repo: &Path,
        resources: &LoadedSkulls,
        cast: &SkullCast,
        serial: u64,
        pinned: impl Into<Option<usize>>,
        caster: [f32; 2],
        aim: [f32; 2],
        view: &PreviewFrame<'_>,
    ) -> Result<Self, String> {
        let pinned = pinned.into();
        let data = cast.variants.get(pinned.unwrap_or(0)).ok_or("skull preview variant out of bounds")?;
        let playback = SkullPlayback::new(serial, caster, aim, &data.row)?;
        let gpu = resources.bind(view.device, view.queue, repo, view.depth, &view.authored.projection, [view.authored.width, view.authored.height])?;
        Ok(Self { repeat: Default::default(), playback, gpu, pinned, hand_cycle: None, hands: None })
    }

    pub(in crate::bestiary_view) fn wall(&self) -> &ShowcaseWall {
        self.playback.wall()
    }

    pub(in crate::bestiary_view) fn matches(&self, serial: u64, extent: [u32; 2], pinned: impl Into<Option<usize>>) -> bool {
        self.playback.serial() == serial && self.has_extent(extent) && self.pinned == pinned.into()
    }

    pub(in crate::bestiary_view) fn has_extent(&self, extent: [u32; 2]) -> bool {
        self.gpu.extent == extent
    }

    /// Reuse immutable pipelines and record resources when the variant/selection changes on the
    /// same loaded actor and extent. The retiring selection's live instances are dropped here.
    pub(in crate::bestiary_view) fn reselect(
        &mut self,
        cast: &SkullCast,
        serial: u64,
        pinned: impl Into<Option<usize>>,
        caster: [f32; 2],
        aim: [f32; 2],
    ) -> Result<(), String> {
        let pinned = pinned.into();
        let data = cast.variants.get(pinned.unwrap_or(0)).ok_or("skull preview variant out of bounds")?;
        let playback = SkullPlayback::new(serial, caster, aim, &data.row)?;
        self.repeat = Default::default();
        self.playback = playback;
        self.pinned = pinned;
        self.hand_cycle = None;
        self.hands = None;
        self.gpu.instance = None;
        self.gpu.stream.instances.clear();
        Ok(())
    }

    /// Stage the Standard core before the host flushes its bank ring. Draw particle records after
    /// the host has drawn the original model, receiver and depth into the preview targets.
    pub(in crate::bestiary_view) fn stage(
        &mut self,
        resources: &LoadedSkulls,
        cast: &SkullCast,
        actor: &ActorSet,
        actor_world: &M4,
        bones: &[[f32; 16]],
        elapsed_s: f64,
        view: &PreviewFrame<'_>,
        mut sound: impl FnMut(SkullCue<'_>),
    ) -> Result<SkullDraw, String> {
        let serial = self.playback.serial();
        let clip_s = actor.duration(&cast.clip).map_err(|e| e.to_string())?;
        let (cycle, start) = self.repeat.begin(elapsed_s, clip_s);
        let selection = select_cast(cast, self.pinned, cycle, elapsed_s - start);
        let variant = &cast.variants[selection.variant];
        if self.hand_cycle != Some(selection.cycle) {
            self.hand_cycle = Some(selection.cycle);
            self.hands = None;
            self.gpu.stream.instances.remove(&1);
            self.gpu.stream.instances.remove(&2);
        }
        let frame = self.playback.update_cycle((selection.cycle, selection.local_s), cast.release.time, &variant.row, || {
            let spawn = release_at(&cast.clip, &cast.release, actor, actor_world)?;
            let aim = PreviewAim::from_actor_world(actor_world, super::super::DEFAULT_TARGET_HD)?
                .with_receiver(view.target)?;
            Ok((spawn, Some(aim)))
        })?;
        if frame.started && let Some(flight) = frame.flight {
            let from = flight.emitter_at(variant, 0.0);
            println!("906 bestiary skull serial={serial} cycle={} {} {} {} release={} source={} origin={from:?} root={:?} direction={:?} track={:?} entity_offset={:?}", frame.cycle, variant.part, variant.row.id, variant.program, cast.release.time, cast.release_source, flight.start(), flight.heading(), variant.track_transition, variant.offset);
            if !variant.row.travel_sound.is_empty() {
                sound(SkullCue::Launch { cycle: frame.cycle, name: &variant.row.travel_sound, at: from });
            }
        }
        if let Some(flight) = frame.flight.filter(|_| frame.position.is_some()) {
            sound(SkullCue::Follow { cycle: frame.cycle, at: flight.emitter_at(variant, frame.age_s) });
        }
        if frame.ended && let Some(flight) = frame.end {
            println!("906 bestiary skull serial={serial} cycle={} contact tick={} reason={:?} at={:?} sound={:?}", frame.cycle, flight.contact.tick, flight.contact.end, flight.impact, flight.hit.hit_sound);
            sound(SkullCue::Contact { cycle: frame.cycle, hit_sound: flight.hit.hit_sound.as_deref(),
                at: flight.emitter_at(variant, flight.contact.time_s()), receiver_hit: frame.receiver_contact_time(elapsed_s) });
        }
        let stage_hands = self.hands.get_or_insert_with(|| {
            resources.variants[selection.variant].hands.iter().zip(&variant.hands).filter_map(|(program, hand)| {
                match program.as_ref().map_err(Clone::clone).and_then(|program| hands::ActiveHand::new(program.clone(), hand, actor)) {
                    Ok(active) => Some(active),
                    Err(reason) => {
                        println!("906 bestiary hand {:?} withheld: {reason}", hand.bone);
                        None
                    }
                }
            }).collect()
        });
        let mut hand_draws = Vec::new();
        if !stage_hands.is_empty() && self.gpu.light(view)? {
            for (index, hand) in stage_hands.iter_mut().enumerate() {
                // A preview stream has one missile and two independent hand instances.
                let instance = (index + 1) as u64;
                hand.update(selection.local_s, actor_world, bones, &view.authored.view, instance, &mut self.gpu.stream, &mut hand_draws)?;
            }
        }
        let drawn = self.gpu.stage(view, resources, (selection.variant, variant), serial, &frame, hand_draws)?;
        if frame.end.is_some() && self.gpu.instance.as_ref().is_none_or(|active| {
            active.inst.stopped_and_drained()
        }) { self.repeat.finish(elapsed_s); }
        Ok(drawn)
    }

    pub(in crate::bestiary_view) fn encode(&self, enc: &mut wgpu::CommandEncoder, view: &PreviewFrame<'_>, draw: &mut SkullDraw) -> Result<(), String> {
        self.gpu.encode(enc, view, &mut draw.particles)
    }

    pub(in crate::bestiary_view) fn transmission(&self) -> Option<wgpu::TextureView> {
        self.gpu.gpu.preview_transmission()
    }
}

impl SkullGpu {
    fn light(&mut self, view: &PreviewFrame<'_>) -> Result<bool, String> {
        if !self.gpu.lit() {
            return Ok(true);
        }
        let Some(input) = &view.lighting else { return Ok(false) };
        if self.lit_donor.as_deref() != Some(input.donor) {
            let [first, second] = (*input.images).clone();
            self.gpu.set_lit_images(first, second).map_err(|e| e.to_string())?;
            self.lit_donor = Some(input.donor.into());
        }
        self.gpu.set_environment(view.queue, input.bank, input.lights).map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub(in crate::bestiary_view) fn stage(
        &mut self,
        view: &PreviewFrame<'_>,
        loaded: &LoadedSkulls,
        variant: (usize, &SkullVariant),
        serial: u64,
        frame: &SkullFrame<'_>,
        mut draws: Vec<ParticleDraw>,
    ) -> Result<SkullDraw, String> {
        let (index, variant) = variant;
        let source = loaded.variants.get(index).ok_or("skull draw variant out of bounds")?;
        if self.instance.as_ref().is_some_and(|a| a.serial != serial || a.cycle != frame.cycle || a.variant != index) {
            self.instance = None;
            self.stream.instances.remove(&0);
        }
        if variant.hard_kill && frame.end.is_some() {
            self.instance = None;
            self.stream.instances.remove(&0);
        }
        if frame.position.is_some() && self.instance.is_none() {
            let inst = source.live.start(None).map_err(|e| e.to_string())?;
            self.instance = Some(Active { serial, cycle: frame.cycle, variant: index, inst, records: Vec::new() });
        }
        let core = match self.instance.as_mut().zip(frame.flight) {
            Some((a, flight)) => {
                let basis = flight_basis(variant, flight, frame.age_s);
                a.inst.set_view(ViewInput { view: mat(&basis, &view.authored.view) });
                let before = a.inst.frame;
                advance_flight(&mut a.inst, flight, frame.age_s)?;
                if before != a.inst.frame {
                    a.records = source.live.effect.frames_indexed(&a.inst).map_err(|e| e.to_string())?;
                }
                let row = source.core.row(&a.inst);
                let core = (row.enabled && frame.position.is_some()).then(|| {
                    let rotation = Mat4::from_quat(Quat::from_array(row.rot)).to_cols_array();
                    let local = mat(&mat(&scale(row.scale), &rotation), &translate(row.pos));
                    (source.model, mat(&local, &basis))
                });
                self.stream.instances.insert(0, ParticleInstance {
                    serial: 0, window: (0, 0), key: variant.program.clone(), world: basis,
                    spawned: 0.0, entity_id: serial, source: variant.entity.clone(), owner: None, world_bounds: [0.; 6],
                });
                draws.extend(a.records.iter().filter(|(_, frame)| enabled(frame))
                    .map(|&(record, ref data)| ParticleDraw { instance: 0, record, frame: a.inst.frame as usize, data: Some(data.clone()) }));
                core
            }
            None => None,
        };
        let particles = self.gpu.update(view.device, view.queue, &self.stream, &draws, &view.authored.view, &view.authored.projection).map_err(|e| e.to_string())?;
        drop(self.gpu.take_released());
        Ok(SkullDraw { core, particles })
    }

    pub(in crate::bestiary_view) fn encode(&self, enc: &mut wgpu::CommandEncoder, view: &PreviewFrame<'_>, stats: &mut ParticleGpuStats) -> Result<(), String> {
        self.gpu.encode(enc, view.hdr, view.hdr_view, view.depth, None, stats).map_err(|e| e.to_string())
    }
}

fn flight_basis(variant: &SkullVariant, flight: &SkullFlight, age_s: f64) -> M4 {
    // The existing skull renderer places the original +Z capture space at the flight head.
    // Preserve the installed release tracking in the displayed head, outside the native VM's
    // restricted owner orientation and forward axis.
    let heading = Quat::from_array(heading_quat(flight.heading()));
    let origin = Vec3::from_array(flight.emitter_at(variant, age_s));
    let simulated_head = heading * (Vec3::Z * flight_distance(flight, flight_tick_s(age_s)));
    Mat4::from_rotation_translation(heading, origin - simulated_head).to_cols_array()
}

fn advance_flight(inst: &mut EffectInstance, flight: &SkullFlight, age_s: f64) -> Result<(), String> {
    // The selector-0 source profile accepts identity rotation and the reference +Z path.
    // Read exact distances from the live collision step, including positions beside the wall.
    let due = (age_s.max(0.0) * 60.0).floor() as u64 + 1;
    while inst.frame < due {
        let t = inst.frame as f64 / 60.0;
        if flight.position(t).is_none() && !inst.is_stopped() {
            inst.stop_effect();
        }
        let here = flight_distance(flight, t);
        let next = flight_distance(flight, t + 1.0 / 60.0);
        inst.set_owner_velocity([0.0, 0.0, (next - here) * 60.0]);
        inst.set_owner_pose([0.0, 0.0, here], Quat::IDENTITY.to_array());
        inst.tick_frame(1.0 / 60.0).map_err(|e| e.0)?;
    }
    Ok(())
}

fn flight_tick_s(age_s: f64) -> f64 {
    (age_s.max(0.0) * 60.0).floor() / 60.0
}

fn flight_distance(flight: &SkullFlight, seconds: f64) -> f32 {
    let [x, _, z] = flight.position(seconds).unwrap_or(flight.impact);
    let [x0, _, z0] = flight.start();
    (x - x0).hypot(z - z0)
}

pub(in crate::bestiary_view) fn release_at(clip: &str, release: &Release, actor: &ActorSet, actor_world: &M4) -> Result<SkullSpawn, String> {
    let origin = [actor_world[12], actor_world[13], actor_world[14]];
    if release.bone.is_empty() {
        return Ok(SkullSpawn { origin, release: None });
    }
    let index = actor.bone_index(&release.bone).ok_or_else(|| format!("missile release bone {:?} unavailable", release.bone))?;
    let sampled = actor.pose_matrices(clip, release.time).map_err(|e| e.to_string())?;
    let local = sampled.world.get(index).ok_or("missile release bone absent from sampled pose")?;
    let emitter = mat(&mat(&translate(release.offset), &local), actor_world);
    Ok(SkullSpawn { origin, release: Some([emitter[12], emitter[13], emitter[14]]) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bestiary_view::{load_preview_actor, skills::{self, DEFAULT_TARGET_HD}};

    #[test]
    #[ignore = "requires original installed Bestiary actors, clips and projectile tables"]
    fn installed_bestiary_forward_matches_actual_trajectory_and_native_run_axis() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        let rotate = |world: &M4, yaw| mat(world, &Mat4::from_rotation_y(yaw).to_cols_array());
        let dot = |a: [f32; 2], b: [f32; 2]| a[0] * b[0] + a[1] * b[1];

        for (monster, run_clip) in [("bloodraven", "run"), ("doomknight2", "walk"), ("doomknight3", "walk"),
            ("succubus1", "walk"), ("succubuswitch1", "walk"), ("fallenshaman1", "walk"), ("summoner", "walk"), ("diablo", "run")]
        {
            let loaded = load_preview_actor(repo, monster, None, None, &wgpu::Limits::default()).unwrap();
            let world = &loaded.world0;
            let original = PreviewAim::actor_forward(world).unwrap();
            assert!(dot(original, [0.5, -0.8660254]) > 0.999999, "{monster}: {original:?}");
            let pose_axis = d2r_render::map_actor::model_forward(&loaded.set, run_clip);
            println!("BE5 installed source-facing {monster} root={:?} reference_pose={pose_axis:?} drawn={original:?}", loaded.set.root_rotation);

            let (row, reach) = match monster {
                "bloodraven" => (skills::arrow::ArrowCast::load(repo, &read, monster, skills::arrow::QUICK_STRIKE, &loaded.entity_path, &loaded.set).unwrap().row, DEFAULT_TARGET_HD),
                "doomknight2" | "doomknight3" => {
                    let mut cast = SkullCast::load(&read, monster, &loaded.entity_path).unwrap();
                    for yaw in [0.0, 0.73, -1.23, std::f32::consts::PI] {
                        let world = rotate(world, yaw);
                        let aim = PreviewAim::from_actor_world(&world, DEFAULT_TARGET_HD).unwrap();
                        let spawn = release_at(&cast.clip, &cast.release, &loaded.set, &world).unwrap();
                        let release = spawn.release.unwrap();
                        for variant in &cast.variants {
                            let mut playback = SkullPlayback::new(1, aim.center, aim.target, &variant.row).unwrap();
                            let frame = playback.update_with_aim(f64::from(cast.release.time), cast.release.time,
                                loaded.set.duration(&cast.clip).unwrap(), &variant.row, || Ok((spawn, aim))).unwrap();
                            let flight = frame.flight.unwrap();
                            let start = flight.emitter_at(variant, 0.0);
                            let y = flight.emitter_at(variant, 0.5)[1];
                            assert!(start.into_iter().zip(release).all(|(a, b)| (a - b).abs() < 0.0001));
                            assert!((y - (spawn.origin[1] + variant.offset[1])).abs() < 0.0001);
                        }
                    }
                    assert_eq!(cast.variants.len(), 4);
                    for cycle in 0..9 {
                        let sample = select_cast(&cast, None, cycle, 0.01);
                        assert_eq!((sample.cycle, sample.variant), (cycle, (cycle % 4) as usize));
                        assert_eq!(select_cast(&cast, Some(2), cycle, 0.01).variant, 2);
                        assert_eq!(cast.variants[sample.variant].row.id, 323 + sample.variant as i32);
                    }
                    (cast.variants.remove(0).row, DEFAULT_TARGET_HD)
                }
                "succubus1" | "succubuswitch1" =>
                    (skills::succubus::ProjectileCast::load(&read, monster, 345, &loaded.entity_path, &loaded.set).unwrap().row().clone(), DEFAULT_TARGET_HD),
                "fallenshaman1" => {
                    let cast = skills::shaman::ShamanCast::load(&read, monster, 160, &loaded.entity_path, &loaded.set).unwrap();
                    (cast.row, cast.target_hd)
                }
                "summoner" => (skills::glacial::GlacialCast::load(&read, monster, 55, &loaded.entity_path, &loaded.set).unwrap().row, DEFAULT_TARGET_HD),
                "diablo" => {
                    let run = skills::DiabRun::load(&read, monster, &loaded.set).unwrap();
                    let distance = 240.0;
                    for yaw in [0.0, 0.73, -1.23, std::f32::consts::PI] {
                        let forward = PreviewAim::actor_forward(&rotate(world, yaw)).unwrap();
                        let sample = run.sample(run.cycle_s(distance) - 0.001, distance);
                        let displacement = sample.displacement_hd(forward, distance).map(|x| x as f32);
                        assert!((dot(displacement, forward) - distance).abs() < 0.001);
                        assert!((displacement[0] * forward[1] - displacement[1] * forward[0]).abs() < 0.001);
                    }
                    continue;
                }
                _ => unreachable!(),
            };
            for yaw in [0.0, 0.73, -1.23, std::f32::consts::PI] {
                let world = rotate(world, yaw);
                let aim = PreviewAim::from_actor_world(&world, reach).unwrap();
                let origin = [world[12], world[13], world[14]];
                let flight = SkullFlight::trace_aim(&row, origin, aim).unwrap();
                let a = flight.position(0.0).unwrap();
                let b = flight.position(flight.contact.time_s() * 0.75).unwrap();
                let traveled = [b[0] - a[0], b[2] - a[2]];
                assert!(dot(traveled, aim.forward) > 10.0, "{monster} {yaw}: {traveled:?}");
                assert!((traveled[0] * aim.forward[1] - traveled[1] * aim.forward[0]).abs() < 0.03);
                assert_eq!(flight.contact.end.kind(), d2r_game::missile_collision::EndKind::Barrier);
            }
        }
    }

    #[test]
    #[ignore = "retains installed Knight hand source execution and actual mounted View inputs"]
    fn installed_bestiary_knight_mounted_hand_dependency_probe() {
        use d2r_particles::pvm::{EffectProgram, InstanceConfig};

        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let mut output = std::env::var_os("D2R_BESTIARY_KNIGHT_MOUNT_TRACE")
            .map(|path| std::io::BufWriter::new(std::fs::File::create(path).unwrap()));
        let mut errors = Vec::new();

        for monster in ["doomknight2", "doomknight3"] {
            let loaded = load_preview_actor(Path::new(&repo), monster, None, None, &wgpu::Limits::default()).unwrap();
            let cast = SkullCast::load(&read, monster, &loaded.entity_path).unwrap();
            let clip_duration = loaded.set.duration(&cast.clip).unwrap();
            for variant in &cast.variants {
                for hand in &variant.hands {
                    let source = Arc::new(EffectProgram::bind(&read(&hand.program).unwrap()).unwrap());
                    let cfg = InstanceConfig::default();
                    let explicit_scene_view = !source.reference_stubs.is_empty();
                    let mut inst = if explicit_scene_view {
                        EffectInstance::new_with_source_scene_view(source.clone(), cfg).unwrap()
                    } else {
                        EffectInstance::new(source.clone(), cfg).unwrap()
                    };
                    let mut peaks = vec![0; source.layers.len()];
                    let joint = loaded.set.bone_index(&hand.bone).unwrap();
                    for tick in 0..90 {
                        let seconds = (tick as f32 / 60.0).min(clip_duration - 0.0001);
                        let posed = loaded.set.pose_matrices(&cast.clip, seconds).unwrap();
                        let mount = mat(&posed.world[joint], &loaded.world0);
                        let eye = Vec3::new(16.0, 24.0, -30.0);
                        let view = Mat4::look_at_rh(eye, Vec3::new(0.0, 6.0, 0.0), Vec3::Y).to_cols_array();
                        let local_view = mat(&mount, &view);
                        if let Some(output) = &mut output {
                            serde_json::to_writer(&mut *output, &serde_json::json!({
                                "monster": monster, "part": variant.part, "joint": hand.bone, "tick": tick,
                                "seconds": seconds, "mount": mount, "view": view, "mountedView": local_view
                            })).unwrap();
                            std::io::Write::write_all(output, b"\n").unwrap();
                        }
                        let input = ViewInput { view: local_view };
                        let result = if explicit_scene_view {
                            inst.tick_with_source_scene_view(1.0 / 60.0, input)
                        } else {
                            inst.set_view(input);
                            inst.tick_frame(1.0 / 60.0)
                        };
                        if let Err(err) = result {
                            errors.push((monster, variant.part.clone(), hand.bone.clone(), tick, err.0));
                            break;
                        }
                        for (layer, peak) in peaks.iter_mut().enumerate() {
                            *peak = (*peak).max(inst.alive(layer));
                        }
                    }
                    println!("BE5 mounted hand {monster} element={} joint={} source={} frame={} peaks={peaks:?}",
                        variant.part, hand.bone, hand.program, inst.frame);
                    let packed = hands::load(Path::new(&repo), &hand.program)
                        .unwrap_or_else(|error| panic!("{}: {error}", hand.program));
                    let frames = packed.frames(&inst).unwrap();
                    let active = frames.iter().filter(|sample| enabled(sample)).count();
                    assert!(active > 0, "{} emitted no live renderer records", hand.program);
                    if variant.part == "fir" {
                        assert!(frames.iter().zip(&packed.configs)
                            .any(|(sample, config)| config.layer == 16 && enabled(sample)),
                            "{} emitted no live FastLit fire billboard", hand.program);
                    }
                    let layers: Vec<_> = packed.configs.iter().map(|record| record.layer).collect();
                    println!("BE5 mounted hand packed {monster} variant={} joint={} active={active} records={} layers={layers:?}",
                        variant.part, hand.bone, frames.len());
                }
            }
        }
        println!("BE5 exact mounted-View refusals: {errors:#?}");
        assert!(errors.is_empty());
    }
}
