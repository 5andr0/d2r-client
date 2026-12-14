//! Original map-placed particles owned by one cached cinematic act.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Instant,
};

use glam::{Mat4, Vec3};
use d2r_assets::prepared::{self, Inputs, Outputs, Preparer};
use d2r_map::map_vfx::{VfxPlacement, WindowKey};
use d2r_particles::pvm::{InstanceConfig, SeedPolicy};
use d2r_render::{
    map_lights::{LightGrid, MapLightSources, WorldPointLight},
    map_particle_lights::{LightRenderer, admit, light_renderers, light_samples},
    map_particles::{
        Catalogue, ParticleDraw, ParticleEffect, ParticleFrameStats, ObjectEffect, ParticleOwner, ParticleStreamer,
        particle_gpu::{MapParticlesGpu, PreviewSources},
        live_particles::ACT2_GUSTS,
        native_particles::{NativeConfig, NativeEffect},
    },
    prepared::packaging::{self, ACT1_MOTES, PackOptions, EffectSpec},
    standard_rock_component::AuthoredFrame,
};

use super::source::Light;

// This is a packaging horizon for sizing draw records, not an effect lifetime.
const SIZING_FRAMES: usize = 600;
const ACT1_LEAVES: &str = "data/hd/vfx/particles/env/ui/fx_uifrontendact1_leaves_30x30.particles";

struct Package<'a> {
    program: &'a str,
    eye: [f32; 3],
}

impl Preparer for Package<'_> {
    fn kind(&self) -> String {
        // The prepared cache's in-memory admission is keyed by kind.
        let digest = prepared::sha256_hex(self.program.as_bytes());
        format!("bestiary-cinematic-ambient-{}", &digest[..16])
    }
    fn version(&self) -> u32 {
        // +1 shape_frame: Shape samples in the graph's Y-up frame change the sizing capture (campfire, motes,
        // haze, gnats); every ambient package is bumped.
        if matches!(self.program, ACT1_LEAVES | ACT1_MOTES | ACT2_GUSTS) { 4 } else { 3 }
    }
    fn label(&self) -> String {
        format!("cinematic ambient {}", self.program)
    }
    fn params(&self) -> Vec<u8> {
        let mut params = serde_json::to_vec(&(self.program, self.eye, SIZING_FRAMES))
            .expect("ambient package parameters");
        // shape_frame: the version above is this frame's generation; the former frame keeps its own key.
        params.extend_from_slice(d2r_particles::pvm::bind::shape_frame_tag().as_bytes());
        params.extend_from_slice(d2r_render::prepared::packaging::pack_rev_tag().as_bytes()); // Native vector field / soft ribbon pair (empty when both are off)
        params
    }
    fn prepare(&self, input: &Inputs, out: &mut Outputs) -> d2r_assets::Result<()> {
        let session = packaging::Session::new(input, "cinematic-ambient")?;
        let spec = EffectSpec {
            key: "original".into(),
            source: self.program.into(),
            frames: SIZING_FRAMES,
            sim: InstanceConfig {
                camera_position: self.eye,
                seed: SeedPolicy::Native { root_word: 0 },
                ..Default::default()
            },
            soft_ps: true,
            atlas_screen_aligned: true,
            lit: true,
            withhold_capsule_quads: false,
        };
        let options = PackOptions {
            axial_quads: true,
            painted_meshes: true,
            soft_all_records: true,
            default_mesh_adapter: true,
            cinematic_fastlit_billboards: true,
            ..Default::default()
        };
        if packaging::pack_with(&session, &spec, &options, out)? == 0 {
            return Err(d2r_assets::Error("no original draw records".into()));
        }
        session.write_textures(out)
    }
}

fn placements(act: u8, emitters: &[Light]) -> Vec<VfxPlacement> {
    emitters
        .iter()
        .enumerate()
        .filter_map(|(id, emitter)| {
            let filename = emitter.fields["filename"].as_str()?;
            Some(VfxPlacement {
                // One independent resident set owns all emitters of this act.
                window: (0, 0),
                id: id as u64,
                entity: emitter.entity.clone(),
                source: format!("frontendact2/act{act}"),
                filename: filename.to_owned(),
                hard_kill_on_destroy: emitter.fields["hardKillOnDestroy"]
                    .as_bool()
                    .unwrap_or(false),
                world: emitter
                    .placement
                    .to_cols_array_2d()
                    .map(|row| row.map(f64::from)),
            })
        })
        .collect()
}

const ACT2_HAZE: &str = "data/hd/vfx/particles/env/ui/fx_uifrontendact2_haze_10x10.particles";
const ACT1_CAMPFIRE: &str = "data/hd/vfx/particles/env/ui/vfx_character_select_act1_fire.particles";
const ACT2_TORCH: &str = "data/hd/vfx/particles/objects/braziers/sewer_torch/vfx_sewertorch_neutral.particles";

/// Haze births use the emitter's axes, then the live program integrates drift
/// in scene axes. Submit the source rotation to the VM while keeping the
/// translation in the draw transform, as for the existing placed owner path.
fn haze_owners(act: u8, placements: Vec<VfxPlacement>) -> (Vec<VfxPlacement>, Vec<ObjectEffect>) {
    if act != 2 {
        return (placements, Vec::new());
    }
    let mut regular = Vec::new();
    let mut owners = Vec::new();
    for mut placement in placements {
        if placement.effect_key() != ACT2_HAZE {
            regular.push(placement);
            continue;
        }
        let mount = Mat4::from_cols_array_2d(&placement.world.map(|row| row.map(|v| v as f32)));
        let (scale, rotation, _) = mount.to_scale_rotation_translation();
        if !scale.abs_diff_eq(Vec3::ONE, 1e-6) || !rotation.is_finite() {
            // The installed haze placements are rigid. Retain the existing
            // placement route for a different authored scale.
            regular.push(placement);
            continue;
        }
        let translation = placement.world[3];
        placement.world = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            translation,
        ];
        // This original program has no ObjectState input.
        let owner = ParticleOwner { q: rotation.to_array(), state: 0 };
        owners.push(ObjectEffect { placement, owner });
    }
    (regular, owners)
}

struct Loaded {
    first_sample: Option<f32>,
    sources: Arc<PreviewSources>,
    streamer: ParticleStreamer,
    flames: Vec<(String, Vec<LightRenderer>)>,
}

/// Extract dynamic `GeometryLight` flame/torch point lights
/// systemically across ALL 5 character-select acts (Act I campfire, Act II sewer torches,
/// Act III tiki torches, Act V character-create fire). Off (`=0`): Acts I and II only.
fn all_act_flame_lights_on() -> bool {
    std::env::var("D2R_CINEMATIC_ALL_ACT_FLAME_LIGHTS").map_or(true, |v| v.trim() != "0")
}

impl Loaded {
    fn load(
        root: &Path,
        act: u8,
        emitters: &[Light],
        eye: [f32; 3],
        cancelled: &AtomicBool,
    ) -> Result<Self, String> {
        let native = NativeConfig::new(root);
        let direct = d2r_render::prepared::packaging::direct::bestiary_direct_pvm_on();
        let direct_session = if direct {
            Some(
                d2r_render::prepared::packaging::direct::DirectSession::shared(&native.extracted)
                    .map_err(|e| e.0)?,
            )
        } else {
            None
        };
        let cache = if direct {
            None
        } else {
            Some(prepared::Cache::open(&prepared::default_dir(), prepared::mode()).map_err(|e| e.to_string())?)
        };
        let game = if direct {
            None
        } else {
            Some(prepared::source_or(vec![root.join(".local/extracted")]))
        };
        let mut placements = placements(act, emitters);
        placements.retain(|placement| !super::candle::is_source(&placement.filename));
        let mut programs = BTreeMap::new();
        for placement in &placements {
            programs
                .entry(placement.effect_key())
                .or_insert(placement.world);
        }
        let mut effects = BTreeMap::new();
        for (program, world) in programs {
            if cancelled.load(Ordering::Acquire) || d2r_assets::stop::requested() {
                return Err("cinematic ambient load cancelled".into());
            }
            let world = Mat4::from_cols_array_2d(&world.map(|row| row.map(|value| value as f32)));
            let eye = world
                .inverse()
                .transform_point3(Vec3::from_array(eye))
                .to_array();
            let effect = (|| {
                let effect = if let Some(session) = &direct_session {
                    let spec = EffectSpec {
                        key: "original".into(),
                        source: program.clone(),
                        frames: SIZING_FRAMES,
                        sim: InstanceConfig {
                            camera_position: eye,
                            seed: SeedPolicy::Native { root_word: 0 },
                            ..Default::default()
                        },
                        soft_ps: true,
                        atlas_screen_aligned: true,
                        lit: true,
                        withhold_capsule_quads: false,
                    };
                    let options = PackOptions {
                        axial_quads: true,
                        painted_meshes: true,
                        soft_all_records: true,
                        default_mesh_adapter: true,
                        cinematic_fastlit_billboards: true,
                        ..Default::default()
                    };
                    d2r_render::prepared::packaging::direct::bind_direct_effect_in(
                        session,
                        &spec,
                        &options,
                        None,
                        "bestiary-ambient",
                    )
                    .map_err(|e| e.0)?
                } else {
                    let entry = cache
                        .as_ref()
                        .unwrap()
                        .ensure(
                            &Package {
                                program: &program,
                                eye,
                            },
                            game.as_ref().unwrap().as_ref(),
                        )
                        .map_err(|e| e.to_string())?;
                    ParticleEffect::load(&program, &entry.dir.join("bundles/fx-original"), &entry.dir)
                        .map_err(|e| e.to_string())?
                };
                NativeEffect::load(&native.extracted, effect.clone())
                    .map_err(|e| e.to_string())?;
                Ok::<_, String>(effect)
            })();
            match effect {
                Ok(effect) => {
                    println!(
                        "906 cinematic ambient Act {act} packaged {program} records={}",
                        effect.records.len()
                    );
                    effects.insert(program, effect);
                }
                Err(error) => {
                    eprintln!("906 cinematic ambient Act {act} withheld {program}: {error}")
                }
            }
        }
        placements.retain(|placement| effects.contains_key(&placement.effect_key()));
        if effects.is_empty() {
            return Err("no supported installed ambient programs".into());
        }
        let catalogue = Arc::new(Catalogue { effects });
        let sources = Arc::new(
            PreviewSources::prepare(root, catalogue.clone()).map_err(|e| e.to_string())?,
        );
        let (placements, haze) = haze_owners(act, placements);
        if !haze.is_empty() {
            println!("906 cinematic ambient Act {act} bound the authored owner rotation on {} haze placements", haze.len());
        }
        let mut streamer = ParticleStreamer::new(catalogue, BTreeMap::from([((0, 0), placements)]))
            .map_err(|e| e.to_string())?;
        if !haze.is_empty() {
            streamer.add_objects(haze).map_err(|e| e.to_string())?;
        }
        streamer.attach_native(native).map_err(|e| e.to_string())?;
        streamer.sync(
            &BTreeSet::<WindowKey>::from([(0, 0)]),
            0.,
            &mut ParticleFrameStats::default(),
        );
        let flames: Vec<(String, Vec<LightRenderer>)> = if let Some(native) = streamer.native.as_ref() {
            if all_act_flame_lights_on() {
                native
                    .effects
                    .iter()
                    .filter_map(|(key, effect)| match light_renderers(&effect.program, &effect.plans) {
                        Ok(renderers) if !renderers.is_empty() => Some((key.clone(), renderers)),
                        Ok(_) => None,
                        Err(error) => {
                            eprintln!("906 cinematic Act {act} light unavailable for {key}: {error}");
                            None
                        }
                    })
                    .collect()
            } else {
                let program = match act {
                    1 => Some(ACT1_CAMPFIRE),
                    2 => Some(ACT2_TORCH),
                    _ => None,
                };
                program
                    .and_then(|key| {
                        let effect = native.effects.get(key)?;
                        match light_renderers(&effect.program, &effect.plans) {
                            Ok(renderers) if !renderers.is_empty() => Some((key.to_owned(), renderers)),
                            Ok(_) => None,
                            Err(error) => {
                                eprintln!("906 cinematic Act {act} light unavailable for {key}: {error}");
                                None
                            }
                        }
                    })
                    .into_iter()
                    .collect()
            }
        } else {
            Vec::new()
        };
        Ok(Self { first_sample: None, sources, streamer, flames })
    }

    fn select_draws(&mut self, frame: &AuthoredFrame) -> Vec<ParticleDraw> {
        let seconds = super::stage_clock::particle_seconds(&mut self.first_sample, frame.seconds);
        let mut draws = self.streamer.select(
            seconds, &frame.view, &frame.projection, &mut ParticleFrameStats::default(),
        );
        // Cinematic particles draw only from the installed live simulation.
        draws.retain(|draw| draw.data.is_some());
        draws
    }

    fn torch_points(&self) -> Vec<WorldPointLight> {
        let Some(native) = &self.streamer.native else { return Vec::new() };
        if self.flames.is_empty() { return Vec::new(); }
        let mut lights = MapLightSources::default();
        for (key, renderers) in &self.flames {
            let Some(effect) = native.effects.get(key.as_str()) else { continue };
            for instance in self.streamer.instances.values().filter(|instance| instance.key == *key) {
                let Some(sim) = native.sims.get(&instance.serial) else { continue };
                let samples = light_samples(&sim.inst, &effect.plans, renderers, &instance.world);
                admit(&mut lights, &format!("{} {}", instance.key, instance.entity_id), &samples);
            }
        }
        lights.points
    }
}

struct Job {
    cancelled: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<Loaded, String>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

include!("bestiary_ambient_worker.rs");

/// `D2R_CINEMATIC_AMBIENT_GPU_WORKER=0` builds the act's particle programs on
/// the frame thread at the first ready frame, as before (same programs and records).
fn gpu_worker_enabled() -> bool {
    std::env::var("D2R_CINEMATIC_AMBIENT_GPU_WORKER").map_or(true, |v| v.trim() != "0")
}

pub(super) struct Ambient {
    root: PathBuf,
    act: u8,
    job: Option<Job>,
    live: Option<Loaded>,
    gpu: Option<(wgpu::TextureView, MapParticlesGpu)>,
    /// The particle programs, records and targets building over this depth view.
    gpu_job: Option<Staged<wgpu::TextureView, MapParticlesGpu>>,
    /// A failed GPU preparation, reported by the next `encode` as before.
    gpu_failure: Option<String>,
    /// Frames presented while the GPU preparation was pending.
    gpu_wait_frames: u32,
    reported_errors: usize,
    pub(super) capture: super::capture::Ambient,
    first_lit_draw: bool,
    staged_draws: Option<Vec<ParticleDraw>>,
    first_torch_light: bool,
}

impl Ambient {
    pub(super) fn start(root: &Path, act: u8, emitters: Vec<Light>, eye: [f32; 3]) -> Self {
        let mut job = None;
        let required = !emitters.is_empty() && std::env::var("D2R_CINEMATIC_AMBIENT").as_deref() != Ok("0");
        let mut capture = super::capture::Ambient::new(required);
        if required {
            let worker_root = root.to_owned();
            let (send, result) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancelled.clone();
            let custody = super::residency::JobCustody::reserve();
            match std::thread::Builder::new()
                .name(format!("Cinematic Act {act} ambient"))
                .spawn(move || {
                    let _custody = custody;
                    let _ = send.send(Loaded::load(
                        &worker_root,
                        act,
                        &emitters,
                        eye,
                        &worker_cancel,
                    ));
                }) {
                Ok(_) => job = Some(Job { cancelled, result }),
                Err(error) => {
                    eprintln!("906 cinematic ambient Act {act} worker: {error}");
                    capture.fail(error.to_string());
                }
            }
        }
        Self {
            root: root.to_owned(),
            act,
            job,
            live: None,
            gpu: None,
            gpu_job: None,
            gpu_failure: None,
            gpu_wait_frames: 0,
            reported_errors: 0,
            capture,
            first_lit_draw: false,
            staged_draws: None,
            first_torch_light: false,
        }
    }

    /// Take finished worker results without waiting.
    fn poll(&mut self) {
        if let Some(job) = &self.job {
            match job.result.try_recv() {
                Ok(Ok(loaded)) => {
                    println!(
                        "906 cinematic ambient Act {} ready programs={} placements={}",
                        self.act,
                        loaded.sources.catalogue().effects.len(),
                        loaded.streamer.instances.len()
                    );
                    self.live = Some(loaded);
                    self.job = None;
                }
                Ok(Err(error)) => {
                    eprintln!("906 cinematic ambient Act {} unavailable: {error}", self.act);
                    self.capture.fail(error);
                    self.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(error) => {
                    eprintln!("906 cinematic ambient Act {} worker: {error}", self.act);
                    self.capture.fail(error.to_string());
                    self.job = None;
                }
            }
        }
        if let Some((depth, result, built_ms, taken_ms)) = Staged::take_finished(&mut self.gpu_job) {
            match result {
                Ok(gpu) => {
                    println!(
                        "906 cinematic ambient Act {} GPU programs ready off the frame thread: built in {built_ms:.0} ms, taken {taken_ms:.0} ms after the start, {} frames presented meanwhile",
                        self.act, self.gpu_wait_frames
                    );
                    self.gpu = Some((depth, gpu));
                }
                Err(error) => self.gpu_failed(error),
            }
        }
    }

    /// The act's particles can draw (or report their preparation failure) this
    /// frame. Their clock, torch lights and first draw start on the first such frame.
    pub(super) fn ready(&mut self) -> bool {
        self.poll();
        self.live.is_some() && (self.gpu.is_some() || self.gpu_failure.is_some())
    }

    /// Once the CPU programs are ready, build the act's particle programs,
    /// records and targets with the same device and the frame's depth target on
    /// a worker; the frame thread keeps presenting the stage meanwhile.
    pub(super) fn stage_gpu(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        depth: &wgpu::TextureView,
        frame: &AuthoredFrame,
    ) {
        self.poll();
        let Some(live) = &self.live else { return };
        if self.gpu.is_some() || self.gpu_failure.is_some() {
            return;
        }
        if self.gpu_job.is_some() {
            self.gpu_wait_frames += 1;
            return;
        }
        let extent = [frame.width, frame.height];
        let projection = frame.projection;
        let build = || {
            let (device, queue, root) = (device.clone(), queue.clone(), self.root.clone());
            let (sources, depth) = (live.sources.clone(), depth.clone());
            move || {
                MapParticlesGpu::prepare_translated_preview(
                    &device, &queue, &root, &sources, &depth, &projection, extent,
                )
                .map_err(|e| e.to_string())
            }
        };
        if gpu_worker_enabled() {
            let name = format!("Cinematic Act {} ambient GPU", self.act);
            match Staged::start(name, depth.clone(), build()) {
                Ok(job) => {
                    println!(
                        "906 cinematic ambient Act {} GPU programs building off the frame thread extent={extent:?}",
                        self.act
                    );
                    self.gpu_job = Some(job);
                    return;
                }
                Err(error) => eprintln!(
                    "906 cinematic ambient Act {} GPU worker: {error}; building on the frame thread",
                    self.act
                ),
            }
        }
        match build()() {
            Ok(gpu) => self.gpu = Some((depth.clone(), gpu)),
            Err(error) => self.gpu_failed(error),
        }
    }

    fn gpu_failed(&mut self, error: String) {
        self.capture.fail(error.clone());
        self.gpu_failure = Some(error);
    }

    pub(super) fn disable(&mut self, error: &str) {
        self.capture.fail(error.to_owned());
        eprintln!(
            "906 cinematic ambient Act {} withheld after render error: {error}",
            self.act
        );
        self.live = None;
        self.gpu = None;
        self.gpu_job = None;
        self.gpu_failure = None;
        self.staged_draws = None;
    }

    /// Advance the actual flame instances before shading the environment, then
    /// reuse the same draws in the foreground pass.
    pub(super) fn stage_torch_lights(&mut self, frame: &AuthoredFrame) -> Vec<WorldPointLight> {
        if !self.ready() || self.gpu.is_none() {
            return Vec::new();
        }
        let Some(live) = &mut self.live else { return Vec::new() };
        if live.flames.is_empty() {
            return Vec::new();
        }
        self.staged_draws = Some(live.select_draws(frame));
        let points = live.torch_points();
        if !self.first_torch_light && !points.is_empty() {
            println!("906 cinematic Act {} drew {} original torch lights", self.act, points.len());
            self.first_torch_light = true;
        }
        points
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        hdr: &wgpu::Texture,
        colour: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        frame: &AuthoredFrame,
        bank: &[u8],
        images: [(String, wgpu::TextureView); 2],
        lights: &LightGrid,
        exposure: f32,
    ) -> Result<(), String> {
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        if let Some(error) = self.gpu_failure.take() {
            return Err(error);
        }
        let err = |e: d2r_render::Error| e.to_string();
        let extent = [frame.width, frame.height];
        // Still building: nothing is sampled or drawn, so the clock has not started.
        let Some((current_depth, gpu)) = &mut self.gpu else {
            return Ok(());
        };
        if *current_depth != *depth {
            let resized = gpu
                .prepare_resize(device, queue, &self.root, depth, &frame.projection, extent)
                .map_err(err)?;
            gpu.commit_resize(resized);
            *current_depth = depth.clone();
        }
        let draws = self.staged_draws.take().unwrap_or_else(|| live.select_draws(frame));
        let native = live.streamer.native_report();
        for error in native.errors.iter().skip(self.reported_errors) {
            eprintln!("906 cinematic ambient Act {} simulation: {error}", self.act);
        }
        self.reported_errors = native.errors.len();
        let [t34, t37] = images;
        gpu.set_lit_images(t34, t37).map_err(err)?;
        gpu.set_environment(queue, bank, lights).map_err(err)?;
        gpu.set_frame_exposure(exposure);
        let mut draw_stats = gpu
            .update(
                device,
                queue,
                &live.streamer,
                &draws,
                &frame.view,
                &frame.projection,
            )
            .map_err(err)?;
        gpu.encode(encoder, hdr, colour, depth, None, &mut draw_stats)
            .map_err(err)?;
        if !self.first_lit_draw && draw_stats.lit_draws > 0 {
            self.first_lit_draw = true;
            println!(
                "906 cinematic ambient Act {} first FastLit draw lit={} source_normals={} refused={}",
                self.act, draw_stats.lit_draws, draw_stats.bend_draws, draw_stats.refused_draws,
            );
        }
        if self.capture.record_draw(draw_stats.weighted_draws + draw_stats.additive_draws > 0) {
            println!(
                "906 cinematic ambient Act {} first draw weighted={} additive={} refused={} live={}",
                self.act,
                draw_stats.weighted_draws,
                draw_stats.additive_draws,
                draw_stats.refused_draws,
                draws.len()
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// shape_frame: the Act I character-select campfire sizing capture (Shape samplers) at the donor's generation
    /// (3, was 2) with an own off-switch key.
    #[test]
    #[ignore = "installed game files (D2R_GAME_FILES): prepares the package under both Shape frames in a scratch cache; run alone with --test-threads=1"]
    fn shape_frame_act1_campfire_identity() {
        use d2r_render::prepared::shape_frame;
        let source = shape_frame::installed();
        let package = Package { program: ACT1_CAMPFIRE, eye: [0.0, 10.0, -35.0] };
        let audit = shape_frame::audit(&package, Some(2), &*source, &shape_frame::scratch("ambient")).unwrap();
        assert!(audit.frame_dependent(), "Act I campfire: no frame-dependent bytes");
    }
    use crate::bestiary_view::cinematic::source::SceneSource;
    use d2r_render::map_particles::{ParticleFrame, PLANE5_SIZE2D, export_frame_at};

    #[test]
    #[ignore = "reads installed particle programs and needs the pinned shader translator"]
    fn cinematic_ambient_installed_census_and_live_sources() {
        let installed = d2r_assets::gamefiles::require();
        let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let mut programs = BTreeSet::new();
        let mut supported = BTreeSet::new();
        let mut visible = BTreeSet::new();
        let mut leaf_frames = BTreeSet::new();
        for (act, (count, admitted)) in (1..=5).zip([(11, 11), (15, 14), (13, 12), (8, 8), (13, 13)]) {
            let source = SceneSource::load(&root, act).unwrap();
            let defined = placements(act, &source.effects);
            assert_eq!(defined.len(), count);
            programs.extend(defined.iter().map(VfxPlacement::effect_key));
            let mut loaded = Loaded::load(
                &root,
                act,
                &source.effects,
                source.viewpoint.eye,
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(loaded.streamer.instances.len(), admitted, "Act {act}");
            let rotational_owners: Vec<_> = loaded.streamer.instances.values()
                .filter(|instance| instance.owner.is_some()).collect();
            assert_eq!(rotational_owners.len(), if act == 2 { 5 } else { 0 });
            assert!(rotational_owners.iter().all(|instance| instance.key == ACT2_HAZE));
            supported.extend(loaded.sources.catalogue().effects.keys().cloned());
            let (view, projection) = source.viewpoint.camera((1920, 1080));
            let (view, projection) = super::super::host_camera(&view, &projection);
            let mut gust_uv = BTreeMap::new();
            if act == 2 {
                let gust = &loaded.sources.catalogue().effects[ACT2_GUSTS].records[0];
                let packed = gust.store.frame(60).unwrap();
                assert_eq!(read_gust_lanes::<2>(&packed.sample, 16), [40., 10.]);
            }
            if act == 1 {
                let catalogue = loaded.sources.catalogue();
                let motes = &catalogue.effects[ACT1_MOTES];
                let mask = &motes.textures[0][3];
                assert_eq!(mask.extension().unwrap(), "texture");
                let mask_bytes = std::fs::read(mask).unwrap();
                assert_eq!(mask_bytes, installed.read(packaging::ACT1_MOTES_MASK).unwrap());
                let source_mask = d2r_assets::texture::read_texture(&mask_bytes).unwrap();
                assert_eq!(source_mask.source_view_format().unwrap().dxgi_format(), 80);
                assert_eq!(source_mask.mips.len(), 10);
                assert!(motes.textures.iter().all(|textures| {
                    &textures[3] == mask && textures[..3].iter().all(|p| p.extension().unwrap() == "png")
                }));
                // Original mode-5 scalar/SIMD kernel witness with unequal
                // half-extents, non-unit Axis1, and a nonzero rotation.
                let effect = &catalogue.effects[ACT1_LEAVES];
                let bytes = |values: &[f32]| values.iter().flat_map(|v| v.to_le_bytes()).collect();
                let frame = ParticleFrame {
                    sample: [0; 308],
                    side: BTreeMap::from([
                        ("source-plane5.d12", bytes(&[1., 0., 0., 0., 2., 0., 0.47])),
                        (PLANE5_SIZE2D, bytes(&[0.1, 0.3])),
                    ]),
                };
                let (_, stream) = export_frame_at(
                    &effect.records[0], &frame, &Mat4::IDENTITY.to_cols_array(),
                    &view, &projection, [1920, 1080],
                ).unwrap();
                let axis = |offset| Vec3::from_array(std::array::from_fn(|i| {
                    let at = offset + i * 4;
                    f32::from_le_bytes(stream[at..at + 4].try_into().unwrap())
                }));
                let corner = -0.5 * (axis(0) + axis(16));
                assert!(corner.abs_diff_eq(Vec3::new(-0.44436377, 0., -0.22502273), 1e-6));
            }
            let mut draw_peak = 0;
            let mut active = BTreeSet::new();
            for tick in 0..SIZING_FRAMES {
                let draws = loaded.streamer.select(
                    tick as f64 / 60.,
                    &view,
                    &projection,
                    &mut ParticleFrameStats::default(),
                );
                let live = draws.iter().filter(|d| d.data.is_some());
                draw_peak = draw_peak.max(live.clone().count());
                for draw in live.clone().filter(|draw| loaded.streamer.instances[&draw.instance].key == ACT1_LEAVES) {
                    let data = draw.data.as_ref().unwrap();
                    let bytes = &data.side[PLANE5_SIZE2D];
                    let [x, y] = std::array::from_fn(|axis| {
                        f32::from_le_bytes(bytes[axis * 4..axis * 4 + 4].try_into().unwrap())
                    });
                    assert!(x.is_finite() && y.is_finite());
                    if x > 0. && y > 0. && x < 0.5 && y < 0.5 && x != y {
                        leaf_frames.insert(draw.frame);
                    }
                    let record = &loaded.sources.catalogue().effects[ACT1_LEAVES].records[draw.record];
                    assert!(record.files.contains_key(PLANE5_SIZE2D));
                }
                active.extend(live.map(|d| loaded.streamer.instances[&d.instance].key.clone()));
                if act == 2 && matches!(tick, 60 | 120) {
                    let mut owners = 0;
                    for draw in draws.iter().filter(|draw| loaded.streamer.instances[&draw.instance].key == ACT2_GUSTS) {
                        let instance = &loaded.streamer.instances[&draw.instance];
                        let record = &loaded.sources.catalogue().effects[ACT2_GUSTS].records[draw.record];
                        let data = draw.data.as_ref().unwrap();
                        let (_, stream) = export_frame_at(record, data, &instance.world, &view, &projection, [1920, 1080]).unwrap();
                        let world = Mat4::from_cols_array(&instance.world);
                        let right = world.transform_vector3(Vec3::from_array(read_gust_lanes(&stream[..], 0)));
                        let up = world.transform_vector3(Vec3::from_array(read_gust_lanes(&stream[..], 16)));
                        let center = world.transform_point3(Vec3::from_array(read_gust_lanes(&stream[..], 48)));
                        assert!((right.length() - 40.).abs() < 1e-4);
                        assert!((up.length() - 10.).abs() < 1e-4);
                        assert!(center.abs_diff_eq(world.transform_point3(Vec3::Y), 1e-4));
                        let uv = read_gust_lanes::<2>(&data.sample, 48 + 80 + 8);
                        if tick == 60 {
                            gust_uv.insert(draw.instance, uv);
                        } else {
                            let prior = gust_uv[&draw.instance];
                            assert!((uv[0] - prior[0] - 0.10).abs() < 1e-4);
                            assert!((uv[1] - prior[1] + 0.02).abs() < 1e-4);
                        }
                        owners += 1;
                    }
                    assert_eq!(owners, 2, "both original Act II gusts pass the cinematic frustum");
                    println!("AMBIENT CPU Act II authored gust quads=2 size=40x10 HD at tick {tick}");
                }
                if act == 1 && [120, 288, 480].contains(&tick) {
                    let (key, renderers) = loaded.flames.iter().find(|(k, _)| k == ACT1_CAMPFIRE).unwrap();
                    assert_eq!(key.as_str(), ACT1_CAMPFIRE);
                    assert_eq!(renderers.iter().map(|r| (r.layer, r.renderer)).collect::<Vec<_>>(), [(1, 0)]);
                    let instance = loaded.streamer.instances.values().find(|instance| instance.key == *key).unwrap();
                    let native = loaded.streamer.native.as_ref().unwrap();
                    let samples = light_samples(&native.sims[&instance.serial].inst,
                        &native.effects[key.as_str()].plans, renderers, &instance.world);
                    let points = loaded.torch_points();
                    assert!(!points.is_empty(), "the placed Act I campfire emits at tick {tick}");
                    assert_eq!(points.iter().map(|p| p.record).collect::<Vec<_>>(),
                        samples.iter().filter_map(|s| s.record()).collect::<Vec<_>>());
                    println!("AMBIENT CPU Act I campfire tick {tick} owner={} samples={samples:?}", instance.entity_id);
                }
                if act == 2 && [120, 480, 599].contains(&tick) {
                    let points = loaded.torch_points();
                    assert_eq!(points.len(), 2, "both authored torches emit at tick {tick}");
                    for (point, pos) in points.iter().zip([[22.92822, 4.886374, 112.9109], [31.265762, 4.960709, 131.65332]]) {
                        let position = std::array::from_fn(|i| f32::from_le_bytes(point.record[i * 4..i * 4 + 4].try_into().unwrap()));
                        assert!(Vec3::from_array(position).abs_diff_eq(Vec3::from_array(pos), 0.001));
                    }
                }
            }
            let native = loaded.streamer.native_report();
            println!(
                "AMBIENT CPU Act {act} programs={} placements={} peak_visible_live={draw_peak} errors={:?}",
                loaded.sources.catalogue().effects.len(),
                loaded.streamer.instances.len(),
                native.errors
            );
            assert!(native.errors.is_empty());
            assert!(draw_peak > 0);
            println!("AMBIENT CPU Act {act} emitted={active:?}");
            visible.extend(active);
        }
        assert_eq!(programs.len(), 29);
        assert_eq!(supported.len(), 27);
        assert!(leaf_frames.len() > 1, "Act I must draw moving leaves with source half-extents");
        let outside_frame: Vec<_> = supported.difference(&visible).map(String::as_str).collect();
        println!("AMBIENT CPU admitted outside the fixed camera: {outside_frame:?}");
    }

    fn read_gust_lanes<const N: usize>(bytes: &[u8], offset: usize) -> [f32; N] {
        std::array::from_fn(|index| {
            let at = offset + index * 4;
            f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
        })
    }
}
