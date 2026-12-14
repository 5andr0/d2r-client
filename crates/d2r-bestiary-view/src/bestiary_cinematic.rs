//! Bestiary character-select stage, loaded independently of the gameplay stage.
use glam::{Mat4, Vec2, Vec3, Vec4};
use d2r_assets::{gr2::Reader, model};
use d2r_map::{bank_template, environment as env};
use d2r_map::generation::{
    model_import::ModelRoots,
    stream_source::{GeneratedDriver, GeneratedWindow, GeneratedWorld},
    terrain_cache::{self as tc, FloorLookup, SourceMasks, WindowStamps},
    window_packets::{self as packets, BasePacket, SourceCatalog, WindowInputs, WindowScene},
    window_packets::water_materials::{self as water_source, ForwardPlace},
    window_producer::endless_roots,
};
use d2r_map::streaming::Priority;
use d2r_map::streaming_runtime::{self as rt, Event, RequestedWindow, UploadBudget, Uploads};
use d2r_render::map_assao::{AoQuality, AssaoPrograms, MapAssao};
use d2r_render::{map_environment as env_gpu, map_lights as gpu_lights, map_standard as standard, map_terrain as terrain};
use d2r_render::{map_alpha_threshold as alpha, map_foliage_stream as foliage, map_shadows as shadows};
use d2r_render::{map_atmosphere as atmosphere, map_display as display};
use d2r_render::map_detail_normal::{self as detail_normal, DetailNormalPass};
use d2r_render::map_streaming_gpu::{SceneUploadPriority, UploadQueue};
use d2r_render::standard_rock_component::AuthoredFrame;
use crate::bestiary_chaos::LinearDepth;
use std::{collections::BTreeMap, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};

#[path = "bestiary_cinematic_source.rs"]
mod source;

#[path = "bestiary_terrain_decals.rs"]
pub(crate) mod ground_decals;
#[path = "bestiary_stage_receiver.rs"]
mod stage_receiver;

#[path = "bestiary_cinematic_camera.rs"]
mod camera;
pub(crate) use camera::Experiment;

#[path = "bestiary_cinematic_sky.rs"]
mod sky;

#[path = "bestiary_cinematic_ambient.rs"]
mod ambient;

#[path = "bestiary_stage_clock.rs"]
mod stage_clock;
#[path = "bestiary_stage_warm.rs"]
mod warm;
#[path = "bestiary_stage_admission.rs"]
mod admission;
#[path = "bestiary_stage_capture.rs"]
mod capture;
#[path = "bestiary_stage_board.rs"]
mod board;

#[path = "bestiary_cinematic_candle.rs"]
mod candle;

#[path = "bestiary_cinematic_shadow.rs"]
mod scene_shadows;
#[cfg(test)]
#[path = "bestiary_act4_probe.rs"]
mod act4_probe;

use source::{SceneSource, Viewpoint};
use camera::PadLightFixture;

#[derive(Default)]
pub(crate) struct CinematicStage {
    terrain_bases: Arc<d2r_map::terrain_packet::BiomeBases>,
    request: Option<u8>,
    pub live: Option<Box<CinematicScene>>,
    retained: BTreeMap<u8, Box<CinematicScene>>,
    foreground: admission::Foreground<Job>,
    reveal: capture::Reveal,
    foliage_refused: [bool; 2],
    speculative: Option<(u8, Job)>,
    first_composite: Option<(Instant, bool)>,
    previous_composite: Option<Instant>,
    last_used: [u64; 5],
    selections: u64,
    skip: [bool; 5],
    presentation: warm::Opening,
    sources: BTreeMap<u8, CpuScene>,
    source_job: Option<SourceJob>,
    source_skip: [bool; 5],
    system_room: bool,
    sampled: Option<Instant>,
    board: Option<board::Monitor>,
    budget: Option<warm::Budget>,
}

impl CinematicStage {
    pub(super) fn capture_scene_ready(&self) -> Result<bool, String> {
        let live = self.live.as_deref().map(CinematicScene::capture_state);
        capture::ready(self.request, &self.foreground, live, self.foliage_refused)
    }
}

struct Job {
    rx: mpsc::Receiver<Result<CinematicScene, String>>,
    feed: Option<admission::Feed<WorldLayers>>,
    cancel: Arc<AtomicBool>,
    foreground: SceneUploadPriority,
    reclaim_on_finish: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,

}

impl Drop for Job {
    fn drop(&mut self) { self.cancel.store(true, Ordering::Release); }
}

struct WorldLayers {
    alpha: Option<Arc<alpha::AlphaThresholdPipelines>>,
    foliage: Option<Arc<foliage::FoliageShared>>,
}

struct DetailPipelines {
    pending: admission::Pending<WorldLayers>,
    foliage_enabled: bool,
    replacement: bool,
    spot_owner: Option<Arc<d2r_render::precise_stage::PreciseOwner>>,
    casters: Arc<shadows::CasterPipeline>,
    display: Arc<display::DisplayPrograms>,
    atmosphere: Option<Arc<atmosphere::AtmospherePrograms>>,
    preview_targets: Option<(wgpu::Texture, wgpu::TextureView)>,
}

#[path = "bestiary_stage_residency.rs"]
mod residency;

pub(crate) struct CinematicScene {
    pub act: u8,
    admission: admission::Admission,
    required: capture::Requirements,
    viewpoint: Viewpoint,
    actor_anchor: [f32; 3],
    floor: ActorFloor,
    jetty: Vec<JettySection>,
    lighting: Lighting,
    _source: GeneratedDriver,
    _uploads: Uploads<UploadQueue>,
    light_buffers: [wgpu::Buffer; 3],
    terrain: BTreeMap<String, terrain::TerrainWindow>,
    terrain_pipeline: terrain::TerrainPipeline,
    pub decal_stage: ground_decals::Stage,
    standard: BTreeMap<String, standard::StandardWindow>,
    standard_pipeline: standard::StandardPipeline,
    sky_rim: Option<sky::SkyRim>,
    scene_shadows: Option<scene_shadows::SceneShadows>,
    unshadowed_decals: Option<scene_shadows::UnshadowedDecals>,
    detail: Option<DetailNormalPass>,
    alpha: Option<alpha::AlphaThresholdWindow>,
    foliage: Option<(Arc<foliage::FoliageShared>, foliage::FoliageWindow)>,
    foliage_targets: Option<([u32; 2], foliage::PreparedFoliageResize)>,
    ambient_occlusion: Option<StageAmbientOcclusion>,
    liquid: Option<(Liquid, Option<LinearDepth>)>,
    ambient: ambient::Ambient,
    ambient_accepted: bool,
    candle: Option<candle::Candle>,
    ambient_points: Vec<gpu_lights::WorldPointLight>,
    frame: Option<AuthoredFrame>,
    presentation: Presentation,
    start: Instant,
    clock: stage_clock::StageClock,
    bank: terrain::BankRing,
    terrain_offset: u32,
    model_offsets: Vec<u32>,
}

/// Source and terrain-compute inputs only. No stage textures, device handles or render targets.
struct CpuScene {
    source: SceneSource,
    lighting: Lighting,
    base: Arc<BasePacket>,
    compute_input: Vec<u8>,
}
impl CpuScene {
    fn prepare(root: &Path, act: u8, terrain_bases: &d2r_map::terrain_packet::BiomeBases, cancel: &AtomicBool) -> Result<Self, String> {
        ensure_active(cancel)?;
        let source = SceneSource::load(root, act)?;
        ensure_active(cancel)?;
        let lighting = Lighting::load(root, &source)?;
        let name = source.biome.rsplit('/').next().and_then(|s| s.strip_suffix(".json")).ok_or("Character-select terrain biome path")?;
        ensure_active(cancel)?;

        let profile = &source.viewpoint.profile;
        let base = bank_template::base_packet(&mut |path| source::read(root, path).map_err(bank_template::Error), &source.biome, profile)
            .map_err(|e| e.to_string())?;
        let base = Arc::new(BasePacket::from_parts(base.cb, base.globals, base.count).map_err(|e| e.to_string())?);
        let terrain_base = terrain_bases.get_on_demand(name).map_err(|e| e.to_string())?;
        let stamps = WindowStamps { offset: [source.key.x, source.key.z], grid: Arc::from(vec![0u8; tc::TILE_COUNT * tc::STAMP_RECORD_BYTES]), used: vec![] };
        // This is the original empty-stamp terrain compute path. Character select
        // uses authored props and prefab surfaces, with no gameplay floor records.
        let mask_roots = endless_roots(root).map_err(|e| e.to_string())?;
        let ring_packet = tc::build_ring_packet(&terrain_base, [0, 0], &stamps, &FloorLookup::new(), &SourceMasks::new(mask_roots))
            .map_err(|e| e.to_string())?;
        let mut compute_input = Vec::new();
        ring_packet.write_to(&mut compute_input).map_err(|e| e.to_string())?;
        ensure_active(cancel)?;
        Ok(Self { source, lighting, base, compute_input })
    }
}

struct SourceJob {
    act: u8,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<CpuScene, String>>,
}
impl Drop for SourceJob {
    fn drop(&mut self) { self.cancel.store(true, Ordering::Release); }
}

impl CinematicScene {
    fn capture_state(&self) -> capture::Live<'_> {
        capture::Live {
            act: self.act,
            admission: self.admission,
            required: self.required,
            shadows: self.scene_shadows.is_some(),
            cutouts: self.alpha.is_some(),
            foliage: self.foliage.as_ref().map_or(0, |(_, window)| window.draws),
            ambient: &self.ambient.capture,
        }
    }

    fn load(root: &Path, act: u8, device: &wgpu::Device, queue: &wgpu::Queue, mut terrain_pipeline: terrain::TerrainPipeline,
        mut standard_pipeline: standard::StandardPipeline, upload_queue: UploadQueue, layers: DetailPipelines,
        terrain_bases: &d2r_map::terrain_packet::BiomeBases, prepared: Option<CpuScene>, cancel: &AtomicBool, foreground: &SceneUploadPriority) -> Result<Self, String>
    {
        ensure_active(cancel)?;
        let started = Instant::now();
        let prepared_source = prepared.is_some();
        let err = |e: d2r_render::Error| e.to_string();
        let CpuScene { source, lighting, base, compute_input } = match prepared {
            Some(prepared) => prepared,
            None => CpuScene::prepare(root, act, terrain_bases, cancel)?,
        };
        let shadow_spots = layers.spot_owner.as_ref().and_then(|_| {
            scene_shadows::spot_slots(&source).map(Some).unwrap_or_else(|error| {
                eprintln!("906 Cinematic Act {act} shadows unavailable: {error}");
                None
            })
        });
        let SceneSource { mut viewpoint, key, scene: placements, effects, .. } = source;
        let mut inputs = WindowInputs::endless(root).map_err(|e| e.to_string())?;
        inputs.base = base;
        let roots = ModelRoots::endless(root);
        let scene = WindowScene::from_pieces(Arc::new(SourceCatalog::import_only(root, [0.; 3], roots.clone())), &[&placements])
            .map_err(|e| e.to_string())?;
        let compute = crate::generated::terrain_compute()?;
        let data = {
            let gate = d2r_render::prodgate::enter();
            ensure_active(cancel)?;
            let ring = compute.compute(&compute_input).map_err(|e| e.to_string())?;
            let cell = [key.x as i32, key.z as i32];
            let cache = packets::cooked::StageCache::installed(act, cell, &placements, &inputs, &compute_input, &ring, &compute.device_identity());
            let build = || packets::prepare_generated_stream_window(&inputs, &scene, cell, &ring).map_err(|e| e.to_string());
            match cache {
                None => build()?,
                Some(cache) => {
                    let mut gate = Some(gate);
                    let hit = if cache.exists() {
                        drop(gate.take());
                        let at = Instant::now();
                        match cache.read_with_inputs_timed(&inputs) {
                            Ok((data, split)) => {
                                // deps 1209 load profile step 0: where the read spent its time.
                                println!("906 Cinematic Act {act} loaded cooked window in {:.1} ms ({})", at.elapsed().as_secs_f64()*1000., split.summary());
                                Some(data)
                            }
                            Err(error) => { eprintln!("906 Cinematic Act {act} rebuilding stage cache: {error}"); None }
                        }
                    } else { None };
                    match hit {
                        Some(data) => data,
                        None => {
                            let guard = gate.take().unwrap_or_else(d2r_render::prodgate::enter);
                            ensure_active(cancel)?;
                            let data = build()?;
                            drop(guard);
                            cache.store_during_upload(act,&data);
                            data
                        }
                    }
                }
            }
        };
        if data.terrain_triangles == 0 || data.bank_stats.draws == 0 {
            return Err(format!("Character-select Act {act} has no terrain or authored Standard draw at {key}"));
        }
        ensure_active(cancel)?;
        let has_cutouts = data.bank_stats.alpha_threshold_first.is_some_and(|first| first < data.bank_stats.draws);
        let foliage_draws = if layers.foliage_enabled { data.foliage_stats.draws } else { 0 };
        let required = capture::Requirements {
            shadows: layers.spot_owner.is_some(),
            cutouts: has_cutouts,
            foliage: foliage_draws as usize,
        };
        let needs = admission::Needs::from_packet(shadow_spots.is_some() && has_cutouts,
            foliage_draws, data.foliage_stats.foliage20_first);
        let (admission, world_layers) = layers.pending.admit(needs, admission::MAX_WAIT)?;
        ensure_active(cancel)?;
        let spot_casters = residency::prepare_admitted(act, root, layers.spot_owner, admission);
        if layers.replacement && required.shadows && spot_casters.is_none() {
            return Err(format!("Character-select Act {act} replacement missing spot casters"));
        }
        let shadow_spots = shadow_spots.filter(|_| spot_casters.is_some());
        let capturing = std::env::var_os("D2R_CINEMATIC_CAPTURE").is_some();
        let floor = ActorFloor::load(act, &roots, &data.bank_stats.receipts, capturing, Some(viewpoint.player_bounds))?;
        if act5_floor_near_enabled(act, std::env::var("D2R_CINEMATIC_ACT5_NEAR").ok().as_deref())
            && let Some((near, nearest)) = camera::floor_clear_near(act, &viewpoint, &floor.stage_floor())
        {
            println!("906 Cinematic Act V near plane {near:.2} HD (source {:.0} HD): nearest framed floor {nearest:.2} HD",
                source::SOURCE_NEAR_HD);
            viewpoint.near = near;
        }
        let jetty = jetty_sections(&viewpoint, &floor.jetty);
        let actor_anchor = previous_anchor(act, viewpoint.player, &floor)?;
        let alpha_first = data.bank_stats.alpha_threshold_first;
        let grunge_first = data.bank_stats.grunge_first;
        let foliage_source_count = data.foliage_stats.draws;
        let shadow_foliage_draws = shadow_spots.as_ref().map(|_| serde_json::json!(
            data.foliage_stats.receipts.iter().map(|d| serde_json::json!({
                "source": d.source, "entity": d.entity, "part": d.part, "material": d.material,
                "shadowMask": d.shadow_mask, "world": d.world,
            })).collect::<Vec<_>>()));
        let bank_draws = serde_json::json!(data.bank_stats.receipts.iter().map(|d| serde_json::json!({
            "source": d.source, "entity": d.entity, "part": d.part, "material": d.material,
            "shadowMask": d.shadow_mask, "world": d.world,
        })).collect::<Vec<_>>());
        let terrain_triangles = data.terrain_triangles;
        let world = GeneratedWorld::new(&serde_json::json!({"preview": "character-select", "act": act})).map_err(|e| e.to_string())?;
        let (window, row) = world.add_stream_window(GeneratedWindow {
            key, bank: data.bank, foliage: data.foliage, grass_input: data.grass_input,
            grass_runtime: data.runtime_grass, source_wind: data.source_wind.into(),
            grass_input_label: None, provenance: serde_json::json!({"act": act}),
        }).map_err(|e| e.to_string())?;
        let mut source = GeneratedDriver::start(&world, 1, rt::Limits {
            windows: 1, completed: 1, total_row_bytes: 8 << 20, source_fact_cache_bytes: 32 << 20,
        }).map_err(|e| e.to_string())?;
        ensure_active(cancel)?;
        let upload_foreground = foreground.is_selected();
        let trace = std::env::var("D2R_STAGE_WARM_TRACE").as_deref() == Ok("1");
        // Worker wall time; display setup and material preparation overlap the upload.
        // Record the initial selection for comparison with promotion during the upload.
        let trace_phase = |phase: &str| {
            if trace {
                let elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
                let selected_now = foreground.is_selected();
                println!("906 StageWarm stage_load act={act} phase={phase} elapsed_ms={elapsed_ms:.3} prepared_source={prepared_source} upload_foreground={upload_foreground} selected_now={selected_now}");
            }
        };
        let upload_queue = upload_queue.for_scene_window(foreground.clone());
        let mut uploads = Uploads::new(upload_queue, 1).map_err(|e| e.to_string())?;
        source.publish(1, vec![RequestedWindow { key: window, row: Arc::new(row), priority: if upload_foreground { Priority::Current } else { Priority::Forecast } }])
            .map_err(|e| e.to_string())?;
        // Give the GPU worker the requested window before creating the target-specific pipelines.
        // Texture upload and display preparation can then make progress at the same time.
        let handoff = loop {
            ensure_active(cancel)?;
            match source.poll().map_err(|e| e.to_string())? {
                Some(Event::Prepared(handoff)) => break handoff,
                Some(Event::Failed { key, error }) => return Err(format!("Character-select stage {key}: {error}")),
                Some(Event::Stale { key }) => return Err(format!("Character-select stage {key} became stale")),
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        };
        uploads.begin(handoff).map_err(|e| e.to_string())?;
        trace_phase("upload_admitted");
        let load_liquid = || Liquid::load(act, root, device, queue, &scene, [key.x as i32, key.z as i32]);
        let needs_gate = world_layers.alpha.is_some() || shadow_spots.is_some();
        let prepare_layers = || -> Result<_, String> {
            if !foreground.is_selected() { crate::set_frame_priority(-1); }
            ensure_active(cancel)?;
            let detail_places = water_source::forward_places(&scene, [[key.x as i32, key.z as i32]], detail_normal::TECHNIQUE);
            let placement_count = detail_places.len();
            let detail = detail_normal::PreparedDetailNormal::load(root, device, queue, detail_places).map_err(err)?;
            let gate = if needs_gate {
                let gate = Arc::new(shadows::CasterGate::load(root).map_err(err)?);
                gate.add_generated(root, &key.to_string(), &bank_draws).map_err(err)?;
                Some(gate)
            } else { None };
            Ok((detail, gate, placement_count))
        };
        // Prepare independent detail material and caster rules while this worker pumps the
        // window uploads. A cancelled request joins the helper before releasing its assets.
        let ((prepared_detail, caster_gate, detail_placement_count), presentation, water) = std::thread::scope(|scope| -> Result<_, String> {
            let worker = scope.spawn(prepare_layers);
            let atmosphere_programs = match layers.atmosphere {
                Some(programs) => programs,
                None => atmosphere::AtmospherePrograms::prepare_frontend(root, &device.limits()).map_err(err)?,
            };
            let mut presentation = Presentation { root: root.to_owned(), display_programs: layers.display, atmosphere_programs, targets: None };
            if let Some((hdr, depth)) = layers.preview_targets {
                presentation.bind(device, queue, &hdr, &depth, &lighting)?;
            }
            // The water pass only needs installed assets and the device. Start it
            // while the requested window is being uploaded.
            let water = if act == 3 { load_liquid()? } else { None };
            trace_phase("pump_start");
            let mut watch_promotion = trace && !upload_foreground;
            while uploads.resident_count() == 0 {
                ensure_active(cancel)?;
                let selected = foreground.is_selected();
                if watch_promotion && selected {
                    trace_phase("promotion_observed_at_pump");
                    watch_promotion = false;
                }
                let (ms, bytes, pause) = if selected { (3, 20 << 20, 2) } else { (1, 4 << 20, 12) };
                let mut budget = UploadBudget::priming(Duration::from_millis(ms), bytes, 4 << 20).map_err(|e| e.to_string())?;
                if uploads.pump(&mut budget).map_err(|e| e.to_string())? > 0 {
                    trace_phase("resident_observed");
                }
                std::thread::sleep(Duration::from_millis(pause));
            }
            let prepared = worker.join().map_err(|_| "Character-select material preparation panicked".to_owned())??;
            trace_phase("materials_joined");
            Ok((prepared, presentation, water))
        })?;

        let light_buffers = terrain::LIGHT_BUFFER_BYTES.map(|size| device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Bestiary character-select light data"), size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        }));
        terrain_pipeline.lights = light_buffers.clone();
        standard_pipeline.lights = light_buffers.clone();
        let bank = terrain::BankRing::new(device, 3, 2).map_err(err)?;
        let (win, assets, resident) = uploads.resident(&key.to_string()).ok_or("Missing character-select stage upload")?;
        let terrain = terrain::TerrainWindow::bind(device, &terrain_pipeline, resident, win, assets, &bank).map_err(err)?;
        let frames = [terrain.camera.frame(viewpoint.player, 0.), terrain.camera.frame(viewpoint.player, 1.)];
        let mut facts = standard::check_standard_source(assets, [&frames[0], &frames[1]], &lighting.rows).map_err(err)?;
        facts.alpha_threshold_first = alpha_first.map(|i| i as usize);
        facts.grunge_first = grunge_first.map(|i| i as usize);
        let standard = standard::StandardWindow::bind_own(device, queue, &standard_pipeline, resident, win, assets, Arc::new(facts))
            .map_err(err)?;
        let sky_rim = if act == 4 {
            sky::SkyRim::bind(device, &roots, &data.bank_stats.receipts, &standard, &standard_pipeline)
                .map_err(|error| eprintln!("906 Cinematic Act IV sky continuation unavailable: {error}")).ok()
        } else { None };
        let detail = prepared_detail.map(|detail| detail.bind(device, &standard_pipeline, &standard)).transpose().map_err(err)?;
        let use_scene_shadows = shadow_spots.is_some();
        // The terrain receiver owns texture-slot uploads for both Standard routes.
        let mut decal_stage = ground_decals::Stage::new(root);
        let model_decals = d2r_render::model_decals::on();
        let unshadowed_decals = if stage_receiver::requested(act, use_scene_shadows, model_decals) {
            let facts = standard.facts();
            let receivers = stage_receiver::receivers(facts.models.iter().map(|m| m.mesh),
                facts.alpha_threshold_first, &data.bank_stats.receipts);
            let eligible = receivers.iter().filter(|&&on| on).count();
            if eligible == 0 {
                eprintln!("906 cinematic Act {act} model decals withheld: no authored Standard receiver masks");
                None
            } else if !device.features().contains(shadows::ShadowTargets::required_features()) {
                eprintln!("906 cinematic Act {act} model decals withheld: clamp-to-border unavailable");
                None
            } else {
                let arrays = d2r_render::decal_arrays::DecalArrays::new(device);
                match scene_shadows::UnshadowedDecals::load(device, queue, &standard, &standard_pipeline, &arrays, receivers) {
                    Ok(window) => {
                        decal_stage.share_arrays(arrays);
                        println!("906 cinematic Act {act} unshadowed Standard decal receiver: {eligible}/{} draws", standard.draw_count());
                        Some(window)
                    }
                    Err(error) => {
                        eprintln!("906 cinematic Act {act} model decals withheld: {error}");
                        None
                    }
                }
            }
        } else { None };
        let decal_arrays = (use_scene_shadows && model_decals)
            .then(|| d2r_render::decal_arrays::DecalArrays::new(device));
        if let Some(arrays) = &decal_arrays { decal_stage.share_arrays(arrays.clone()); }
        let (alpha, mut scene_shadows) = if let Some(gate) = caster_gate {
            let c = &layers.casters;
            let casters = c.with_views(device, gate);
            let alpha = world_layers.alpha.as_ref().map(|pipeline| {
                alpha::AlphaThresholdWindow::bind_with_mask(device, pipeline, &standard_pipeline, &casters,
                    resident, win, assets, &standard, None, if act == 3 && use_scene_shadows { 5 } else { 1 }).map_err(err)
            }).transpose()?.flatten();
            let scene_shadows = shadow_spots.map(|spots| {
                let spots_pipe = spot_casters.as_ref().expect("spot casters supplied the clips")
                    .with_views(device, casters.gate.clone());
                scene_shadows::SceneShadows::load(act, device, queue, assets, &standard, &standard_pipeline,
                    &casters, alpha.as_ref(), &spots_pipe, spots, decal_arrays.as_ref())
            }).transpose()?;
            (alpha, scene_shadows)
        } else { (None, None) };
        let foliage = if let Some(shared) = world_layers.foliage.filter(|_| foliage_source_count > 0 && !matches!(admission, admission::Admission::Refused)) {
            let programs = Arc::new(d2r_render::map_draw::OriginalPrograms::load(root).map_err(|e| e.to_string())?);
            let facts = foliage::foliage_facts(root, assets, &programs).map_err(err)?;
            if shared.ready_for(&facts) {
                let mut window = foliage::FoliageWindow::bind_with_caster_view(device, queue, &shared, &facts, resident,
                    [&frames[0], &frames[1]], Some(&light_buffers), scene_shadows.as_ref().map(|shadow| shadow.foliage_view())).map_err(err)?;
                window.set_free_camera(true);
                if let Some((shadow, draws)) = scene_shadows.as_mut().zip(shadow_foliage_draws.as_ref()) {
                    shadow.bind_foliage(root, &key.to_string(), draws, &window)?;
                }
                Some((shared, window))
            } else { None }
        } else { None };
        if use_scene_shadows && (foliage.is_none() || alpha.is_none()) {
            eprintln!("906 Cinematic Act {act} shadows unavailable: source cutout or foliage casters unavailable");
            scene_shadows = None;
        }
        // perfb PF3: every domain that reads the window's CPU payload is bound above (terrain,
        // Standard, sky, detail, alpha, scene shadows, foliage); the bound windows hold the payload-free
        // token. Release the payload as the map's bank_template P3 path does; the GPU copies stay.
        release_bound_stage_payload_logged(act, &mut uploads, &world, &key.to_string());
        let liquid = if act == 3 { water } else { load_liquid()? }.map(|liquid| (liquid, None));
        // Enable original StageAmbientOcclusion (ASSAO) across all 5 Character-Select acts
        // instead of Act II only, providing authentic screen-space contact shadows and surface relief on Acts I–V.
        // Off switch: `D2R_CINEMATIC_ALL_ACT_AO=0` restores Act II-only AO.
        let all_act_ao = std::env::var("D2R_CINEMATIC_ALL_ACT_AO").map_or(true, |v| v.trim() != "0");
        let ambient_occlusion = if act == 2 || all_act_ao {
            StageAmbientOcclusion::prepare(root, device).map_err(err)?
        } else {
            None
        };
        ensure_active(cancel)?;
        println!("906 Cinematic Act {act} ready {:.1} ms: Standard={} terrain={terrain_triangles} alpha={} grunge={} foliage={}/{} detail={} shadows={}",
            started.elapsed().as_secs_f64() * 1000., standard.draw_count(),
            alpha.as_ref().map_or(0, |a| a.draw_count()), alpha.as_ref().map_or(0, |a| a.grunge_count()),
            foliage.as_ref().map_or(0, |(_, f)| f.draws), foliage_source_count, detail_placement_count, scene_shadows.is_some());
        let to_map = |bind_terrain| BTreeMap::from([(key.to_string(), bind_terrain)]);
        // A replacement inherits the active particle owners at the swap.
        // No second candle load or ambient worker for the same selection.
        let effects = if layers.replacement { Vec::new() } else { effects };
        let candle = candle::Candle::load(root, act, &effects, viewpoint.eye);
        let mut ambient = ambient::Ambient::start(root, act, effects, viewpoint.eye);
        let candle = match candle {
            Ok(candle) => candle,
            Err(error) => {
                eprintln!("906 cinematic Act {act} candle withheld: {error}");
                ambient.capture.fail(error);
                None
            }
        };
        let scene = Self { act, admission, required, viewpoint, actor_anchor, floor, jetty, lighting, _source: source, _uploads: uploads, light_buffers, terrain: to_map(terrain),
            terrain_pipeline, decal_stage, standard: BTreeMap::from([(key.to_string(), standard)]), standard_pipeline, sky_rim, scene_shadows, unshadowed_decals, detail,
            ambient_occlusion,
            alpha, foliage, foliage_targets: None, liquid, ambient, ambient_accepted: false, candle, ambient_points: vec![],
            frame: None, presentation, start: Instant::now(), clock: Default::default(), bank,
            terrain_offset: 0, model_offsets: vec![] };
        trace_phase("scene_prepared");
        Ok(scene)
    }

    pub fn camera(&self, extent: (u32, u32)) -> ([f32; 16], [f32; 16]) {
        let (view, projection) = presentation_camera(self.act, &self.viewpoint, extent);
        host_camera(&view, &projection)
    }

    pub fn placement(&self) -> ([f32; 3], f32) { (self.actor_anchor, self.viewpoint.player_yaw) }

    pub fn actor_site(&self, experiment: Experiment, feet: &[Vec2], flying: bool) -> ActorSite {
        let original = Vec3::from_array(self.actor_anchor);
        let support = self.floor.contacts(original, feet, flying);
        let mut anchor = original;
        if self.act == 4 && !matches!(experiment, Experiment::Shipped) && let Some(sample) = support {
            anchor.y = sample.median;
        }
        if visible_footing_act(self.act) && matches!(experiment, Experiment::Baseline) && !flying
            && let Some((site, contacts)) = self.floor.visible_footing(original, feet, self.viewpoint.player_bounds)
        {
            return self.site(site, original, Some(contact_support(&contacts, feet.len())), "visible footing");
        }
        if let Experiment::Deeper(fraction) = experiment {
            let preferred = camera::deeper_site(&self.viewpoint, fraction);
            for step in 0..8 {
                let center = preferred.lerp(original, step as f32 / 8.);
                for offset in [0., -1., 1., -2., 2.] {
                    if let Some(site) = self.deeper_support(center + Vec3::Z * offset, preferred, feet, flying) {
                        return site;
                    }
                }
            }
            return self.site(anchor, preferred, support, "deeper support unavailable");
        }
        self.site(anchor, original, support, if anchor == original { "original anchor" } else { "footprint support" })
    }

    pub fn act2_auto_site(&self, extent: (u32, u32), clear_x: f32, feet: Option<&[Vec2]>, body: &[[f32; 3]], transform: Mat4) -> ActorSite {
        act2_paved_site(&self.viewpoint, &self.floor, extent, clear_x, feet, body, transform)
    }

    pub fn act1_auto_fit(&self, extent: (u32, u32), clear_x: f32, feet: Option<&[Vec2]>, body: &[[f32; 3]], transform: Mat4) -> Option<ActorSite> {
        act1_supported_fit(&self.viewpoint, &self.floor, extent, clear_x, feet, body, transform)
    }

    pub fn act3_auto_site(&self, extent: (u32, u32), clear_x: f32, feet: Option<&[Vec2]>, body: &[[f32; 3]], transform: Mat4) -> ActorSite {
        self.act3_auto_site_turning(extent, clear_x, feet, body, transform, None)
    }

    /// [`Self::act3_auto_site`] for an actor that turns about `axis`: its neutral body centre
    /// in the space of `transform` (planted origin at zero). `None` turns about that origin.
    pub fn act3_auto_site_turning(&self, extent: (u32, u32), clear_x: f32, feet: Option<&[Vec2]>, body: &[[f32; 3]],
        transform: Mat4, axis: Option<Vec3>) -> ActorSite
    {
        act3_jetty_site(&self.viewpoint, &self.floor, &self.jetty, extent, clear_x, feet, body, transform, axis)
    }

    /// Act V Auto placement ([`act5_deeper_site`]): the visible-footing site, or for an actor the
    /// Act V wheel range cannot frame there, the nearest deeper supported site that it can.
    /// `feet`: `None` for a hovering actor.
    pub fn act5_auto_site(&self, extent: (u32, u32), clear_x: f32, feet: Option<&[Vec2]>, body: &[[f32; 3]], transform: Mat4) -> ActorSite {
        let authored = self.actor_site(Experiment::Baseline, feet.unwrap_or(&[]), feet.is_none());
        ActorSite { act5_auto: true, ..act5_deeper_site(&self.viewpoint, &self.floor, extent, clear_x, feet, body, transform, authored) }
    }

    fn site(&self, anchor: Vec3, requested: Vec3, support: Option<FootSupport>, status: &'static str) -> ActorSite {
        actor_site(&self.viewpoint, anchor, requested, support, status)
    }

    fn deeper_support(&self, mut anchor: Vec3, requested: Vec3, feet: &[Vec2], flying: bool) -> Option<ActorSite> {
        let [lo, hi] = self.viewpoint.player_bounds;
        let min_y = if self.act == 3 { lo.y } else { f32::NEG_INFINITY };
        if anchor.x < lo.x || anchor.x > hi.x || anchor.z < lo.z || anchor.z > hi.z { return None; }
        let sample = self.floor.contacts_on(anchor, feet, flying, true, min_y, hi.y)?;
        if sample.supported != sample.expected { return None; }
        anchor.y = sample.median;
        Some(self.site(anchor, requested, Some(sample), "source-supported deeper placement"))
    }

    pub fn centered_site(&self, fraction: f32, feet: &[Vec2], flying: bool,
        score: impl Fn(Vec3) -> Option<f32>) -> ActorSite
    {
        let preferred = camera::deeper_site(&self.viewpoint, fraction);
        let [lo, hi] = self.viewpoint.player_bounds;
        (0..=40).filter_map(|step| {
            let mut candidate = preferred;
            candidate.z = lo.z + (hi.z - lo.z) * step as f32 / 40.;
            let mut site = self.deeper_support(candidate, preferred, feet, flying)?;
            site.status = "source-supported centered placement";
            Some((score(site.anchor)?, site))
        }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, site)| site)
            .unwrap_or_else(|| self.actor_site(Experiment::Deeper(fraction), feet, flying))
    }

    pub fn actor_camera(&self, extent: (u32, u32), site: &ActorSite, zoom: f32, head: Vec3, experiment: Experiment, near_ticks: i32) -> camera::Camera {
        camera::camera(self.act, &self.viewpoint, extent, site.anchor, zoom, Some(head), experiment, near_ticks)
    }

    /// Minimum dolly ticks that keep the turning actor beyond the near plane ([`camera::near_clear_ticks`]).
    pub fn near_clear_ticks(&self, extent: (u32, u32), turn_points: &[Vec3], head: Vec3) -> i32 {
        camera::near_clear_ticks(self.act, &self.viewpoint, extent, turn_points, Some(head))
    }

    pub fn initial_camera_fit(&self, extent: (u32, u32), clear_x: f32, points: impl Iterator<Item = Vec3>) -> i32 {
        camera::initial_fit(self.act, &self.viewpoint, extent, clear_x, points)
    }

    pub fn controlled_camera(&self, extent: (u32, u32), mode: d2r_ui::bestiary::CinematicCameraMode,
        automatic: i32, zoom: f32, head: Option<Vec3>, near_ticks: i32,
    ) -> (camera::Camera, d2r_ui::bestiary::CinematicLensSettings) {
        camera::controlled_camera(self.act, &self.viewpoint, extent, mode, automatic, zoom, head, near_ticks)
    }

    pub fn camera_metrics(&self, lens: camera::Camera, site: &ActorSite) -> camera::CameraMetrics {
        lens.metrics(&self.viewpoint, site.anchor)
    }

    pub fn capture_ready(&self) -> bool {
        self.ambient_accepted || self.start.elapsed() >= Duration::from_secs(10)
    }

    pub fn capture_time(&self) -> (Option<f32>, bool) {
        (self.frame.as_ref().map(|frame| frame.seconds), self.ambient_accepted)
    }

    pub fn capture_sky_rim(&self) -> Option<serde_json::Value> {
        self.sky_rim.as_ref().zip(self.frame.as_ref()).map(|(rim, frame)| serde_json::json!({
            "original_missing_max_px": rim.exposed_ndc(frame) * frame.height as f32 * 0.5,
            "original_lateral_missing_px": rim.lateral_ndc(frame).map(|value| value * frame.width as f32 * 0.5),
            "extension_active": rim.active
        }))
    }

    pub fn capture_pad_lighting(&self) -> Option<serde_json::Value> {
        (self.act == 2).then(|| {
            let pad = self.lighting.pad;
            let cones: Vec<_> = self.lighting.spots.iter().filter_map(|light| {
                let slot = scene_shadows::character_spot_slot(&light.entity)?;
                Some(serde_json::json!({
                    "entity": light.entity,
                    "position": (light.placement.w_axis.truncate() + pad.displacement).to_array(),
                    "muted": pad.muted[slot],
                }))
            }).collect();
            serde_json::json!({"displacement": pad.displacement.to_array(), "cones": cones,
                "stage_shadows": self.scene_shadows.is_some()})
        })
    }

    pub fn zoom_min(&self, extent: (u32, u32)) -> f32 { camera::zoom_min(self.act, &self.viewpoint, extent) }

    pub fn donor(&self) -> &standard::StandardWindow { self.standard.values().next().expect("resident cinematic models") }

    pub fn bank(&self, original: &[u8], frame: &AuthoredFrame, receiver: Receiver) -> d2r_render::Result<Vec<u8>> {
        let mut bank = self.lighting.bank(original, frame, receiver)?;
        if self.actor_shadow_bindings().is_some() { scene_shadows::write_spot_offsets(&mut bank); }
        Ok(bank)
    }

    pub(super) fn actor_shadow_bindings(&self) -> Option<(&standard::StandardPipeline, standard::StandardShadows<'_>)> {
        self.scene_shadows.as_ref()?.actor_bindings()
    }

    pub(super) fn actor_shadow_lights(&self, receiver: Receiver, queue: &wgpu::Queue, buffers: &[wgpu::Buffer; 3],
        frame: &AuthoredFrame, head: Option<gpu_lights::WorldPointLight>, transient: &[gpu_lights::WorldPointLight]) -> Result<(), String> {
        let mut grid = self.lighting.grid(&frame.view, receiver, head, self.ambient_points.iter().chain(transient), buffers[2].size() as usize)?;
        scene_shadows::activate_spot_records(&mut grid, &self.lighting.spots, self.act, receiver)?;
        queue.write_buffer(&buffers[0], 0, &grid.count.repeat(gpu_lights::TILE_COUNT));
        queue.write_buffer(&buffers[1], 0, &grid.grid.repeat(gpu_lights::TILE_COUNT));
        queue.write_buffer(&buffers[2], 0, &grid.data);
        Ok(())
    }

    pub fn actor_directional_count(&self, receiver: Receiver) -> u32 { self.lighting.directional_set(receiver).len() as u32 }

    pub fn actor_lights(&self, receiver: Receiver, queue: &wgpu::Queue, buffers: &[wgpu::Buffer; 3], frame: &AuthoredFrame,
        head: Option<gpu_lights::WorldPointLight>, transient: &[gpu_lights::WorldPointLight]) -> Result<(), String> {
        self.lighting.write(queue, buffers, &frame.view, receiver, head, self.ambient_points.iter().chain(transient))
    }

    pub fn timed_effect_lights(&self, queue: &wgpu::Queue, frame: &AuthoredFrame,
        transient: &[gpu_lights::WorldPointLight]) -> Result<gpu_lights::LightGrid, String> {
        let points: Vec<_> = self.ambient_points.iter().chain(transient).cloned().collect();
        self.lighting.write(queue, &self.light_buffers, &frame.view, Receiver::Stage, None, points.iter())?;
        self.lighting.grid(&frame.view, Receiver::Stage, None, &points, self.light_buffers[2].size() as usize)
    }

    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &AuthoredFrame,
        ordinal: u64, extend_sky: bool, pad: PadLighting) -> Result<(), String> {
        self.prepare_with_decals(device, queue, frame, ordinal, extend_sky, pad, &[])
    }

    pub fn prepare_with_decals(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &AuthoredFrame,
        ordinal: u64, extend_sky: bool, pad: PadLighting, events: &[ground_decals::Event<'_>]) -> Result<(), String> {
        let mut frame = frame.clone();
        frame.seconds = self.clock.sample(Instant::now());
        self.lighting.pad = pad;
        if let Some(rim) = &mut self.sky_rim {
            let eye = Mat4::from_cols_array(&frame.view).inverse().w_axis.truncate();
            let moved = eye.distance_squared(Vec3::from_array(self.viewpoint.eye)) > 1e-4;
            rim.active = extend_sky && (rim.exposed_ndc(&frame) > 0.
                || moved && rim.lateral_ndc(&frame).into_iter().any(|gap| gap > 0.));
        }
        self.ambient_points = self.ambient.stage_torch_lights(&frame);
        if let Some(candle) = &mut self.candle {
            match candle.sample(frame.seconds, &frame.view) {
                Ok(points) => self.ambient_points.extend(points),
                Err(error) => {
                    eprintln!("906 cinematic Act {} candle withheld: {error}", self.act);
                    self.ambient.capture.fail(error);
                    self.candle = None;
                }
            }
        }
        self.lighting.write(queue, &self.light_buffers, &frame.view, Receiver::Stage, None, &self.ambient_points)?;
        self.bank.begin_frame(ordinal);
        let bank = |original: &[u8]| self.lighting.bank(original, &frame, Receiver::Stage);
        let err = |e: d2r_render::Error| e.to_string();
        let directional_count = self.lighting.directional_set(Receiver::Stage).len() as u32;
        let standard = self.standard.values_mut().next().ok_or("Missing cinematic models")?;
        standard.refresh_root0(queue, &frame, &bank).map_err(err)?;
        self.model_offsets = standard.stage_frame_with_directional_set(&bank, &mut self.bank, 0, directional_count).map_err(err)?;
        let mut terrain_bank = bank(self.ground().original_bank()).map_err(err)?;
        let lights = || self.lighting.grid(&frame.view, Receiver::Stage, None, &self.ambient_points, self.light_buffers[2].size() as usize);
        let grid = self.decal_stage.stage(events, &frame.view, device, queue, &self.terrain_pipeline, &mut terrain_bank, lights)
            .unwrap_or_else(|e| {
                if self.decal_stage.error.is_none() {
                    eprintln!("906 Bestiary terrain decals withheld: {e}");
                    self.decal_stage.error = Some(e);
                }
                None
            });
        // decal-receiver 1211: after the decal stage, so the stage Standard receiver takes this frame's records.
        if let Some(shadow) = &mut self.scene_shadows {
            shadow.prepare(queue, &frame, &self.lighting, &self.ambient_points, &mut self.bank, self.decal_stage.records())?;
        } else if let Some(receiver) = &mut self.unshadowed_decals
            && let Err(error) = receiver.prepare(queue, &frame, &self.lighting, &mut self.bank, grid.as_ref()) {
            eprintln!("906 cinematic Act {} model decals withheld: {error}", self.act);
            self.unshadowed_decals = None;
        }
        self.terrain_offset = self.bank.stage(&terrain_bank).map_err(err)?;
        self.bank.flush(queue);
        if let Some(detail) = &mut self.detail {
            detail.prepare(queue, ordinal, &bank, directional_count).map_err(err)?;
        }
        if let Some((_, foliage)) = &mut self.foliage {
            let rows = &self.lighting.rows;
            let rows = d2r_render::map_foliage::SetterRows { sh: rows.sh, day: rows.day, exposure: rows.exposure };
            foliage.stage_keyed(queue, &rows, self.lighting.key_world, ordinal, &frame).map_err(err)?;
        }
        if let Some((liquid, _)) = &mut self.liquid {
            let pipeline = &self.standard_pipeline;
            match liquid {
                Liquid::Water(pass) => pass.stage_at_depth_range(device, queue, pipeline, &bank, &self.standard, &self.terrain,
                    ordinal, SCENE_LINEAR_DEPTH_RANGE),
                Liquid::Lava(pass) => pass.stage_with_directional_set(device, queue, pipeline, &bank, &self.standard, &self.terrain,
                    ordinal, SCENE_LINEAR_DEPTH_RANGE, directional_count),
            }.map_err(err)?;
        }
        self.frame = Some(frame);
        Ok(())
    }

    fn ground(&self) -> &terrain::TerrainWindow { self.terrain.values().next().expect("resident cinematic terrain") }

    pub fn model_windows(&self) -> (&BTreeMap<String, standard::StandardWindow>, &BTreeMap<String, terrain::TerrainWindow>) {
        (&self.standard, &self.terrain)
    }

    pub fn effect_environment(&self, frame: &AuthoredFrame) -> Result<([(String, wgpu::TextureView); 2], Vec<u8>, gpu_lights::LightGrid), String> {
        let ground = self.ground();
        let err = |error: d2r_render::Error| error.to_string();
        Ok((ground.lit_images().map_err(err)?, self.lighting.bank(ground.original_bank(), frame, Receiver::Stage).map_err(err)?,
            self.lighting.grid(&frame.view, Receiver::Stage, None, &self.ambient_points, self.light_buffers[2].size() as usize)?))
    }

    pub fn prepass(&self, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView) -> Result<bool, String> {
        if let Some(shadow) = &self.scene_shadows {
            shadow.record_depth(encoder, self.alpha.as_ref(), self.foliage.as_ref().map(|(shared, window)| (shared.as_ref(), window)))?;
        }
        if !terrain::terrain_last() { return Ok(false); }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Bestiary character-select original depth"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(terrain::HOST_DEPTH.clear()), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        self.donor().record_depth(&mut pass, &self.model_offsets);
        pass.set_pipeline(&self.terrain_pipeline.depth_only);
        self.ground().record(&mut pass, self.terrain_offset);
        Ok(true)
    }

    pub fn record(&self, pass: &mut wgpu::RenderPass<'_>) -> Result<(), String> {
        self.record_with_ground_counts(pass).map(|_| ())
    }

    /// Count issued terrain colour draws and the subset that used the decal receiver.
    pub fn record_with_ground_counts(&self, pass: &mut wgpu::RenderPass<'_>) -> Result<ground_decals::GroundDraws, String> {
        let mut draws = ground_decals::GroundDraws::default();
        let mut ground = |pass: &mut wgpu::RenderPass<'_>| {
            let receiver = self.decal_stage.pipeline();
            if let Some(receiver) = receiver {
                pass.set_pipeline(&receiver.pipeline);
                pass.set_bind_group(3, &receiver.decal_group, &[]);
            } else { pass.set_pipeline(&self.terrain_pipeline.pipeline); }
            self.ground().record(pass, self.terrain_offset);
            draws.terrain += 1;
            draws.with_decals += usize::from(receiver.is_some());
        };
        if !terrain::terrain_last() { ground(pass); }
        if let Some(shadow) = &self.scene_shadows {
            shadow.record(pass);
        } else if let Some(receiver) = self.unshadowed_decals.as_ref().filter(|_| self.decal_stage.bound) {
            receiver.record(pass);
            draws.unshadowed_receiver = true;
        } else {
            self.donor().record(pass, &self.model_offsets);
        }
        if let Some(rim) = &self.sky_rim {
            rim.record(self.donor(), pass, &self.model_offsets);
        }
        if let Some(detail) = &self.detail { detail.record(pass); }
        if let Some(alpha) = &self.alpha {
            alpha.record_prepass(pass);
            alpha.record_colour(pass);
        }
        if let Some((shared, foliage)) = &self.foliage {
            d2r_render::map_foliage_opaque::record(pass, shared, &[foliage]).map_err(|e| e.to_string())?;
        }
        if terrain::terrain_last() { ground(pass); }
        Ok(draws)
    }

    pub fn foreground(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder,
        hdr: &wgpu::Texture, colour: &wgpu::TextureView, normal: &wgpu::TextureView, depth: &wgpu::TextureView,
        linear_depth_draws: impl FnOnce(&mut wgpu::CommandEncoder, d2r_render::map_assao::LinearDepthTarget<'_>)) -> Result<(), String>
    {
        let err = |e: d2r_render::Error| e.to_string();
        // Original Act II applies ASSAO after opaque geometry, before the
        // weighted hair and Popcorn draws. Hair also reads its FA40 output.
        if let Some(ao) = &mut self.ambient_occlusion {
            let frame = self.frame.as_ref().ok_or("Act II ambient occlusion has no prepared frame")?;
            ao.bind_and_encode(device, queue, encoder, &self.presentation.root, hdr, normal, depth, &frame.projection, linear_depth_draws)
                .map_err(err)?;
        }
        let extent = [hdr.width(), hdr.height()];
        if let Some((liquid, linear)) = &mut self.liquid {
            let linear = if linear.as_ref().is_some_and(|old| old.depth == *depth) {
                linear.as_ref().ok_or("Missing cinematic depth target")?
            } else {
                linear.insert(LinearDepth::new(device, depth, extent))
            };
            linear.encode_range(queue, encoder, 10., SCENE_LINEAR_DEPTH_RANGE);
            match liquid {
                Liquid::Water(pass) => pass.encode(device, encoder, hdr, colour, normal, depth, &linear.view),
                Liquid::Lava(pass) => pass.encode(device, encoder, colour, normal, depth, &linear.view),
            }.map_err(err)?;
        }
        // Diagnostic: D2R_CINEMATIC_GRUNGE=0 leaves out only the stage grunge (it writes no depth).
        static GRUNGE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if let Some(alpha) = &self.alpha
            && *GRUNGE.get_or_init(|| std::env::var("D2R_CINEMATIC_GRUNGE").map_or(true, |value| value != "0"))
        {
            d2r_render::map_grunge::encode(device, queue, encoder, hdr, colour, depth, [alpha]).map_err(err)?;
        }
        if let Some((shared, foliage)) = &self.foliage {
            if self.foliage_targets.as_ref().is_none_or(|(previous, _)| *previous != extent) {
                self.foliage_targets = Some((extent, shared.prepare_resize(device, extent).map_err(err)?));
            }
            let (_, targets) = self.foliage_targets.as_ref().ok_or("Character-select foliage targets")?;
            shared.encode_preview(targets, encoder, &[foliage], hdr, colour, depth).map_err(err)?;
        }
        // The act's particle programs build on a worker; the frame keeps presenting.
        if let Some(frame) = &self.frame {
            self.ambient.stage_gpu(device, queue, depth, frame);
        }

        if self.ambient.ready() && let Some(frame) = self.frame.clone() {
            self.ambient_accepted = true;
            let result = (|| {
                let (images, bank, lights) = self.effect_environment(&frame)?;
                self.ambient.encode(device, queue, encoder, hdr, colour, depth, &frame, &bank, images, &lights, self.lighting.exposure)
            })();
            if let Err(error) = result {
                self.ambient.disable(&error);
            }
        }
        Ok(())
    }

    pub fn ambient_occlusion_mask(&self) -> Option<&wgpu::TextureView> {
        self.ambient_occlusion.as_ref()?.bound.as_ref()?.ao.ao_view()
    }

    pub fn present(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder,
        hdr: &wgpu::Texture, depth: &wgpu::TextureView, ordinal: u64) -> Result<wgpu::TextureView, String> {
        let frame = self.frame.as_ref().ok_or("Cinematic display has no prepared frame")?;
        self.presentation.encode(device, queue, encoder, hdr, depth, frame, &self.lighting, ordinal)
    }
}

const ACT4_RUBBLE: &str = "data/hd/env/model/ui/ui_act4_vignette/rocks/ui_rubble01_noskulls";

#[derive(Default)]
struct ActorFloor {
    rubble: Vec<[Vec3; 3]>,
    terrain: Vec<[Vec3; 3]>,
    road_tiles: BTreeMap<(i32, i32), Vec<usize>>,
    road_rocks: Vec<RoadRock>,
    deeper: Vec<[Vec3; 3]>,
    jetty: Vec<[Vec3; 3]>,
    /// Acts IV and V: the support-facing triangles of every visible Standard model around
    /// the character anchor, with the model each came from, bucketed on a 1 HD grid.
    visible: Vec<([Vec3; 3], u32)>,
    visible_models: Vec<String>,
    visible_cells: BTreeMap<(i32, i32), Vec<u32>>,
}

/// Act IV and V footing on the visible stage ([`ActorFloor::visible_footing`]), host rule: search
/// this radius around the character anchor, in steps of [`FOOTING_STEP`].
const FOOTING_RADIUS: f32 = 1.5;
const FOOTING_STEP: f32 = 0.125;
/// Sites whose mean floating gap is within this of the best are equivalent; the nearest
/// of them keeps the authored composition.
const FOOTING_TIE: f32 = 0.02;

/// One planted contact on the visible stage: its support height and source model.
#[derive(Clone, Debug)]
pub(crate) struct ContactSupport {
    pub point: Vec2,
    pub height: f32,
    pub model: String,
}

struct RoadRock {
    bounds: [Vec3; 2],
    triangles: Vec<[Vec3; 3]>,
}

#[derive(Clone, Copy, serde::Serialize)]
pub(crate) struct FootSupport {
    pub min: f32,
    pub median: f32,
    pub max: f32,
    pub supported: usize,
    pub expected: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct ActorSite {
    pub anchor: Vec3,
    pub requested: Vec3,
    pub displacement: Vec3,
    pub support: Option<FootSupport>,
    pub status: &'static str,
    pub jetty_width: Option<f32>,
    /// Solved by [`CinematicScene::act5_auto_site`] (the Auto camera only). A cached site is
    /// reused only for the same camera mode.
    pub act5_auto: bool,
}

fn actor_site(viewpoint: &Viewpoint, anchor: Vec3, requested: Vec3, support: Option<FootSupport>, status: &'static str) -> ActorSite {
    ActorSite { anchor, requested, displacement: anchor - Vec3::from_array(viewpoint.player), support, status, jetty_width: None,
        act5_auto: false }
}

fn act1_supported_fit(viewpoint: &Viewpoint, floor: &ActorFloor, extent: (u32, u32), clear_x: f32,
    feet: Option<&[Vec2]>, body: &[[f32; 3]], transform: Mat4) -> Option<ActorSite>
{
    let original = Vec3::from_array(viewpoint.player);
    let points = camera::turn_envelope(body, transform);
    let lens = camera::authored_lens(1, viewpoint, extent, 0., 1., None);
    let width = clear_x.clamp(0.1, 1.) * camera::FIT_EDGE;
    let height = camera::FIT_EDGE;
    let (view, projection) = lens.matrices;
    let clip = (Mat4::from_cols_array(&projection) * Mat4::from_cols_array(&view)).transpose();
    let (x, y, w) = (clip.x_axis, clip.y_axis, clip.w_axis);
    // A translation must keep every point inside each original clip plane.
    // Reduce the envelope once to its furthest point along each plane normal.
    let planes = [x - width * w, -x - width * w, y - height * w, -y - height * w, -w + Vec4::W * projection[14]]
        .map(|plane| {
            let normal = plane.truncate();
            let extreme = points.iter().map(|&p| normal.dot(Vec3::from_array(p))).fold(f32::NEG_INFINITY, f32::max);
            (normal, plane.w + extreme)
        });
    let fits = |anchor: Vec3| planes.iter().all(|&(normal, extreme)| normal.dot(anchor) + extreme <= 0.);
    if fits(original) {
        let support = feet.and_then(|feet| floor.contacts(original, feet, false));
        return Some(actor_site(viewpoint, original, original, support, "Act I original"));
    }

    // Keep the authored lens. Widening or re-aiming projects past the sky
    // and foreground geometry. Follow the road back and try nearby lanes
    // when existing stones would hide the feet.
    let [scene_lo, scene_hi] = viewpoint.scene_bounds;
    let forward = camera::horizontal_forward(viewpoint);
    let step = forward * 0.5;
    let side = Vec3::Y.cross(forward);
    let lanes: &[f32] = if feet.is_some() { &[0., 0.5, -0.5, 1., -1., 1.5, -1.5, 2., -2., 2.5, -2.5, 3., -3.] } else { &[0.] };
    let inside_scene = |p: Vec3| (scene_lo.x..=scene_hi.x).contains(&p.x) && (scene_lo.z..=scene_hi.z).contains(&p.z);
    let (min_y, max_y) = (scene_lo.y, viewpoint.player_bounds[1].y);
    let possible_on_road = |p: Vec3| planes.iter().all(|&(normal, extreme)| {
        let height = if normal.y > 0. { min_y } else { max_y };
        normal.dot(Vec3::new(p.x, height, p.z)) + extreme <= 0.
    });
    (1..).map(|index| original + step * index as f32).take_while(|&center| inside_scene(center))
        .flat_map(|center| lanes.iter().map(move |offset| center + side * *offset))
        .filter(|&requested| inside_scene(requested)).find_map(|requested| {
        let (anchor, support) = if let Some(feet) = feet {
            if !possible_on_road(requested) { return None; }
            let support = floor.road_contacts(requested, feet, min_y, max_y)
                .filter(|sample| sample.supported == sample.expected && sample.max - sample.min <= 0.65)?;
            (Vec3::new(requested.x, support.median, requested.z), Some(support))
        } else {
            (requested, None)
        };
        (fits(anchor) && feet.is_none_or(|feet| floor.road_feet_visible(lens, anchor, feet)))
            .then(|| actor_site(viewpoint, anchor, requested, support, "Act I supported road"))
    })
}

fn act2_paved_site(viewpoint: &Viewpoint, floor: &ActorFloor, extent: (u32, u32), clear_x: f32, feet: Option<&[Vec2]>,
    body: &[[f32; 3]], transform: Mat4) -> ActorSite
{
    let original = Vec3::from_array(viewpoint.player);
    let (view, projection) = presentation_camera(2, viewpoint, extent);
    let clip = Mat4::from_cols_array(&projection) * Mat4::from_cols_array(&view);
    let height = 0.92;
    let turn = feet.is_none().then(|| camera::turn_envelope(body, transform));
    let (body, transform) = turn.as_deref().map_or((body, transform), |points| (points, Mat4::IDENTITY));
    let score = |anchor: Vec3, width: f32| body.iter().map(|&p| {
        let world = anchor + transform.transform_point3(Vec3::from_array(p));
        let point = clip * world.extend(1.);
        let depth = point.w.max(0.01);
        (point.x.abs() / width).max(point.y.abs() / height).max(projection[14]) / depth
    }).fold(0_f32, f32::max);
    let mut best = actor_site(viewpoint, original, original,
        feet.and_then(|feet| floor.contacts(original, feet, false)), "Act II original");
    let width = 0.98 * clear_x.clamp(0.1, 1.);
    let mut best_score = score(original, width);
    if best_score <= 1. { return best; }

    // Measured original cobbles: the first pad is centered, the second
    // offsets the wide Coldworm outline, and the third gives taller actors
    // more depth through the center of the path between the side props.
    let pads: &[(f32, f32)] = if feet.is_some() { &[(60., 110.), (60., 107.), (51., 108.5)] }
        else { &[(60., original.z), (51., original.z)] };
    for &(x, z) in pads {
        let requested = Vec3::new(x, original.y, z);
        let (anchor, support, status) = if let Some(feet) = feet {
            let Some(support) = floor.contacts_on(requested, feet, false, false, -0.6, 1.2)
                .filter(|s| s.supported == s.expected && s.max - s.min <= 0.9) else { continue };
            (Vec3::new(x, support.median, z), Some(support), "Act II auto paved")
        } else {
            (requested, None, "Act II flying centerline")
        };
        let fitted = score(anchor, width);
        let site = actor_site(viewpoint, anchor, requested, support, status);
        if fitted <= 1. { return site; }
        if fitted < best_score {
            best_score = fitted;
            best = site;
        }
    }
    best.status = if feet.is_some() { "Act II paved framing limit" } else { "Act II flying framing limit" };
    best
}

/// The support summary of planted contacts (at least one).
fn contact_support(contacts: &[ContactSupport], expected: usize) -> FootSupport {
    let mut heights: Vec<_> = contacts.iter().map(|contact| contact.height).collect();
    heights.sort_unstable_by(f32::total_cmp);
    let n = heights.len();
    FootSupport { min: heights[0], median: (heights[(n - 1) / 2] + heights[n / 2]) * 0.5,
        max: heights[n - 1], supported: n, expected }
}

/// HOST POLICY: depth fractions of [`camera::deeper_site`] tried by [`act5_deeper_site`],
/// in steps of 1/20 of the widget's room behind the character anchor, nearest first.
const ACT5_DEEPER_STEPS: u16 = 20;

/// A5.tall-boss-placement, HOST POLICY. Act V keeps the authored lens; its wheel allows only 5 HD of
/// pullback at 16:9, and the native Baal frame at +18 HD exposed the lower stage edge. An actor that
/// the authored lens frames within that range ([`camera::fit_ticks`]) keeps `authored`. A taller
/// actor moves straight back from the camera, inside the widget's player bounds, to the nearest
/// site where all planted contacts rest on the visible stage and the range frames it.
/// At 90 percent depth Baal fits the original camera with all eight contacts supported.
/// At 45 percent the top is clipped. Hovering actors (`feet` `None`) keep their authored height.
fn act5_deeper_site(viewpoint: &Viewpoint, floor: &ActorFloor, extent: (u32, u32), clear_x: f32,
    feet: Option<&[Vec2]>, body: &[[f32; 3]], transform: Mat4, authored: ActorSite) -> ActorSite
{
    let fit = |anchor: Vec3| camera::fit_ticks(5, viewpoint, extent, clear_x,
        body.iter().map(|&p| anchor + transform.transform_point3(Vec3::from_array(p))));
    let mut best = match fit(authored.anchor) {
        Ok(_) => return authored,
        Err(score) => (score, authored),
    };
    let feet = feet.filter(|feet| !feet.is_empty());
    for step in 1..=ACT5_DEEPER_STEPS {
        let requested = camera::deeper_site(viewpoint, f32::from(step) / f32::from(ACT5_DEEPER_STEPS));
        let site = match feet {
            Some(feet) => {
                let Some((anchor, contacts)) = floor.visible_footing(requested, feet, viewpoint.player_bounds) else { continue };
                actor_site(viewpoint, anchor, requested, Some(contact_support(&contacts, feet.len())), "Act V deeper supported fit")
            }
            None => actor_site(viewpoint, requested, requested, floor.contacts(requested, &[], true), "Act V deeper hover fit"),
        };
        match fit(site.anchor) {
            Ok(_) => return site,
            Err(score) if score < best.0 => best = (score, site),
            Err(_) => {}
        }
    }
    best.1.status = "Act V framing limit";
    best.1
}

/// Off switch of the Act V floor near plane ([`camera::floor_clear_near`]): `D2R_CINEMATIC_ACT5_NEAR=0`.
fn act5_floor_near_enabled(act: u8, switch: Option<&str>) -> bool { act == 5 && switch != Some("0") }

impl ActorFloor {
    /// `region`: the original actor bounds. In Acts IV and V every visible model there
    /// becomes support.
    fn load(act: u8, roots: &ModelRoots, draws: &[packets::packet::DrawReceipt], capturing: bool, region: Option<[Vec3; 2]>) -> Result<Self, String> {
        let mut floor = Self::default();
        let region = region.filter(|_| visible_footing_act(act));
        if !capturing && region.is_none() && !matches!(act, 1..=4) {
            return Ok(floor);
        }
        let region = region.map(|[lo, hi]| [lo - Vec3::splat(2.), hi + Vec3::splat(2.)]);
        let mut scratch = Vec::new();
        let terrain = format!("/terrain_act{act}");
        let mut meshes = BTreeMap::new();
        if region.is_some() {
            // Every Standard model is read here; read them on all cores.
            let mut sources: Vec<&str> = draws.iter().filter(|draw| draw.technique == "StandardMaterial")
                .map(|draw| draw.source.as_str()).collect();
            sources.sort_unstable();
            sources.dedup();
            let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(sources.len().max(1));
            let read = |source: &str| -> Result<model::Model, String> {
                let bytes = roots.read(source).map_err(|error| error.to_string())?;
                let mut reader = Reader::new(&bytes).map_err(|error| error.to_string())?;
                model::read_model(&mut reader).map_err(|error| error.to_string())
            };
            let parsed: Vec<Result<Vec<(&str, model::Model)>, String>> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..workers).map(|worker| {
                    let (sources, read) = (&sources, &read);
                    scope.spawn(move || sources.iter().skip(worker).step_by(workers)
                        .map(|&source| read(source).map(|model| (source, model))).collect())
                }).collect();
                handles.into_iter().map(|handle| handle.join().unwrap_or_else(|_| Err("support model reader panicked".into()))).collect()
            });
            for batch in parsed {
                meshes.extend(batch?);
            }
        }
        for draw in draws.iter().filter(|draw| draw.technique == "StandardMaterial") {
            let stem = draw.source.strip_suffix(".model").unwrap_or(&draw.source);
            let stem = stem.rsplit_once("_lod").filter(|(_, n)| n.len() == 1 && n.as_bytes()[0].is_ascii_hexdigit())
                .map_or(stem, |(p, _)| p);
            let dock = act == 3 && draw.source.contains("/ui_act3_vignette/")
                && ["/dock01", "/broken_dock01"].iter().any(|name| stem.ends_with(name));
            let mut rock_triangles = Vec::new();
            let mut visible_only = false;
            let output = if stem == ACT4_RUBBLE {
                &mut floor.rubble
            } else if stem.ends_with(&terrain) || act == 2 && draw.source.ends_with("/ui_act2_vignette_terrain_lod1.model")
                || dock
                || act == 5 && stem.ends_with("/act5_frontend_terrain") {
                &mut floor.terrain
            } else if act == 1 && ["/ui_act1_vignette/rocks/ui_stone", "/ui_act1_vignette/rocks/ui_boulder"]
                .iter().any(|prefix| draw.source.contains(prefix)) {
                &mut rock_triangles
            } else if capturing && act == 4 && ["/rubble03", "/small_rubble_cluster01", "/small_rubble_cluster02"]
                .iter().any(|name| stem.ends_with(name)) {
                &mut floor.deeper
            } else if region.is_some() {
                visible_only = true;
                &mut scratch
            } else {
                continue;
            };
            if !meshes.contains_key(draw.source.as_str()) {
                let bytes = roots.read(&draw.source).map_err(|error| error.to_string())?;
                let mut reader = Reader::new(&bytes).map_err(|error| error.to_string())?;
                meshes.insert(draw.source.as_str(), model::read_model(&mut reader).map_err(|error| error.to_string())?);
            }
            let mesh = meshes[draw.source.as_str()].meshes.iter().find(|mesh| mesh.name == draw.part)
                .ok_or_else(|| format!("Missing cinematic support mesh {} / {}", draw.source, draw.part))?;
            let world = Mat4::from_cols_array_2d(&draw.world.map(|row| row.map(|value| value as f32)));
            if visible_only && let Some([lo, hi]) = region {
                // Skip a support-only draw whose world bounds miss the actor region.
                let initial = [Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)];
                let [low, high] = mesh.vertices.iter().map(|vertex| Vec3::from_array(vertex.position))
                    .fold(initial, |[low, high], p| [low.min(p), high.max(p)]);
                let corners = (0..8).map(|i| world.transform_point3(Vec3::new(
                    if i & 1 == 0 { low.x } else { high.x }, if i & 2 == 0 { low.y } else { high.y }, if i & 4 == 0 { low.z } else { high.z })));
                let [low, high] = corners.fold(initial, |[low, high], p| [low.min(p), high.max(p)]);
                if low.cmpgt(hi).any() || high.cmplt(lo).any() {
                    continue;
                }
            }
            for group in mesh.groups.iter().filter(|group| draw.material.is_none_or(|material| group.material == material)) {
                let start = group.first_index as usize;
                let indices = &mesh.indices[start..start + group.index_count as usize];
                let triangles = indices.chunks_exact(3).map(|triangle| std::array::from_fn(|i| {
                    world.transform_point3(Vec3::from_array(mesh.vertices[triangle[i] as usize].position))
                }));
                if dock && group.texture_maps.get("AlbedoTexture").is_some_and(|map| map.to_ascii_lowercase().contains("dock01_frontend")) {
                    floor.jetty.extend(triangles.clone().filter(|&[a, b, c]| {
                        let normal = (b - a).cross(c - a);
                        normal.y.abs() > 0.6 * normal.length() && [a, b, c].iter().all(|p| (0.05..=1.7).contains(&p.y))
                    }));
                }
                if let Some([lo, hi]) = region {
                    let model = floor.visible_models.iter().position(|name| *name == draw.source).unwrap_or_else(|| {
                        floor.visible_models.push(draw.source.clone());
                        floor.visible_models.len() - 1
                    }) as u32;
                    // A foot rests on a surface up to 60 degrees from level, in either winding.
                    floor.visible.extend(triangles.clone().filter(|&[a, b, c]| {
                        let normal = (b - a).cross(c - a);
                        let (low, high) = (a.min(b).min(c), a.max(b).max(c));
                        normal.length() > 0. && normal.y.abs() >= 0.5 * normal.length()
                            && low.cmple(hi).all() && high.cmpge(lo).all()
                    }).map(|triangle| (triangle, model)));
                }
                output.extend(triangles);
            }
            scratch.clear();
            if !rock_triangles.is_empty() {
                let initial = [Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)];
                let [lo, hi] = rock_triangles.iter().flatten().fold(initial, |[lo, hi], &p| [lo.min(p), hi.max(p)]);
                let padding = Vec3::splat(0.001);
                floor.road_rocks.push(RoadRock { bounds: [lo - padding, hi + padding], triangles: rock_triangles });
            }
        }
        floor.index_visible();
        if act == 1 {
            for (index, &[a, b, c]) in floor.terrain.iter().enumerate() {
                let low = a.min(b).min(c) - Vec3::splat(0.1);
                let high = a.max(b).max(c) + Vec3::splat(0.1);
                for x in road_cell(low.x)..=road_cell(high.x) {
                    for z in road_cell(low.z)..=road_cell(high.z) {
                        floor.road_tiles.entry((x, z)).or_default().push(index);
                    }
                }
            }
        }
        Ok(floor)
    }

    fn road_contacts(&self, anchor: Vec3, feet: &[Vec2], min_y: f32, max_y: f32) -> Option<FootSupport> {
        sample_contacts(anchor, feet, false, |point| {
            let indices = self.road_tiles.get(&(road_cell(point.x), road_cell(point.y)))?;
            indices.iter().filter_map(|&index| support_at(point, self.terrain[index]))
                .filter(|height| (min_y..=max_y).contains(height)).max_by(f32::total_cmp)
        })
    }

    fn road_feet_visible(&self, lens: camera::Camera, anchor: Vec3, feet: &[Vec2]) -> bool {
        feet.iter().all(|p| {
            let target = anchor + Vec3::new(p.x, 0.08, p.y);
            let ray = target - lens.eye;
            let near = lens.matrices.1[14] / ray.dot(lens.forward);
            self.road_rocks.iter().all(|rock| {
                !hits_rock_bounds(lens.eye, ray, near, rock.bounds)
                    || rock.triangles.iter().all(|&triangle| !blocks_foot(lens.eye, ray, near, triangle))
            })
        })
    }

    fn index_visible(&mut self) {
        self.visible_cells.clear();
        for (index, &([a, b, c], _)) in self.visible.iter().enumerate() {
            let (low, high) = (a.min(b).min(c), a.max(b).max(c));
            for x in low.x.floor() as i32..=high.x.floor() as i32 {
                for z in low.z.floor() as i32..=high.z.floor() as i32 {
                    self.visible_cells.entry((x, z)).or_default().push(index as u32);
                }
            }
        }
    }

    /// The highest visible support under `point` and the model it belongs to.
    fn visible_support(&self, point: Vec2) -> Option<(f32, u32)> {
        let cell = self.visible_cells.get(&(point.x.floor() as i32, point.y.floor() as i32))?;
        cell.iter().filter_map(|&index| {
            let (triangle, model) = self.visible[index as usize];
            support_at(point, triangle).map(|height| (height, model))
        }).max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The visible support under each contact of an actor standing at `centre`.
    pub(crate) fn visible_contacts(&self, centre: Vec2, feet: &[Vec2]) -> Option<Vec<ContactSupport>> {
        feet.iter().map(|foot| self.visible_support(centre + *foot).map(|(height, model)| ContactSupport {
            point: centre + *foot, height, model: self.visible_models[model as usize].clone(),
        })).collect()
    }

    /// Act IV and V footing on the visible stage. The actor rests on the highest visible surface
    /// under any planted contact, so no contact enters a rock. Within [`FOOTING_RADIUS`] of
    /// the character anchor the site with the smallest mean floating gap under its contacts
    /// wins (nearest first among equivalent ones): a tall rock under one toe, which would
    /// lift every other contact, moves the actor off it, and a pit under one toe does not
    /// pull the body down into the rocks around it. Grounded actors only.
    fn visible_footing(&self, original: Vec3, feet: &[Vec2], [lo, hi]: [Vec3; 2]) -> Option<(Vec3, Vec<ContactSupport>)> {
        if self.visible.is_empty() || feet.is_empty() { return None; }
        let reach = (FOOTING_RADIUS / FOOTING_STEP).round() as i32;
        let mut offsets: Vec<Vec2> = (-reach..=reach)
            .flat_map(|x| (-reach..=reach).map(move |z| Vec2::new(x as f32, z as f32) * FOOTING_STEP))
            .filter(|offset| offset.length() <= FOOTING_RADIUS + 1e-4).collect();
        offsets.sort_by(|a, b| a.length().total_cmp(&b.length()).then(a.x.total_cmp(&b.x)).then(a.y.total_cmp(&b.y)));
        let sites: Vec<_> = offsets.into_iter().filter_map(|offset| {
            let centre = Vec2::new(original.x, original.z) + offset;
            if centre.x < lo.x || centre.x > hi.x || centre.y < lo.z || centre.y > hi.z { return None; }
            let contacts = self.visible_contacts(centre, feet)?;
            let top = contacts.iter().map(|contact| contact.height).fold(f32::NEG_INFINITY, f32::max);
            let float = contacts.iter().map(|contact| top - contact.height).sum::<f32>() / contacts.len() as f32;
            Some((Vec3::new(centre.x, top, centre.y), float, contacts))
        }).collect();
        let best = sites.iter().map(|site| site.1).fold(f32::INFINITY, f32::min);
        sites.into_iter().find(|site| site.1 <= best + FOOTING_TIE).map(|(site, _, contacts)| (site, contacts))
    }

    /// The installed stage floor (terrain and rubble) for [`camera::floor_clear_near`].
    fn stage_floor(&self) -> Vec<[Vec3; 3]> { self.terrain.iter().chain(&self.rubble).copied().collect() }

    fn contacts(&self, anchor: Vec3, feet: &[Vec2], flying: bool) -> Option<FootSupport> {
        self.contacts_on(anchor, feet, flying, false, f32::NEG_INFINITY, f32::INFINITY)
    }

    fn contacts_on(&self, anchor: Vec3, feet: &[Vec2], flying: bool, deeper: bool, min_y: f32, max_y: f32) -> Option<FootSupport> {
        let extra = if deeper { self.deeper.as_slice() } else { &[] };
        sample_contacts(anchor, feet, flying, |point| {
            self.terrain.iter().chain(&self.rubble).chain(extra).filter_map(|&triangle| support_at(point, triangle))
                .filter(|height| (min_y..=max_y).contains(height)).max_by(f32::total_cmp)
        })
    }
}

fn road_cell(position: f32) -> i32 { (position / 4.).floor() as i32 }

fn hits_rock_bounds(eye: Vec3, ray: Vec3, near: f32, [lo, hi]: [Vec3; 2]) -> bool {
    let (mut entry, mut exit) = (near, 1.0_f32);
    for axis in 0..3 {
        if ray[axis] == 0. {
            if !(lo[axis]..=hi[axis]).contains(&eye[axis]) { return false; }
        } else {
            let a = (lo[axis] - eye[axis]) / ray[axis];
            let b = (hi[axis] - eye[axis]) / ray[axis];
            entry = entry.max(a.min(b));
            exit = exit.min(a.max(b));
            if entry > exit { return false; }
        }
    }
    true
}

fn blocks_foot(eye: Vec3, ray: Vec3, near: f32, [a, b, c]: [Vec3; 3]) -> bool {
    let ab = b - a;
    let ac = c - a;
    let normal = ray.cross(ac);
    let det = ab.dot(normal);
    if det.abs() < 1e-6 { return false; }
    let offset = eye - a;
    let u = offset.dot(normal) / det;
    let across = offset.cross(ab);
    let v = ray.dot(across) / det;
    let t = ac.dot(across) / det;
    u >= 0. && v >= 0. && u + v <= 1. && (near..1.).contains(&t)
}

fn sample_contacts(anchor: Vec3, feet: &[Vec2], flying: bool, height: impl Fn(Vec2) -> Option<f32>) -> Option<FootSupport> {
    let center = [Vec2::ZERO];
    let feet = if flying || feet.is_empty() { &center } else { feet };
    let mut heights: Vec<_> = feet.iter().filter_map(|offset| height(Vec2::new(anchor.x, anchor.z) + offset)).collect();
    heights.sort_unstable_by(f32::total_cmp);
    let n = heights.len();
    Some(FootSupport { min: *heights.first()?, median: (heights[(n - 1) / 2] + heights[n / 2]) * 0.5,
        max: heights[n - 1], supported: n, expected: feet.len() })
}

struct JettySection {
    center: Vec3,
    width: f32,
}

fn jetty_sections(viewpoint: &Viewpoint, boards: &[[Vec3; 3]]) -> Vec<JettySection> {
    let origin = Vec3::from_array(viewpoint.player);
    let forward = camera::horizontal_forward(viewpoint);
    let side = forward.cross(Vec3::Y);
    let depth = |p: Vec3| (p - origin).dot(forward);
    let offset = |p: Vec3| (p - origin).dot(side);
    let limit = boards.iter().flatten().map(|&p| depth(p)).fold(0., f32::max);
    // Fit over original board cross sections. A small longitudinal window
    // bridges the decorative seams between adjacent planks.
    (2..=(limit * 2.).floor() as i32).filter_map(|tick| {
        let at = tick as f32 * 0.5;
        let mut extent = [f32::INFINITY, f32::NEG_INFINITY];
        for triangle in boards {
            for (a, b) in [(triangle[0], triangle[1]), (triangle[1], triangle[2]), (triangle[2], triangle[0])] {
                let [za, zb] = [depth(a), depth(b)];
                if zb == za || za.min(zb) > at + 0.15 || za.max(zb) < at - 0.15 { continue; }
                let along = ((at - za) / (zb - za)).clamp(0., 1.);
                let p = offset(a.lerp(b, along));
                extent[0] = extent[0].min(p);
                extent[1] = extent[1].max(p);
            }
        }
        let width = extent[1] - extent[0];
        (width >= 3.).then(|| JettySection {
            center: origin + forward * at + side * (0.5 * (extent[0] + extent[1])), width,
        })
    }).collect()
}

/// Height tolerance between the supporting board contacts of one Act III site.
const JETTY_SPREAD: f32 = 0.45;
/// A contact this close to the side of the boards may hang over the edge.
const JETTY_EDGE: f32 = 0.1;

/// How an Act III jetty site carries a grounded actor, strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum JettyFooting {
    /// Every planted contact rests on an original board.
    Footprint,
    /// The footprint is wider than the boards. Every contact over the board span rests
    /// on a board; the outer contacts overhang the sides as at the authored anchor.
    WideSpan,
    /// Very wide footprint over broken boards: the body origin rests on an original board
    /// and no supported contact stands above it.
    WideCentre,
}

impl JettyFooting {
    fn status(self) -> &'static str {
        match self {
            Self::Footprint => "Act III jetty centerline",
            Self::WideSpan => "Act III wide footprint on the jetty boards",
            Self::WideCentre => "Act III wide footprint on the jetty centre board",
        }
    }
}

/// Support for a grounded actor centred on one jetty cross section. Original boards only.
fn jetty_footing(section: &JettySection, feet: &[Vec2], side: Vec3, planks: &dyn Fn(Vec2) -> Option<f32>)
    -> Option<(f32, FootSupport, JettyFooting)>
{
    let centre = section.center;
    let all = sample_contacts(centre, feet, false, planks);
    if let Some(sample) = all.filter(|s| s.supported == s.expected && s.max - s.min <= JETTY_SPREAD) {
        return Some((sample.median, sample, JettyFooting::Footprint));
    }
    // Only a footprint wider than these boards may overhang them.
    let across = |foot: &Vec2| Vec3::new(foot.x, 0., foot.y).dot(side);
    let (lo, hi) = feet.iter().map(across).fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
    if feet.is_empty() || hi - lo <= section.width { return None; }
    let base = planks(Vec2::new(centre.x, centre.z))?;
    let inner: Vec<Vec2> = feet.iter().copied().filter(|foot| across(foot).abs() <= 0.5 * section.width - JETTY_EDGE).collect();
    if !inner.is_empty() && let Some(sample) = sample_contacts(centre, &inner, false, planks)
        .filter(|s| s.supported == s.expected && s.max - s.min <= JETTY_SPREAD && (s.median - base).abs() <= JETTY_SPREAD)
    {
        let supported = all.map_or(sample.supported, |all| all.supported);
        return Some((sample.median, FootSupport { supported, expected: feet.len(), ..sample }, JettyFooting::WideSpan));
    }
    // No supported contact may stand inside a board above the resting height.
    let (min, max, supported) = all.map_or((base, base, 0), |all| (all.min.min(base), all.max.max(base), all.supported));
    (max - base <= JETTY_SPREAD).then_some((base,
        FootSupport { min, median: base, max, supported, expected: feet.len() }, JettyFooting::WideCentre))
}

/// Act III Auto placement on the original jetty boards with the original camera. The whole
/// actor must fit at every heading of its turn about `axis` (the planted origin by default),
/// so the score bounds the full turn. Sites are tried from the authored anchor deeper along
/// the jetty centerline; the strongest footing that fits wins, then the shallowest site.
/// Without any fitting site the best-framed supported site is used.
fn act3_jetty_site(viewpoint: &Viewpoint, floor: &ActorFloor, sections: &[JettySection], extent: (u32, u32),
    clear_x: f32, feet: Option<&[Vec2]>, body: &[[f32; 3]], transform: Mat4, axis: Option<Vec3>) -> ActorSite
{
    let original = Vec3::from_array(viewpoint.player);
    let lens = camera::authored_lens(3, viewpoint, extent, 0., 1., None);
    let turn = camera::turn_envelope_about(body, transform, axis.unwrap_or(Vec3::ZERO));
    let score = |anchor: Vec3, width: f32| {
        let points = turn.iter().map(|&p| anchor + Vec3::from_array(p));
        camera::framing_score(lens, points, [width, camera::FIT_EDGE])
    };
    let mut best = actor_site(viewpoint, original, original,
        feet.and_then(|feet| floor.contacts(original, feet, false)), "Act III original");
    let width = camera::FIT_EDGE * clear_x.clamp(0.1, 1.);
    let mut best_score = score(original, width);
    if best_score <= 1. { return best; }

    // Both actor types follow the board centerline. Only grounded actors
    // require original boards beneath their contact footprint.
    let planks = |p: Vec2| floor.jetty.iter().filter_map(|&triangle| support_at(p, triangle)).max_by(f32::total_cmp);
    let side = camera::horizontal_forward(viewpoint).cross(Vec3::Y);
    let candidates: Vec<(ActorSite, JettyFooting, f32)> = sections.iter().filter_map(|section| {
        let requested = section.center;
        let (anchor, support, footing, status) = if let Some(feet) = feet {
            let (height, support, footing) = jetty_footing(section, feet, side, &planks)?;
            (Vec3::new(requested.x, height, requested.z), Some(support), footing, footing.status())
        } else {
            (requested, None, JettyFooting::Footprint, "Act III flying jetty centerline")
        };
        let mut site = actor_site(viewpoint, anchor, requested, support, status);
        site.jetty_width = Some(section.width);
        Some((site, footing, score(anchor, width)))
    }).collect();
    if let Some((site, _, _)) = candidates.iter().filter(|candidate| candidate.2 <= 1.)
        .min_by_key(|candidate| candidate.1)
    {
        return *site;
    }
    for (site, _, fitted) in candidates {
        if fitted < best_score {
            best = site;
            best_score = fitted;
        }
    }
    if best.jetty_width.is_none() {
        best.status = if feet.is_some() { "Act III board support limit" } else { "Act III flying framing limit" };
    }
    best
}

/// Acts whose grounded actors stand on the visible stage geometry ([`ActorFloor::visible_footing`]).
pub(crate) fn visible_footing_act(act: u8) -> bool { matches!(act, 4 | 5) }

fn previous_anchor(act: u8, authored: [f32; 3], floor: &ActorFloor) -> Result<[f32; 3], String> {
    if act != 4 { return Ok(authored); }
    let [x, original_y, z] = authored;
    let point = Vec2::new(x, z);
    let support = floor.rubble.iter().filter_map(|&triangle| support_at(point, triangle)).max_by(f32::total_cmp);
    let y = support.ok_or("No original Act IV supporting rock at the character anchor")?.max(original_y);
    Ok([x, y, z])
}

fn support_at(point: Vec2, [a, b, c]: [Vec3; 3]) -> Option<f32> {
    let xz = |p: Vec3| Vec2::new(p.x, p.z);
    let (ab, ac, offset) = (xz(b - a), xz(c - a), point - xz(a));
    let area = ab.perp_dot(ac);
    if area.abs() < 1e-5 { return None; }
    let (u, v) = (offset.perp_dot(ac) / area, ab.perp_dot(offset) / area);
    (u >= -1e-4 && v >= -1e-4 && u + v <= 1.0001).then(|| a.y + u * (b.y - a.y) + v * (c.y - a.y))
}

struct StageAmbientOcclusion {
    quality: AoQuality,
    programs: Arc<AssaoPrograms>,
    bound: Option<StageAmbientOcclusionTargets>,
}

struct StageAmbientOcclusionTargets {
    hdr: wgpu::Texture,
    depth: wgpu::TextureView,
    ao: MapAssao,
}

impl StageAmbientOcclusion {
    fn prepare(root: &Path, device: &wgpu::Device) -> d2r_render::Result<Option<Self>> {
        let quality = AoQuality::from_env()?;
        if quality == AoQuality::Off {
            return Ok(None);
        }
        let programs = Arc::new(AssaoPrograms::prepare(root, &device.limits(), quality)?);
        Ok(Some(Self { quality, programs, bound: None }))
    }

    #[allow(clippy::too_many_arguments)]
    fn bind_and_encode(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder,
        root: &Path, hdr: &wgpu::Texture, normal: &wgpu::TextureView, depth: &wgpu::TextureView,
        projection: &[f32; 16], linear_depth_draws: impl FnOnce(&mut wgpu::CommandEncoder, d2r_render::map_assao::LinearDepthTarget<'_>)) -> d2r_render::Result<()>
    {
        if self.bound.as_ref().is_none_or(|bound| bound.hdr != *hdr || bound.depth != *depth) {
            let ao = MapAssao::new_shared(device, queue, root, self.quality,
                Some(self.programs.clone()), hdr, normal, depth, None)?;
            self.bound = Some(StageAmbientOcclusionTargets { hdr: hdr.clone(), depth: depth.clone(), ao });
        }
        self.bound.as_mut().expect("Act II AO targets bound").ao.encode_with_linear_depth(queue, encoder, projection, linear_depth_draws)
    }
}

struct Presentation {
    root: PathBuf,
    display_programs: Arc<display::DisplayPrograms>,
    atmosphere_programs: Arc<atmosphere::AtmospherePrograms>,
    targets: Option<PresentationTargets>,
}

struct PresentationTargets {
    hdr: wgpu::Texture,
    depth: wgpu::TextureView,
    display: display::MapDisplay,
    atmosphere: atmosphere::MapAtmosphere,
    shown: wgpu::TextureView,
}

impl Presentation {
    fn bind(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, hdr: &wgpu::Texture,
        depth: &wgpu::TextureView, lighting: &Lighting) -> Result<(), String> {
        let err = |e: d2r_render::Error| e.to_string();
        if self.targets.as_ref().is_none_or(|targets| targets.hdr != *hdr || targets.depth != *depth) {
            let extent = (hdr.width(), hdr.height());
            let input = display::DisplayInputs::load_at_with_profile(
                &self.root, extent, lighting.bloom, &lighting.grading_lut,
            ).map_err(err)?;
            let display = display::MapDisplay::new_preview(device, queue, &self.display_programs, &input, hdr).map_err(err)?;
            let atmosphere = atmosphere::MapAtmosphere::new(
                device, queue, &self.atmosphere_programs, depth, extent, display.bloom_scene.format(),
            ).map_err(err)?;
            let shown = display.output.create_view(&Default::default());
            self.targets = Some(PresentationTargets { hdr: hdr.clone(), depth: depth.clone(), display, atmosphere, shown });
        }
        Ok(())
    }

    fn encode(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder,
        hdr: &wgpu::Texture, depth: &wgpu::TextureView, frame: &AuthoredFrame,
        lighting: &Lighting, ordinal: u64) -> Result<wgpu::TextureView, String> {
        let err = |e: d2r_render::Error| e.to_string();
        self.bind(device, queue, hdr, depth, lighting)?;
        let targets = self.targets.as_mut().ok_or("Cinematic presentation targets")?;
        targets.atmosphere.update_at_depth_range(queue, &frame.view, &frame.projection, &lighting.fog,
            lighting.exposure, ordinal, SCENE_LINEAR_DEPTH_RANGE).map_err(err)?;
        if let Some((was, now)) = targets.display.sync_sharpening(queue) { // The live Sharpening row reaches the cached preview display
            println!("1245 LIVE Sharpening {was} -> {now} in the Bestiary cinematic display: final upsample CB4[1].z = {} (no DLSS SR here)", display::upsample_sharpen(now));
        }
        targets.display.encode_with_atmosphere(encoder, &targets.atmosphere).map_err(err)?;
        Ok(targets.shown.clone())
    }
}

const SCENE_LINEAR_DEPTH_RANGE: (f32, f32) = (0., 2048.);

/// Change the intermediate view-space convention without changing the
/// composed world-to-clip transform or the depth buffer.
/// The shared bank writers reflect this host basis back to the original shader
/// basis. The head light also uses it to put its source on the camera side.
fn host_camera(view: &[f32; 16], projection: &[f32; 16]) -> ([f32; 16], [f32; 16]) {
    let reflect = Mat4::from_scale(Vec3::new(1., 1., -1.));
    ((reflect * Mat4::from_cols_array(view)).to_cols_array(),
        (Mat4::from_cols_array(projection) * reflect).to_cols_array())
}

fn presentation_camera(act: u8, viewpoint: &Viewpoint, extent: (u32, u32)) -> ([f32; 16], [f32; 16]) {
    let (view, mut projection) = viewpoint.camera(extent);
    // The original Act II paving in the exposed bottom edge begins at 9.27 HD
    // with some tufts closer. Extend the depth clip without changing any of
    // the authored screen-space framing, orientation or actor placement.
    if act == 2 { projection[14] = 8.; }
    (view, projection)
}

enum Liquid {
    Water(d2r_render::map_water::WaterPass),
    Lava(d2r_render::map_lava::LavaPass),
}

impl Liquid {
    fn load(act: u8, root: &Path, device: &wgpu::Device, queue: &wgpu::Queue, scene: &WindowScene, key: [i32; 2]) -> Result<Option<Self>, String> {
        let technique = match act {
            3 => water_source::WATER,
            4 => d2r_render::map_lava::LAVA,
            _ => return Ok(None),
        };
        let places = water_source::forward_places(scene, [key], technique);
        if places.is_empty() { return Err(format!("Character-select Act {act} missing original {technique}")); }
        let samplers = env_gpu::original_sampler_table(root).map_err(|e| e.to_string())?;
        let liquid = if act == 3 {
            Self::Water(load_water(root, device, queue, &samplers, &places)?)
        } else {
            Self::Lava(crate::lava::load_original_lava(root, device, queue, &samplers, &places)?)
        };
        println!("906 Cinematic Act {act} bound {} original {technique} placements", places.len());
        Ok(Some(liquid))
    }
}

fn load_water(root: &Path, device: &wgpu::Device, queue: &wgpu::Queue, samplers: &[env_gpu::OriginalSampler],
    places: &[ForwardPlace]) -> Result<d2r_render::map_water::WaterPass, String>
{
    use d2r_render::map_water::{WaterPass, WaterPrograms};
    let shader_root = root.join(d2r_render::map_reflections::SHADER_SOURCE_ROOT);
    let mut shader = |path: &str| -> d2r_render::Result<Vec<u8>> { Ok(d2r_assets::gamefiles::read_under(&shader_root, path)?) };
    let err = |e: d2r_render::Error| e.to_string();
    let programs = WaterPrograms::prepare(&mut shader, &device.limits()).map_err(err)?;
    let models = ModelRoots::endless(root);
    let mut model = |path: &str| models.read(path).map_err(|e| d2r_render::Error::Invalid(e.0));
    WaterPass::load_with_field_statistics(device, queue, &programs, &mut model, samplers, places,
        d2r_render::formats::hdr_format(), d2r_render::formats::scene_normal_format(), false).map_err(err)
}

fn ensure_active(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) || d2r_assets::stop::requested() {
        return Err("Character-select stage request cancelled".into());
    }
    Ok(())
}

/// perfb PF3: a bound stage releases its window's CPU payload (ON); `0` keeps it (former behaviour, A/B).
fn stage_payload_release_switch(value: Option<&str>) -> bool {
    value != Some("0")
}

fn stage_payload_release() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = stage_payload_release_switch(std::env::var("D2R_BESTIARY_STAGE_PAYLOAD_RELEASE").ok().as_deref());
        println!("906 Bestiary stage payload release: {} (perfb PF3, AUTHORED host policy as the map's bank P3: a bound \
            stage window keeps only its payload-free token; D2R_BESTIARY_STAGE_PAYLOAD_RELEASE=0 keeps the CPU payload)",
            if on { "ON" } else { "OFF (D2R_BESTIARY_STAGE_PAYLOAD_RELEASE=0)" });
        on
    })
}

/// Releases the CPU payload of a fully bound stage window. The upload ledger keeps the payload-free
/// token (the window stays resident and checkable) and the stage's own world store drops its holds.
/// Returns (ledger source released, store windows released, store bytes released).
fn release_bound_stage_payload<Q: rt::RenderQueue>(uploads: &mut Uploads<Q>, world: &GeneratedWorld, key: &str)
    -> Result<(bool, usize, u64), String>
{
    let source = uploads.drop_source(key);
    let (windows, bytes) = world.release_payloads(&|_| false).map_err(|e| e.to_string())?;
    Ok((source, windows, bytes))
}

fn release_bound_stage_payload_logged<Q: rt::RenderQueue>(act: u8, uploads: &mut Uploads<Q>, world: &GeneratedWorld, key: &str) {
    if !stage_payload_release() {
        return;
    }
    let mib = |bytes: f64| bytes / (1u64 << 20) as f64;
    let heap = || mib(crate::HEAP.live.load(Ordering::Relaxed) as f64);
    let (before, at) = (heap(), Instant::now());
    match release_bound_stage_payload(uploads, world, key) {
        Ok((source, windows, bytes)) => println!(
            "906 Cinematic Act {act} released stage CPU payload in {:.1} ms: ledger source {source}, store {windows} window(s) \
             {:.1} MiB, process heap {before:.0} -> {:.0} MiB (all threads)",
            at.elapsed().as_secs_f64() * 1000., mib(bytes as f64), heap()),
        Err(error) => eprintln!("906 Cinematic Act {act} kept stage CPU payload: {error}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Receiver {
    Stage,
    PreviewActor,
    LevelEnemy,
}

impl Receiver {
    fn light_mask(self) -> u32 {
        match self { Self::Stage => 1, Self::PreviewActor => 5, Self::LevelEnemy => 9 }
    }
}

struct Lighting {
    rows: terrain::MapSetterRows,
    dark: f32,
    key_world: [f32; 3],
    sets: [Vec<env::SetLight>; 4],
    points: Vec<(u32, gpu_lights::WorldPointLight)>,
    spots: Vec<source::Light>,
    pad: PadLighting,
    fog: atmosphere::FogRecord,
    exposure: f32,
    bloom: [f32; 4],
    grading_lut: String,
}

/// The installed Act II character light rig is translated as one unit.
/// Capture mutes keep the authored slots and only zero the selected power.
#[derive(Clone, Copy, Default)]
pub(crate) struct PadLighting {
    displacement: Vec3,
    muted: [bool; 3],
}

impl PadLighting {
    pub(crate) fn for_actor(act: Option<u8>, automatic: bool, displacement: Vec3, experiment: Experiment) -> Self {
        let mut pad = Self::default();
        if act != Some(2) { return pad; }
        match experiment {
            Experiment::Act2Light(PadLightFixture::Fixed) => {}
            Experiment::Act2Light(PadLightFixture::MuteWarm) => pad.muted[0] = true,
            Experiment::Act2Light(PadLightFixture::MuteFill) => pad.muted[1] = true,
            Experiment::Act2Light(PadLightFixture::MuteFaux) => pad.muted[2] = true,
            Experiment::Act2Light(PadLightFixture::MuteRig) => pad.muted.fill(true),
            _ if automatic => pad.displacement = displacement,
            _ => {}
        }
        pad
    }
}

impl Lighting {
    fn load(root: &Path, source: &SceneSource) -> Result<Self, String> {
        let vp = &source.viewpoint;
        let err = |e: env::Error| e.to_string();
        let mut read = |path: &str| source::read(root, path).map_err(env::Error::Invalid);
        let biome_bytes = read(&source.biome).map_err(err)?;
        let biome = env::Biome::parse(&source.biome, &biome_bytes, &mut read).map_err(err)?;
        if !biome.cubemap.eq_ignore_ascii_case(&vp.ibl) {
            return Err(format!("Character-select Act {} has a distinct widget IBL: {}", source.act, vp.ibl));
        }
        let profile = env::VisualProfile::parse(&vp.profile, &read(&vp.profile).map_err(err)?).map_err(err)?;
        let fog = atmosphere::FogRecord::from_profile_fog(&profile.fog).map_err(|e| e.to_string())?;
        let exposure = env::exposure_scalar(profile.exposure_value);
        let bloom = profile.bloom;
        let grading_lut = profile.grading_lut.clone();
        let profiles = BTreeMap::from([(vp.profile.clone(), profile)]);
        let contexts = [env::Context { profile: vp.profile.clone(), w_a: 1., w_b: 1., is_box: false }];
        let flags = env::BoxFlags { global_lights: true, ibl: true };
        let blended = env::blend(&profiles, &contexts, flags).map_err(err)?;
        let sets = env::light_sets(&env::runtime_directionals(&profiles, &contexts, flags, None).map_err(err)?);
        let rows = env_gpu::setter_rows(&blended, &biome).map_err(|e| e.to_string())?;
        let points = source.points.iter().map(|light| {
            let value = &light.fields;
            let description = gpu_lights::PointLightDefinition { color: xyz(&value["color"]), power: scalar(value, "power"),
                radius: scalar(value, "radius"), attenuation: scalar(value, "attenuation"),
                diffuse_contribution: scalar(value, "diffuseContribution"), specular_contribution: scalar(value, "specularContribution") };
            let record = gpu_lights::point_light_record(light.placement.w_axis.truncate().to_array(), &description).map_err(|e| e.to_string())?;
            Ok((mask(value), gpu_lights::WorldPointLight { owner: gpu_lights::LightOwner::Object, label: light.entity.clone(), record }))
        }).collect::<Result<_, String>>()?;
        Ok(Self { rows, sets, dark: blended.character_shadow_darkness, fog, exposure, bloom, grading_lut,
            key_world: blended.key_world_direction().map(|v| v as f32), points, spots: source.spots.clone(),
            pad: PadLighting::default() })
    }

    fn directional_set(&self, receiver: Receiver) -> &[env::SetLight] {
        let set = match receiver {
            Receiver::Stage => 0,
            Receiver::PreviewActor if self.sets[1].is_empty() => 0,
            _ => env::light_set_for_mask(receiver.light_mask()),
        };
        &self.sets[set]
    }

    fn bank(&self, original: &[u8], frame: &AuthoredFrame, receiver: Receiver) -> d2r_render::Result<Vec<u8>> {
        let mut bank = standard::current_bank(original, frame, &self.rows)?;
        let rows = env_gpu::cb1_set_rows(self.directional_set(receiver), frame)?;
        bank[env_gpu::CB1_PS..env_gpu::CB1_PS + rows.len()].copy_from_slice(&rows);
        env_gpu::patch_character_darkness(&mut bank, self.dark)?;
        Ok(bank)
    }

    fn write<'a>(&self, queue: &wgpu::Queue, buffers: &[wgpu::Buffer; 3], view: &[f32; 16], receiver: Receiver,
        head: Option<gpu_lights::WorldPointLight>, transient: impl IntoIterator<Item = &'a gpu_lights::WorldPointLight>) -> Result<(), String> {
        let grid = self.grid(view, receiver, head, transient, buffers[2].size() as usize)?;
        queue.write_buffer(&buffers[0], 0, &grid.count.repeat(gpu_lights::TILE_COUNT));
        queue.write_buffer(&buffers[1], 0, &grid.grid.repeat(gpu_lights::TILE_COUNT));
        if !grid.data.is_empty() { queue.write_buffer(&buffers[2], 0, &grid.data); }
        Ok(())
    }

    fn grid<'a>(&self, view: &[f32; 16], receiver: Receiver, head: Option<gpu_lights::WorldPointLight>,
        transient: impl IntoIterator<Item = &'a gpu_lights::WorldPointLight>, bytes: usize) -> Result<gpu_lights::LightGrid, String> {
        let eligible = |mask| mask & receiver.light_mask() != 0;
        let mut points: Vec<_> = self.points.iter().filter(|(mask, _)| eligible(*mask)).map(|(_, p)| p.clone()).collect();
        let spot_view = Mat4::from_scale(Vec3::new(1., 1., -1.)) * Mat4::from_cols_array(view);
        let spots: Vec<_> = self.spots.iter().filter(|light| eligible(mask(&light.fields)))
            .map(|light| spot_record(light, spot_view, self.pad)).collect();
        let spot_bytes = spots.len() * 64;
        let point_capacity = (bytes.saturating_sub(spot_bytes) / gpu_lights::POINT_RECORD)
            .min((gpu_lights::GRID_BYTES / 4).saturating_sub(spots.len()));
        if spots.len() > 255 || points.len() > point_capacity || spot_bytes > bytes {
            return Err("Character-select authored lights exceed the original grid".into());
        }
        let extra = point_capacity - points.len();
        points.extend(head.into_iter().chain(transient.into_iter().cloned()).take(extra));
        let grid = gpu_lights::pack(&points, None, view).map_err(|e| e.to_string())?;
        let mut indices = grid.grid;
        let mut data = grid.data;
        data.truncate(points.len() * gpu_lights::POINT_RECORD);
        for (slot, spot) in spots.iter().enumerate() {
            let index = (points.len() + slot) * 4;
            indices[index..index + 4].copy_from_slice(&((data.len() / 16) as u32).to_le_bytes());
            data.extend_from_slice(spot);
        }
        let count = u32::from_le_bytes(grid.count) | ((spots.len() as u32) << 16);
        Ok(gpu_lights::LightGrid { count: count.to_le_bytes(), grid: indices, data })
    }
}

fn scalar(value: &serde_json::Value, key: &str) -> f32 { value[key].as_f64().unwrap_or_default() as f32 }
fn xyz(value: &serde_json::Value) -> [f32; 3] { ["x", "y", "z"].map(|key| scalar(value, key)) }
fn mask(value: &serde_json::Value) -> u32 { value["lightMask"].as_u64().unwrap_or_default() as u32 }

/// Original 64-byte cone record. Photometry, direction octahedron and UNORM
/// contributions follow the separately verified Spot writer. An unbound shadow
/// selector uses the original -1 sentinel.
fn spot_record(light: &source::Light, view: Mat4, pad: PadLighting) -> [u8; 64] {
    let value = &light.fields;
    let half = scalar(value, "angle").to_radians() * 0.5;
    let (sin, cos) = half.sin_cos();
    let mut power = scalar(value, "power") / (std::f32::consts::TAU * (1. - cos));
    let mut position = light.placement.w_axis.truncate();
    if let Some(slot) = scene_shadows::character_spot_slot(&light.entity) {
        if pad.displacement != Vec3::ZERO { position += pad.displacement; }
        if pad.muted[slot] { power = 0.; }
    }
    let origin = view.transform_point3(position);
    let direction = view.transform_vector3(light.placement.z_axis.truncate());
    let [mut x, mut y, z] = (direction / direction.abs().element_sum()).to_array();
    if z < 0. { [x, y] = [(1. - y.abs()) * x.signum(), (1. - x.abs()) * y.signum()]; }
    let snorm = |v: f32| (v.clamp(-1., 1.) * 32767.) as i16 as u16 as u32;
    let unorm = |v: f32| (v.clamp(0., 1.) * 65535.) as u32;
    let [r, g, b] = xyz(&value["color"]).map(|c| c * power);
    let f = f32::to_bits;
    let words = [f(origin.x), f(origin.y), f(origin.z), f(power), f(r), f(g), f(b), f(scalar(value, "distance")),
        u32::MAX, snorm(x) | (snorm(y) << 16), unorm(scalar(value, "diffuseContribution")) | (unorm(scalar(value, "specularContribution")) << 16),
        unorm(cos) | (unorm(cos) << 16), f(scalar(value, "attenuation")), f(sin), 0, 0];
    let mut bytes = [0; 64];
    for (dst, word) in bytes.chunks_exact_mut(4).zip(words) { dst.copy_from_slice(&word.to_le_bytes()); }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Upload fake with the real queue's ownership (bank_template P3 S2): the payload is held until the
    /// upload completes; the resident upload keeps only the payload-free token.
    struct TokenQueue;
    unsafe impl rt::RenderQueue for TokenQueue {
        type Pending = Option<d2r_map::renderer_prep::RendererPrepared>;
        type Resident = d2r_map::renderer_prep::PreparedToken;
        type Retiring = d2r_map::renderer_prep::PreparedToken;
        fn identity(&self) -> rt::QueueIdentity { rt::QueueIdentity { device_generation: 1, queue: 1 } }
        fn begin(&mut self, inputs: d2r_map::renderer_prep::RendererPrepared) -> rt::Result<Self::Pending> { Ok(Some(inputs)) }
        fn poll(&mut self, pending: &mut Self::Pending, budget: &mut UploadBudget) -> rt::Result<Option<Self::Resident>> {
            if !budget.try_chunk(16, Duration::from_nanos(1)) {
                return Ok(None);
            }
            Ok(pending.take().map(|source| source.token()))
        }
        fn coverage(&self, _: &[d2r_map::streaming::Window], _: &[(&d2r_map::streaming::Window, &Self::Resident)]) -> rt::Result<bool> { Ok(true) }
        fn begin_retire(&mut self, _: &d2r_map::streaming::Window, resident: &Self::Resident) -> rt::Result<Self::Retiring> { Ok(resident.clone()) }
        fn poll_retire(&mut self, _: &mut Self::Retiring) -> rt::Result<bool> { Ok(true) }
    }

    /// perfb PF3 CPU test. It uses the pinned native-host17 window bytes, as bank_template P3's token test does. A window prepared and uploaded with the Bestiary stage's driver limits and
    /// one-window ledger keeps its CPU payload in the ledger and the stage's world store. The bound-stage release
    /// frees at least the bank packet (the bin's counting allocator), keeps the window resident with a passing
    /// payload-free token, and finds nothing on a repeat. The switch reads `0` as off.
    #[test]
    #[ignore = "reads the pinned native-host owner rows outside git (D2R_WINDOW_FIXTURE_ROOT)"]
    fn bound_stage_release_frees_the_window_payload() -> Result<(), Box<dyn std::error::Error>> {
        assert!(stage_payload_release_switch(None) && stage_payload_release_switch(Some("1")) && !stage_payload_release_switch(Some("0")));
        type Any = Box<dyn std::error::Error>;
        let root = PathBuf::from(std::env::var("D2R_WINDOW_FIXTURE_ROOT").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/../../..").into()));
        let owner = root.join("artifacts/blood-moor-endless151/service52/native-host17/actual02/owner.json");
        assert!(owner.exists(), "pinned owner absent under {root:?}");
        let read = |p: &Path| -> Result<serde_json::Value, Any> { Ok(serde_json::from_slice(&std::fs::read(p)?)?) };
        let owner = read(&owner)?;
        let base = read(Path::new(owner["active"]["runtimeStorage"]["manifest"]["path"].as_str().ok_or("manifest")?))?;
        let row = &base["windows"]["224-16"];
        let item = |role: &str| row["inputs"].as_array().and_then(|a| a.iter().find(|i| i["role"] == role)).cloned().ok_or("role");
        let file = |v: &serde_json::Value| -> Result<Arc<[u8]>, Any> { Ok(std::fs::read(v.as_str().ok_or("path")?)?.into()) };
        let grass_runtime = file(&item("grass-runtime")?["reference"]["path"])?;
        let window = GeneratedWindow {
            key: d2r_map::generation::stream_source::WindowKey::parse("224-16")?,
            bank: file(&item("bank")?["provenance"]["sourcePacket"]["path"])?,
            foliage: file(&item("foliage")?["provenance"]["sourcePacket"]["path"])?,
            grass_input_label: Some(d2r_map::generation::stream_source::runtime_grass_input_label(&grass_runtime)?),
            grass_runtime: grass_runtime.into(),
            grass_input: file(&item("grass-input")?["reference"]["path"])?,
            source_wind: file(&item("source-wind")?["reference"]["path"])?,
            provenance: serde_json::json!({"test": "perfb PF3 stage payload release", "window": "224-16"}),
        };
        let bank_bytes = window.bank.len();
        let world = GeneratedWorld::new(&serde_json::json!({"test": "perfb PF3 stage payload release"}))?;
        let (key, row) = world.add_window(window)?;
        let mut source = GeneratedDriver::start(&world, 1, rt::Limits {
            windows: 1, completed: 1, total_row_bytes: 8 << 20, source_fact_cache_bytes: 32 << 20,
        })?;
        let mut uploads = Uploads::new(TokenQueue, 1)?;
        source.publish(1, vec![RequestedWindow { key: key.clone(), row: Arc::new(row), priority: Priority::Current }])?;
        let end = Instant::now() + Duration::from_secs(600);
        let handoff = loop {
            match source.poll()? {
                Some(Event::Prepared(handoff)) => break handoff,
                Some(Event::Failed { key, error }) => return Err(format!("{key}: {error}").into()),
                Some(Event::Stale { key }) => return Err(format!("{key} stale").into()),
                None if Instant::now() > end => return Err("prepare timeout".into()),
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        };
        uploads.begin(handoff)?;
        while uploads.resident_count() == 0 {
            uploads.pump(&mut UploadBudget::priming(Duration::from_millis(3), 20 << 20, 4 << 20)?)?;
        }
        // A bound domain reads the payload through the ledger, as TerrainWindow::bind does.
        let (_, assets, _) = uploads.resident(&key).ok_or("resident source")?;
        assert!(assets.packet(0)?.terrain().vertices().len() > 0);
        let held = crate::HEAP.live.load(Ordering::Relaxed) as i64;
        let (ledger, windows, store) = release_bound_stage_payload(&mut uploads, &world, &key)?;
        let freed = held - crate::HEAP.live.load(Ordering::Relaxed) as i64;
        println!("PF3STAGE bank packet {bank_bytes} B; release: ledger source {ledger}, store {windows} window(s) {store} B; heap freed {freed} B");
        assert!(ledger && windows == 1 && store >= bank_bytes as u64, "ledger source and store holds released");
        assert!(freed >= bank_bytes as i64, "the release frees at least the bank packet");
        assert!(uploads.resident(&key).is_none() && uploads.is_resident(&key) && uploads.sourceless(&key));
        let (_, token, _) = uploads.resident_token(&key).ok_or("resident token")?;
        token.check()?;
        assert_eq!(release_bound_stage_payload(&mut uploads, &world, &key)?, (false, 0, 0), "nothing left on a repeat");
        source.shutdown()?;
        Ok(())
    }

    /// A level floor with one tall rock under a toe: the actor steps off the rock onto the
    /// floor instead of being lifted onto it, and no contact sinks into either.
    #[test]
    fn visible_footing_steps_off_a_tall_rock() {
        let quad = |lo: Vec2, hi: Vec2, y: f32| [
            [Vec3::new(lo.x, y, lo.y), Vec3::new(hi.x, y, lo.y), Vec3::new(hi.x, y, hi.y)],
            [Vec3::new(lo.x, y, lo.y), Vec3::new(hi.x, y, hi.y), Vec3::new(lo.x, y, hi.y)],
        ];
        let mut floor = ActorFloor { visible_models: vec!["floor".into(), "rock".into()], ..Default::default() };
        floor.visible.extend(quad(Vec2::splat(-10.), Vec2::splat(10.), 0.5).map(|t| (t, 0)));
        floor.visible.extend(quad(Vec2::new(0.8, -0.3), Vec2::new(1.4, 0.3), 1.5).map(|t| (t, 1)));
        floor.index_visible();
        let feet = [Vec2::new(1., 0.), Vec2::new(-1., 0.), Vec2::new(0., 1.), Vec2::new(0., -1.)];
        let bounds = [Vec3::splat(-10.), Vec3::splat(10.)];
        let before = floor.visible_contacts(Vec2::ZERO, &feet).unwrap();
        assert_eq!(before[0].model, "rock");
        let (site, contacts) = floor.visible_footing(Vec3::new(0., 0.5, 0.), &feet, bounds).unwrap();
        assert!(contacts.iter().all(|contact| contact.model == "floor" && (site.y - contact.height).abs() < 1e-5), "{site:?} {contacts:?}");
        assert!(Vec2::new(site.x, site.z).length() <= FOOTING_RADIUS + 1e-4);
        // Nearest equivalent site: the shortest step that clears the rock.
        assert!((Vec2::new(site.x, site.z).length() - 0.25).abs() < 1e-4, "{site:?}");
        // Unclearable step: the rock stays under a toe and nothing penetrates it.
        let pinned = [Vec3::new(-0.05, -10., -0.05), Vec3::new(0.05, 10., 0.05)];
        let (site, contacts) = floor.visible_footing(Vec3::new(0., 0.5, 0.), &feet, pinned).unwrap();
        assert!(contacts.iter().all(|contact| contact.height <= site.y + 1e-5));
    }

    /// The installed Act V Camera3DWidget eye, angles and anchor over a level visible stage at 0.5 HD.
    fn synthetic_act5_stage() -> (Viewpoint, ActorFloor) {
        let view = Viewpoint {
            near: source::SOURCE_NEAR_HD,
            eye: [34., 4., -1258.5], yaw: -std::f32::consts::FRAC_PI_2, pitch: -1_f32.to_radians(), fov: 42_f32.to_radians(),
            player: [20., 0.5, -1258.5], player_yaw: 0.,
            scene_bounds: [Vec3::new(-60., 0., -1320.), Vec3::new(60., 20., -1200.)],
            player_bounds: [Vec3::new(10., 0., -1266.), Vec3::new(22., 10., -1251.)],
            profile: String::new(), ibl: String::new(),
        };
        let corner = |x: f32, z: f32| Vec3::new(x, 0.5, z);
        let mut floor = ActorFloor { visible_models: vec!["stage".into()], ..Default::default() };
        floor.visible.extend([[corner(0., -1300.), corner(40., -1300.), corner(40., -1220.)],
            [corner(0., -1300.), corner(40., -1220.), corner(0., -1220.)]].map(|t| (t, 0)));
        floor.index_visible();
        (view, floor)
    }

    /// A5.tall-boss-placement CPU test (synthetic stage, installed Act V lens values).
    #[test]
    fn act5_tall_actor_moves_deeper_onto_supported_stage() {
        let (view, floor) = synthetic_act5_stage();
        let extent = (1920, 1080);
        let clear_x = 0.45;
        let feet = [Vec2::new(0.6, 0.6), Vec2::new(-0.6, 0.6), Vec2::new(0.6, -0.6), Vec2::new(-0.6, -0.6)];
        let original = Vec3::from_array(view.player);
        let authored = actor_site(&view, original, original, None, "visible footing");
        let place = |height: f32, feet: Option<&[Vec2]>| {
            act5_deeper_site(&view, &floor, extent, clear_x, feet, &box_body(Vec3::ZERO, 1., height), Mat4::IDENTITY, authored)
        };
        let fits = |anchor: Vec3, height: f32| camera::fit_ticks(5, &view, extent, clear_x,
            box_body(Vec3::ZERO, 1., height).iter().map(|&p| anchor + Vec3::from_array(p))).is_ok();

        // An actor the 5 HD wheel range frames keeps the authored site.
        let ordinary = place(4., Some(&feet));
        assert_eq!((ordinary.anchor, ordinary.status), (authored.anchor, authored.status));

        // A taller one moves straight back to the nearest step where that range frames it.
        let tall = 11.;
        assert!(!fits(original, tall));
        let site = place(tall, Some(&feet));
        assert_eq!(site.status, "Act V deeper supported fit");
        assert!(site.anchor.x < original.x && site.anchor.z == original.z && (site.anchor.y - 0.5).abs() < 1e-5, "{:?}", site.anchor);
        assert!(fits(site.anchor, tall) && !fits(site.anchor + Vec3::X * 0.5, tall), "{:?}", site.anchor);
        assert_eq!(site.support.map(|s| (s.supported, s.expected)), Some((4, 4)));
        let hover = place(tall, None);
        assert_eq!((hover.status, hover.anchor), ("Act V deeper hover fit", site.anchor));

        // Nothing inside the player bounds frames it: the best-framed supported site, labelled.
        let giant = place(40., Some(&feet));
        assert_eq!(giant.status, "Act V framing limit");
        assert!((giant.anchor.x - view.player_bounds[0].x).abs() < 1e-4, "{:?}", giant.anchor);

        assert!(act5_floor_near_enabled(5, None) && act5_floor_near_enabled(5, Some("1")));
        assert!(!act5_floor_near_enabled(5, Some("0")) && !act5_floor_near_enabled(4, None));
    }

    /// A5.floor-clip-at-one-zoom and A5.tall-boss-placement on the installed Act V stage. The source
    /// 10 HD near plane meets the installed floor inside the frame; the host plane clears it at every
    /// wheel tick. Baal and Andariel each get a supported Act V site that the wheel range frames.
    #[test]
    #[ignore = "uses the installed Act V stage, Baal and Andariel"]
    fn installed_act5_floor_clears_the_near_plane_and_tall_bosses_fit() {
        use super::super::{cinematic_model, load_preview_actor, model_stance};
        let _ = d2r_assets::gamefiles::require();
        let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let scene = SceneSource::load(&root, 5).unwrap();
        let floor = installed_actor_floor(&root, &scene);
        let mut view = scene.viewpoint.clone();
        assert_eq!(view.near, source::SOURCE_NEAR_HD);
        let stage = floor.stage_floor();
        let (near, nearest) = camera::floor_clear_near(5, &view, &stage).expect("installed floor inside the source near plane");
        println!("A5NEAR terrain={} near={near:.3} nearest={nearest:.3}", floor.terrain.len());
        view.near = near;
        assert!(camera::floor_clear_near(5, &view, &stage).is_none());

        let extent = (1920, 1080);
        let clear_x = 0.45;
        let original = Vec3::from_array(previous_anchor(5, view.player, &floor).unwrap());
        for id in ["baalcrab", "andariel"] {
            let unit = load_preview_actor(&root, id, None, None, &wgpu::Limits::default()).unwrap();
            let neutral = unit.clip_aliases.get("neutral").map_or("neutral", String::as_str);
            let cloud = &unit.clouds[neutral];
            let stance = model_stance(unit.stance, false);
            let to_world = Mat4::from_cols_array(&cinematic_model(&unit.world0, stance, [0.; 3], view.player_yaw).unwrap())
                * Mat4::from_cols_array(&unit.world0).inverse();
            let feet: Vec<Vec2> = cloud.feet.iter().map(|offset| {
                let p = to_world.transform_vector3(Vec3::new(offset[0], 0., offset[1]));
                Vec2::new(p.x, p.z)
            }).collect();
            let authored = match floor.visible_footing(original, &feet, view.player_bounds) {
                Some((anchor, contacts)) => actor_site(&view, anchor, original, Some(contact_support(&contacts, feet.len())), "visible footing"),
                None => actor_site(&view, original, original, None, "original anchor"),
            };
            let points = |anchor: Vec3| cloud.envelope.iter().map(move |&p| anchor + to_world.transform_point3(Vec3::from_array(p)));
            let before = camera::fit_ticks(5, &view, extent, clear_x, points(authored.anchor));
            let site = act5_deeper_site(&view, &floor, extent, clear_x, Some(&feet), &cloud.envelope, to_world, authored);
            let after = camera::fit_ticks(5, &view, extent, clear_x, points(site.anchor));
            println!("A5TALL id={id} authored={:?} fit={before:?} site={:?} status={} back={:.2} HD fit={after:?} support={:?}",
                authored.anchor, site.anchor, site.status, (authored.anchor - site.anchor).dot(camera::horizontal_forward(&view)),
                site.support.map(|s| (s.min, s.max, s.supported, s.expected)));
            assert!(after.is_ok(), "{id}: {after:?}");
            assert!(site.support.is_some_and(|s| s.supported == s.expected), "{id}");
        }
    }

    #[test]
    #[ignore = "reads installed stage lights, profiles, environment cubes and BRDF"]
    fn installed_duriel_timed_effects_scene_inputs() {
        use d2r_render::map_particles::particle_gpu::{lit_pages, T8_ELEMENTS};
        let game = d2r_assets::gamefiles::require();
        let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let check_cube = |path: &str| {
            let cube = bank_template::parse_dds(&game.read(path).unwrap()).unwrap();
            assert_eq!((cube.faces, cube.format), (6, 95), "{path}");
        };
        let brdf = bank_template::parse_dds(&game.read(bank_template::SPLITSUM_DDS).unwrap()).unwrap();
        assert_eq!((brdf.faces, brdf.format), (1, 10));
        check_cube(&bank_template::biome_cubemap(&game.read(bank_template::ACT1_OUTDOORS_BIOME).unwrap()).unwrap());
        for act in 1..=5 {
            let scene = SceneSource::load(&root, act).unwrap();
            let lighting = Lighting::load(&root, &scene).unwrap();
            check_cube(&scene.viewpoint.ibl);
            let (view, projection) = presentation_camera(act, &scene.viewpoint, (1920, 1080));
            let (view, projection) = host_camera(&view, &projection);
            let frame = AuthoredFrame { width: 1920, height: 1080, seconds: 0., view, projection };
            let base = bank_template::base_packet(&mut |path| game.read(path).map_err(|e| bank_template::Error(e.to_string())),
                &scene.biome, &scene.viewpoint.profile).unwrap();
            let original = d2r_render::map_actor::actor_source_bank(&base.cb, &d2r_animation::identity()).unwrap();
            let bank = lighting.bank(&original, &frame, Receiver::Stage).unwrap();
            let (_, cb1, _, cb10) = lit_pages(&bank).unwrap();
            assert_eq!(&cb10[..4], &lighting.exposure.to_le_bytes());
            assert_eq!(u32::from_le_bytes(cb1[..4].try_into().unwrap()) as usize, lighting.directional_set(Receiver::Stage).len());
            for row in [85, 86] { assert_eq!(cb10[row * 16 + 12..row * 16 + 16], [0; 4]); }
            let lights = lighting.grid(&view, Receiver::Stage, None, &[], terrain::LIGHT_BUFFER_BYTES[2] as usize).unwrap();
            assert_eq!(lights.grid.len(), gpu_lights::GRID_BYTES);
            assert!(lights.data.len().is_multiple_of(16) && lights.data.len() <= T8_ELEMENTS as usize * 16);
            println!("Duriel liquid Act {act} source exposure={} light_count_word={:#x} light_bytes={} volumes=off",
                lighting.exposure, u32::from_le_bytes(lights.count), lights.data.len());
        }
    }

    fn installed_actor_floor(root: &Path, source: &SceneSource) -> ActorFloor {
        let roots = ModelRoots::endless(root);
        let catalog = Arc::new(SourceCatalog::import_only(root, [0.; 3], roots.clone()));
        let scene = WindowScene::from_pieces(catalog, &[&source.scene]).unwrap();
        let key = [source.key.x as i32, source.key.z as i32];
        let terrain = scene.try_terrain(key).unwrap();
        let base = bank_template::base_packet(&mut |path| self::source::read(root, path).map_err(bank_template::Error),
            &source.biome, &source.viewpoint.profile).unwrap();
        let base = BasePacket::from_parts(base.cb, base.globals, base.count).unwrap();
        let header = |size: u32| {
            let mut bytes = b"D2TCGPU8".to_vec();
            bytes.extend(size.to_le_bytes());
            bytes.extend(size.to_le_bytes());
            Arc::<[u8]>::from(bytes)
        };
        let ring = packets::RingOutputs::resident(header(2304), header(2304), header(1152), header(1152), [[7; 32], [8; 32]]).unwrap();
        let (_, stats) = packets::packet::build_shared(packets::Family::Bank, &scene, &packets::Camera::source_fixture(),
            &base, &ring, key, &terrain).unwrap();
        ActorFloor::load(source.act, &roots, &stats.receipts, false, Some(source.viewpoint.player_bounds)).unwrap()
    }

    #[test]
    #[ignore = "requires installed flyers, neutral poses and original Act II/III scenes"]
    fn cinematic_flying_fit_preserves_hover_at_mid_neutral_extremes() {
        use super::super::{cinematic_model, load_preview_actor, model_stance, raw20_position, source_flying};
        use d2r_ui::bestiary::{Bestiary, CinematicCameraMode};
        d2r_assets::gamefiles::require();
        let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let mut bestiary = Bestiary::default();
        bestiary.wait_loaded().unwrap();
        let catalogue = bestiary.catalogue().unwrap();
        let scenes = [2, 3].map(|act| {
            let scene = SceneSource::load(&root, act).unwrap();
            let floor = installed_actor_floor(&root, &scene);
            let sections = jetty_sections(&scene.viewpoint, &floor.jetty);
            (scene, floor, sections)
        });
        assert!(!scenes[1].2.is_empty());
        let extent = (1920, 1080);
        let clear_x = 0.58;
        const SAMPLES: usize = 64;
        let mut naturally_fitting = [0; 2];
        for id in ["wraith1", "mosquito1", "foulcrow1", "batdemon1", "flyingscimitar"] {
            assert!(source_flying(catalogue, id));
            let unit = load_preview_actor(&root, id, None, None, &crate::scene::limits_dev()).unwrap();
            let neutral = unit.clip_aliases.get("neutral").map_or("neutral", String::as_str);
            let duration = unit.set.duration(neutral).unwrap();
            let body = &unit.clouds[neutral].envelope;
            let stance = model_stance(unit.stance, true);
            assert_eq!(stance[1], 0.);
            let samples: Vec<Vec<Vec3>> = (0..SAMPLES).map(|i| {
                let phase = i as f32 / SAMPLES as f32;
                let (rows, _) = unit.set.skin(neutral, duration * phase).unwrap();
                rows.iter().flat_map(|r| r.chunks_exact(20)).map(|v| Vec3::from_array(raw20_position(v))).collect()
            }).collect();
            assert!(samples.iter().all(|body| !body.is_empty()), "{id} requires a visible skinned body for this test");
            for (scene, floor, sections) in &scenes {
                let act = scene.act;
                let view = &scene.viewpoint;
                let original = Vec3::from_array(view.player);
                let raw_to_world = Mat4::from_cols_array(&cinematic_model(&unit.world0, stance, [0.; 3], view.player_yaw).unwrap());
                let envelope_to_world = raw_to_world * Mat4::from_cols_array(&unit.world0).inverse();
                let site = if act == 2 {
                    act2_paved_site(view, floor, extent, clear_x, None, body, envelope_to_world)
                } else {
                    act3_jetty_site(view, floor, sections, extent, clear_x, None, body, envelope_to_world, None)
                };
                let stock = camera::authored_lens(act, view, extent, 0., 1., None);
                let ticks = if act == 2 { 0 } else {
                    camera::initial_fit(act, view, extent, 0.45,
                        body.iter().map(|&p| site.anchor + envelope_to_world.transform_point3(Vec3::from_array(p))))
                };
                let (fitted, lens) = camera::controlled_camera(act, view, extent, CinematicCameraMode::Auto, ticks, 1., None, 0);
                let world = |p| raw_to_world.transform_point3(p);
                let side = camera::horizontal_forward(view).cross(Vec3::Y);
                let width = |v: &[Vec3]| {
                    let (lo, hi) = v.iter().map(|&p| world(p).dot(side)).fold((f32::INFINITY, f32::NEG_INFINITY),
                        |(lo, hi), p| (lo.min(p), hi.max(p)));
                    hi - lo
                };
                let widest = samples.iter().enumerate().map(|(i, body)| (i, width(body)))
                    .max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                let score = |camera, anchor: Vec3, phase: &[Vec3]| {
                    camera::framing_score(camera, phase.iter().map(|&p| anchor + world(p)), [1.; 2])
                };
                let original_worst = samples.iter().enumerate().map(|(i, body)| (i, score(stock, original, body)))
                    .max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                let worst_fit = samples.iter().map(|body| score(fitted, site.anchor, body)).fold(0., f32::max);
                let worst_panel = samples.iter().map(|body| camera::framing_score(fitted,
                    body.iter().map(|&p| site.anchor + world(p)), [clear_x, 1.])).fold(0., f32::max);
                let first_width = width(&samples[0]);
                println!("FLYFIT id={id} act={act} widest_phase={} widest_hd={:.5} phase0_hd={first_width:.5} worst_stock_phase={} worst_stock={:.5} fit={worst_fit:.5} panel={worst_panel:.5} anchor={:?} ticks={ticks}",
                    widest.0 as f32 / SAMPLES as f32, widest.1, original_worst.0 as f32 / SAMPLES as f32, original_worst.1, site.anchor);
                assert!(site.support.is_none());
                assert_eq!(site.anchor.y, original.y, "the original hover origin stays fixed");
                assert_eq!(fitted.matrices.1, stock.matrices.1);
                assert!(ticks <= lens.maximum_ticks && (act != 2 || ticks == 0));
                assert!(worst_fit <= 1., "{id} Act {act} actual mesh clipped at neutral extrema: {worst_fit}");
                if id == "wraith1" {
                    assert!(widest.0 > 0 && widest.1 > first_width, "Ghost has a wider mid-neutral pose");
                    assert!(original_worst.1 > 1. && site.anchor.x < original.x);
                    assert!(worst_panel <= 1., "Ghost Act {act} has wing vertices under the ordinary sidebars: {worst_panel}");
                }
                let stock_margin = if act == 2 { 0.92 } else { camera::FIT_EDGE };
                if original_worst.1 <= stock_margin {
                    assert_eq!(site.anchor, original, "{id} already fits at its authored spot");
                    assert_eq!(ticks, 0);
                    naturally_fitting[usize::from(act - 2)] += 1;
                }
                if site.anchor != original {
                    if act == 2 { assert_eq!(site.anchor.z, original.z); }
                    else { assert!(sections.iter().any(|section| section.center == site.anchor)); }
                }
            }
        }
        assert!(naturally_fitting.into_iter().all(|n| n > 0), "regression needs a naturally fitting flyer in each act");
    }

    #[test]
    fn cinematic_footprint_ignores_the_ridge_between_the_feet() {
        let base = [Vec3::new(-2., 0.5, -2.), Vec3::new(2., 0.5, -2.), Vec3::new(0., 0.5, 2.)];
        let ridge = [Vec3::new(-0.2, 1.3, -0.2), Vec3::new(0.2, 1.3, -0.2), Vec3::new(0., 1.3, 0.2)];
        let floor = ActorFloor { terrain: vec![base], rubble: vec![ridge], ..Default::default() };
        let feet = [Vec2::new(-0.6, 0.), Vec2::new(0.6, 0.)];
        let standing = floor.contacts(Vec3::ZERO, &feet, false).unwrap();
        assert_eq!((standing.median, standing.supported), (0.5, 2));
        let hovering = floor.contacts(Vec3::ZERO, &feet, true).unwrap();
        assert_eq!((hovering.median, hovering.supported), (1.3, 1));
    }

    /// A synthetic Act III jetty: the authored camera looks down -X at the actor anchor
    /// (66, 0.5, 110) over boards 3.5 HD wide that run 26 HD deeper.
    fn synthetic_act3_jetty(strips: &[[f32; 2]]) -> (Viewpoint, ActorFloor, Vec<JettySection>) {
        let view = Viewpoint {
            near: source::SOURCE_NEAR_HD,
            eye: [80., 4., 110.], yaw: -std::f32::consts::FRAC_PI_2, pitch: 0., fov: 42_f32.to_radians(),
            player: [66., 0.5, 110.], player_yaw: 0.,
            scene_bounds: [Vec3::new(-60., 0., 60.), Vec3::new(90., 20., 160.)],
            player_bounds: [Vec3::new(30., 0., 100.), Vec3::new(75., 10., 120.)],
            profile: String::new(), ibl: String::new(),
        };
        let jetty: Vec<[Vec3; 3]> = strips.iter().flat_map(|&[z0, z1]| {
            let corner = |x: f32, z: f32| Vec3::new(x, 0.5, z);
            [[corner(40., z0), corner(68., z0), corner(68., z1)], [corner(40., z0), corner(68., z1), corner(40., z1)]]
        }).collect();
        let sections = jetty_sections(&view, &jetty);
        (view, ActorFloor { jetty, ..Default::default() }, sections)
    }

    fn box_body(centre: Vec3, half: f32, height: f32) -> Vec<[f32; 3]> {
        (0..8).map(|i| [
            centre.x + if i & 1 == 0 { -half } else { half },
            if i & 2 == 0 { 0. } else { height },
            centre.z + if i & 4 == 0 { -half } else { half },
        ]).collect()
    }

    /// The actual body at every heading of a turn about `axis`, not the bounding polygon.
    fn fits_every_heading(view: &Viewpoint, extent: (u32, u32), clear_x: f32, anchor: Vec3, body: &[[f32; 3]], axis: Vec3) -> bool {
        let lens = camera::authored_lens(3, view, extent, 0., 1., None);
        (0..120).all(|step| {
            let turn = Mat4::from_rotation_y(step as f32 * std::f32::consts::TAU / 120.);
            let points = body.iter().map(|&p| anchor + axis + turn.transform_point3(Vec3::from_array(p) - axis));
            camera::framing_score(lens, points, [camera::FIT_EDGE * clear_x, camera::FIT_EDGE]) <= 1.
        })
    }

    #[test]
    fn act3_wide_footprint_moves_deeper_on_the_jetty_and_fits_every_heading() {
        let (view, floor, sections) = synthetic_act3_jetty(&[[108.25, 111.75]]);
        assert!(!sections.is_empty() && sections.iter().all(|section| (section.width - 3.5).abs() < 1e-3));
        let extent = (1920, 1080);
        let clear_x = 0.58; // Side panels shown.
        let original = Vec3::from_array(view.player);
        let tall = box_body(Vec3::ZERO, 3., 12.);
        // Duriel-like: the outer claws reach 2.6 HD to each side of a 3.5 HD jetty.
        let wide = [Vec2::new(0., -2.6), Vec2::new(0., 2.6), Vec2::new(-1.2, 0.), Vec2::new(1.2, 0.),
            Vec2::new(0.8, -1.), Vec2::new(-0.8, 1.)];
        // Every section rejects this footprint under the full-support rule.
        assert!(sections.iter().all(|section| sample_contacts(section.center, &wide, false, |p| {
            floor.jetty.iter().filter_map(|&triangle| support_at(p, triangle)).max_by(f32::total_cmp)
        }).is_none_or(|s| s.supported < s.expected)));
        assert!(!fits_every_heading(&view, extent, clear_x, original, &tall, Vec3::ZERO), "the authored anchor crops the head");

        let site = act3_jetty_site(&view, &floor, &sections, extent, clear_x, Some(&wide), &tall, Mat4::IDENTITY, None);
        assert_eq!(site.status, JettyFooting::WideSpan.status());
        assert!(sections.iter().any(|section| section.center == site.requested));
        assert_eq!(site.anchor.y, 0.5);
        assert!((site.anchor.z - 110.).abs() < 1e-3 && site.jetty_width.is_some_and(|width| (width - 3.5).abs() < 1e-3));
        assert!(site.anchor.x < original.x, "deeper along the jetty");
        let support = site.support.unwrap();
        assert_eq!((support.supported, support.expected, support.median), (4, 6, 0.5));
        assert!(fits_every_heading(&view, extent, clear_x, site.anchor, &tall, Vec3::ZERO));
        // The shallowest fitting section: the next one toward the camera crops at some heading.
        let shallower = site.anchor + Vec3::X * 0.5;
        assert!(!fits_every_heading(&view, extent, clear_x, shallower, &tall, Vec3::ZERO));

        // The same body with a planted-width footprint keeps the full-support rule and site.
        let narrow = [Vec2::new(-0.5, -0.5), Vec2::new(0.5, 0.5), Vec2::new(0.5, -0.5), Vec2::new(-0.5, 0.5)];
        let full = act3_jetty_site(&view, &floor, &sections, extent, clear_x, Some(&narrow), &tall, Mat4::IDENTITY, None);
        assert_eq!(full.status, JettyFooting::Footprint.status());
        assert_eq!(full.anchor, site.anchor);
        let support = full.support.unwrap();
        assert_eq!(support.supported, support.expected);

        // An actor that already fits at every heading keeps the authored anchor.
        let small = box_body(Vec3::ZERO, 0.5, 2.);
        let kept = act3_jetty_site(&view, &floor, &sections, extent, clear_x, Some(&narrow), &small, Mat4::IDENTITY, None);
        assert_eq!((kept.anchor, kept.status), (original, "Act III original"));
    }

    #[test]
    fn act3_wide_footprint_turns_about_its_body_axis() {
        let (view, floor, sections) = synthetic_act3_jetty(&[[108.25, 111.75]]);
        let extent = (1920, 1080);
        let clear_x = 0.58;
        // The body centre sits 2.5 HD toward the camera from the planted origin.
        let axis = Vec3::new(2.5, 0., 0.);
        let body = box_body(axis, 2.5, 12.);
        let wide = [Vec2::new(0., -2.6), Vec2::new(0., 2.6), Vec2::new(-1.2, 0.), Vec2::new(1.2, 0.)];
        let about_origin = act3_jetty_site(&view, &floor, &sections, extent, clear_x, Some(&wide), &body, Mat4::IDENTITY, None);
        assert!(!fits_every_heading(&view, extent, clear_x, about_origin.anchor, &body, axis),
            "an origin-centred bound understates this turn");
        let site = act3_jetty_site(&view, &floor, &sections, extent, clear_x, Some(&wide), &body, Mat4::IDENTITY, Some(axis));
        assert_eq!(site.status, JettyFooting::WideSpan.status());
        assert!(site.anchor.x < about_origin.anchor.x);
        assert!(fits_every_heading(&view, extent, clear_x, site.anchor, &body, axis));
    }

    #[test]
    fn act3_wide_footprint_over_broken_boards_rests_on_the_centre_board() {
        // Gaps between three strips lie under the inner diagonal contacts.
        let (view, floor, sections) = synthetic_act3_jetty(&[[108.25, 109.], [109.5, 110.5], [111., 111.75]]);
        assert!(sections.iter().all(|section| (section.width - 3.5).abs() < 1e-3 && (section.center.z - 110.).abs() < 1e-3));
        let extent = (1920, 1080);
        let clear_x = 0.58;
        let tall = box_body(Vec3::ZERO, 3., 12.);
        let wide = [Vec2::new(0., -2.6), Vec2::new(0., 2.6), Vec2::new(-1.2, 0.), Vec2::new(1.2, 0.),
            Vec2::new(0.8, -0.8), Vec2::new(-0.8, 0.8)];
        let site = act3_jetty_site(&view, &floor, &sections, extent, clear_x, Some(&wide), &tall, Mat4::IDENTITY, None);
        assert_eq!(site.status, JettyFooting::WideCentre.status());
        assert_eq!(site.anchor.y, 0.5);
        let support = site.support.unwrap();
        assert_eq!((support.supported, support.expected), (2, 6));
        assert!(fits_every_heading(&view, extent, clear_x, site.anchor, &tall, Vec3::ZERO));

        // A footprint no wider than the boards never overhangs them.
        let narrow = [Vec2::new(0., -0.8), Vec2::new(0., 0.8)];
        let held = act3_jetty_site(&view, &floor, &sections, extent, clear_x, Some(&narrow), &tall, Mat4::IDENTITY, None);
        assert_eq!((held.anchor, held.status), (Vec3::from_array(view.player), "Act III board support limit"));
    }

    #[test]
    #[ignore = "uses the installed Act III jetty boards, Duriel and ordinary grounded actors"]
    fn installed_act3_duriel_fits_every_heading_on_jetty_boards() {
        use super::super::{cinematic_model, load_preview_actor};

        d2r_assets::gamefiles::require();
        let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let source = SceneSource::load(&root, 3).unwrap();
        let floor = installed_actor_floor(&root, &source);
        let view = &source.viewpoint;
        let sections = jetty_sections(view, &floor.jetty);
        assert!(!sections.is_empty());
        let actors: Vec<_> = ["duriel", "fallen1", "sandraider1"].into_iter()
            .map(|actor| (actor, load_preview_actor(&root, actor, None, None, &wgpu::Limits::default()).unwrap())).collect();
        for extent in [(1920, 1080), (2000, 1334)] {
            for clear_x in [1., 0.58] {
                for (actor, loaded) in &actors {
                    let neutral = loaded.clip_aliases.get("neutral").map_or("neutral", String::as_str);
                    let bounds = &loaded.clouds[neutral];
                    let framed = cinematic_model(&loaded.world0, loaded.stance, [0.; 3], view.player_yaw).unwrap();
                    let transform = Mat4::from_cols_array(&framed) * Mat4::from_cols_array(&loaded.world0).inverse();
                    let feet: Vec<_> = bounds.feet.iter().map(|foot| {
                        let p = transform.transform_vector3(Vec3::new(foot[0], 0., foot[1]));
                        Vec2::new(p.x, p.z)
                    }).collect();
                    let axis = bounds.body.map(|axis| transform.transform_point3(Vec3::from_array(axis)));
                    let site = act3_jetty_site(view, &floor, &sections, extent, clear_x, Some(&feet), &bounds.envelope, transform, axis);
                    let envelope: Vec<[f32; 3]> = bounds.envelope.iter()
                        .map(|&p| transform.transform_point3(Vec3::from_array(p)).to_array()).collect();
                    let turning = fits_every_heading(view, extent, clear_x, site.anchor, &envelope, axis.unwrap_or(Vec3::ZERO));
                    println!("ACT3 {actor} extent={extent:?} clear_x={clear_x}: {} at {:?} width={:?} support={:?} every_heading={turning}",
                        site.status, site.anchor, site.jetty_width,
                        site.support.map(|s| (s.supported, s.expected, s.min, s.median, s.max)));
                    if *actor == "duriel" {
                        assert_ne!(site.status, "Act III board support limit", "Duriel needs an original board site");
                    }
                    assert!(turning, "{actor} clips at some heading on Act III at {extent:?}, clear_x {clear_x}");
                }
            }
        }
    }

    #[test]
    #[ignore = "uses the installed Act II paving and skinned actors"]
    fn cinematic_followup_act2_paved_sites_preserve_original_camera() {
        use super::super::{cinematic_model, load_preview_actor};

        d2r_assets::gamefiles::require();
        let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let source = SceneSource::load(&root, 2).unwrap();
        let floor = installed_actor_floor(&root, &source);
        let extent = (1920, 1080);
        let (view, projection) = presentation_camera(2, &source.viewpoint, extent);
        let clip = Mat4::from_cols_array(&projection) * Mat4::from_cols_array(&view);
        // Fire Eye is catalogue row sandraider3 and uses the sandraider1 HD rig.
        for actor in ["fallen1", "sandraider1", "baalcrab", "maggotqueen1"] {
            let loaded = load_preview_actor(&root, actor, None, None, &wgpu::Limits::default()).unwrap();
            let neutral = loaded.clip_aliases.get("neutral").map_or("neutral", String::as_str);
            let bounds = &loaded.clouds[neutral];
            let centered = cinematic_model(&loaded.world0, loaded.stance, [0.; 3], source.viewpoint.player_yaw).unwrap();
            let transform = Mat4::from_cols_array(&centered) * Mat4::from_cols_array(&loaded.world0).inverse();
            let feet: Vec<_> = bounds.feet.iter().map(|foot| {
                let p = transform.transform_vector3(Vec3::new(foot[0], 0., foot[1]));
                Vec2::new(p.x, p.z)
            }).collect();
            let site = act2_paved_site(&source.viewpoint, &floor, extent, 1., Some(&feet), &bounds.envelope, transform);
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = Vec3::splat(f32::NEG_INFINITY);
            for &p in &bounds.envelope {
                let h = clip * (site.anchor + transform.transform_point3(Vec3::from_array(p))).extend(1.);
                assert!(h.w >= projection[14]);
                let ndc = h.truncate() / h.w;
                min = min.min(ndc);
                max = max.max(ndc);
            }
            let foot = site.support.unwrap();
            println!("Act II {actor} {:?}: {} at {:?}; support {}/{} height {:.3}..{:.3}; NDC [{min:?}, {max:?}]",
                source.viewpoint.eye, site.status, site.anchor, foot.supported, foot.expected, foot.min, foot.max);
            assert_eq!(foot.supported, foot.expected);
            assert!(min.x >= -1. && max.x <= 1. && min.y >= -1. && max.y <= 1., "{actor} {min:?} {max:?}");
            assert_eq!(site.anchor.x == source.viewpoint.player[0], actor == "fallen1");
        }
    }

    #[test]
    #[ignore = "uses installed Diablo, Radament, Baal, Fallen and the original Act I terrain"]
    fn installed_act1_auto_fit_keeps_the_whole_actor_and_foreground_ray() {
        use super::super::{cinematic_model, load_preview_actor, model_stance};

        d2r_assets::gamefiles::require();
        let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let scene = SceneSource::load(&root, 1).unwrap();
        let floor = installed_actor_floor(&root, &scene);
        let source = &scene.viewpoint;
        assert!(!floor.terrain.is_empty());
        assert!(!floor.road_rocks.is_empty());
        for id in ["fallen1", "diablo", "radament", "baalcrab"] {
            let actor = load_preview_actor(&root, id, None, None, &wgpu::Limits::default()).unwrap();
            let stance = model_stance(actor.stance, false);
            let original = Mat4::from_cols_array(&actor.world0);
            let fitted = cinematic_model(&actor.world0, stance, [0.; 3], source.player_yaw).unwrap();
            let transform = Mat4::from_cols_array(&fitted) * original.inverse();
            let neutral = actor.clip_aliases.get("neutral").map_or("neutral", String::as_str);
            let feet = actor.clouds[neutral].feet.iter().map(|p| {
                let out = transform.transform_vector3(Vec3::new(p[0], 0., p[1]));
                Vec2::new(out.x, out.z)
            }).collect::<Vec<_>>();
            for requested in ["neutral", "attack1"] {
                let clip = actor.clip_aliases.get(requested).map_or(requested, String::as_str);
                let bounds = &actor.clouds[clip];
                for (extent, safe_x) in [((1920, 1080), 0.58333), ((1120, 630), 0.58177)] {
                    let fit_start = std::time::Instant::now();
                    let site = act1_supported_fit(source, &floor, extent, safe_x, Some(&feet), &bounds.envelope, transform)
                        .unwrap_or_else(|| panic!("{id} {clip} {extent:?} could not be fitted in original Act I"));
                    let fit_ms = fit_start.elapsed().as_secs_f64() * 1000.;
                    let lens = camera::authored_lens(1, source, extent, 0., 1., None);
                    let (authored_view, authored_projection) = presentation_camera(1, source, extent);
                    assert_eq!(lens.matrices, host_camera(&authored_view, &authored_projection));
                    let exact_visibility = |anchor: Vec3| feet.iter().all(|p| {
                        let ray = anchor + Vec3::new(p.x, 0.08, p.y) - lens.eye;
                        let near = lens.matrices.1[14] / ray.dot(lens.forward);
                        floor.road_rocks.iter().flat_map(|rock| &rock.triangles)
                            .all(|&triangle| !blocks_foot(lens.eye, ray, near, triangle))
                    });
                    assert_eq!(floor.road_feet_visible(lens, site.anchor, &feet), exact_visibility(site.anchor));
                    let expected_xz = match (id, requested) {
                        ("fallen1", _) => (36., 483.),
                        ("diablo", "neutral") => (2., 486.),
                        ("diablo", _) => (1.5, 486.),
                        ("radament", "neutral") => (30., 485.5),
                        ("radament", _) => (26., 484.),
                        ("baalcrab", "neutral") => (23., 485.5),
                        ("baalcrab", _) => (1., 486.),
                        _ => unreachable!(),
                    };
                    assert!((site.anchor.x - expected_xz.0).abs() < 1e-5 && site.anchor.z == expected_xz.1,
                        "{id} {clip} changed the qualified road placement to {:?}", site.anchor);
                    let previous = match (id, requested) {
                        ("diablo", "neutral") => Some([10.5, -0.3859462, 483.]),
                        ("diablo", "attack1") => Some([9.5, -0.37354767, 483.]),
                        ("radament", "attack1") => Some([26.5, -0.28778216, 483.]),
                        _ => None,
                    };
                    if let Some(previous) = previous {
                        let previous = Vec3::from_array(previous);
                        assert!(!exact_visibility(previous), "{id} {clip} previous rock occlusion");
                        assert_eq!(floor.road_feet_visible(lens, previous, &feet), exact_visibility(previous));
                    }
                    let points = camera::turn_envelope(&bounds.envelope, transform).into_iter()
                        .map(|p| site.anchor + Vec3::from_array(p));
                    let score = camera::framing_score(lens, points, [safe_x * camera::FIT_EDGE, camera::FIT_EDGE]);
                    println!("ACT1FIT {id} {clip} {extent:?} site={:?} support={:?} vfov={:.2} score={score:.5} fit_ms={fit_ms:.3}",
                        site.anchor, site.support.map(|s| (s.supported, s.expected, s.min, s.max)),
                        lens.vertical_fov.to_degrees());
                    assert!(score <= 1.00001, "{id} {clip} silhouette score={score}");
                    let [lo, hi] = source.scene_bounds;
                    assert!((lo.x..=hi.x).contains(&site.anchor.x) && (lo.z..=hi.z).contains(&site.anchor.z));
                    if site.anchor != Vec3::from_array(source.player) {
                        let contact = site.support.unwrap();
                        assert_eq!(contact.supported, contact.expected);
                        assert!((contact.median - site.anchor.y).abs() <= 1e-5);
                        assert!(floor.road_feet_visible(lens, site.anchor, &feet));
                        let unindexed = floor.contacts_on(site.requested, &feet, false, false, lo.y, source.player_bounds[1].y).unwrap();
                        assert_eq!((contact.min, contact.median, contact.max, contact.supported),
                            (unindexed.min, unindexed.median, unindexed.max, unindexed.supported));
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "uses installed Baal and Fallen meshes, animations and all five act cameras"]
    fn cinematic_test_baal_initial_fit_in_every_original_act() {
        use super::super::{cinematic_model, load_preview_actor, raw20_position};
        use d2r_ui::bestiary::{CINEMATIC_DOLLY_STEP_HD, CinematicCameraMode};

        let _ = d2r_assets::gamefiles::require();
        let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let baal = load_preview_actor(&root, "baalcrab", None, None, &wgpu::Limits::default()).unwrap();
        let fallen = load_preview_actor(&root, "fallen1", None, None, &wgpu::Limits::default()).unwrap();
        let neutral = baal.clip_aliases.get("neutral").map_or("neutral", String::as_str);
        let fallen_neutral = fallen.clip_aliases.get("neutral").map_or("neutral", String::as_str);
        let duration = baal.set.duration(neutral).unwrap();
        let meshes: Vec<Vec3> = (0..16).flat_map(|frame| {
            let (rows, _) = baal.set.skin(neutral, duration * frame as f32 / 16.).unwrap();
            rows.into_iter().flat_map(|chunk| {
                chunk.chunks_exact(20).map(|row| Vec3::from_array(raw20_position(row))).collect::<Vec<_>>()
            })
        }).collect();
        assert!(!meshes.is_empty());
        for act in 1..=5 {
            let scene = SceneSource::load(&root, act).unwrap();
            let src = &scene.viewpoint;
            let mut anchor = src.player;
            if act == 4 {
                // Same installed rubble contact value as the native Baal baseline receipt.
                anchor[1] = 0.60256684;
            }
            let world = Mat4::from_cols_array(&cinematic_model(&baal.world0, baal.stance, anchor, src.player_yaw).unwrap());
            let original = Mat4::from_cols_array(&baal.world0);
            let to_world = world * original.inverse();
            let envelope = baal.clouds[neutral].envelope.iter().map(|&p| to_world.transform_point3(Vec3::from_array(p)));
            let extent = (1920, 1080);
            let clear_x = 0.45;
            let fit = camera::initial_fit(act, src, extent, clear_x, envelope.clone());
            let lens_at = |ticks| camera::controlled_camera(act, src, extent, CinematicCameraMode::Auto, ticks, 1., None, 0);
            let (lens, readout) = lens_at(fit);
            assert_eq!(fit, readout.dolly_ticks);
            assert!((0..=readout.maximum_ticks).contains(&fit), "Act {act}: {fit}");
            let limits = |lens: camera::Camera| {
                let (view, projection) = lens.matrices;
                let m = Mat4::from_cols_array(&projection) * Mat4::from_cols_array(&view);
                (m, projection[14])
            };
            let (m, near) = limits(lens);
            let (prev, prev_near) = limits(lens_at(fit - 1).0);
            let inside = |m: Mat4, near: f32, p: Vec3| {
                let clip = m * p.extend(1.);
                clip.w >= near - 0.0001
                    && clip.x.abs() <= (clear_x * camera::FIT_EDGE + 0.0001) * clip.w
                    && clip.y.abs() <= (camera::FIT_EDGE + 0.0001) * clip.w
            };
            let fitted = envelope.clone().all(|p| inside(m, near, p));
            if fitted && fit > 0 {
                assert!(envelope.clone().any(|p| !inside(prev, prev_near, p)), "Act {act} minimal slider step");
            } else if !fitted {
                assert_eq!(fit, readout.maximum_ticks, "Act {act} must stop at the authored limit");
            }
            let mut max_ndc = [0_f32; 2];
            let mut min_depth = f32::INFINITY;
            for &p in &meshes {
                let clip = m * world.transform_point3(p).extend(1.);
                min_depth = min_depth.min(clip.w);
                max_ndc[0] = max_ndc[0].max(clip.x.abs() / clip.w);
                max_ndc[1] = max_ndc[1].max(clip.y.abs() / clip.w);
            }
            if fitted {
                assert!(min_depth >= near && max_ndc[0] < clear_x && max_ndc[1] < 1., "Act {act}: {max_ndc:?}, depth {min_depth}");
            }
            println!("Act {act} Baal +{} HD, fitted={fitted}, 16 neutral poses {max_ndc:?}, minimum depth {min_depth:.3}",
                fit as f32 * CINEMATIC_DOLLY_STEP_HD);

            let world = Mat4::from_cols_array(&cinematic_model(&fallen.world0, fallen.stance, src.player, src.player_yaw).unwrap());
            let to_world = world * Mat4::from_cols_array(&fallen.world0).inverse();
            let ordinary = fallen.clouds[fallen_neutral].envelope.iter().map(|&p| to_world.transform_point3(Vec3::from_array(p)));
            assert_eq!(camera::initial_fit(act, src, extent, clear_x, ordinary), 0, "Act {act} ordinary size");
        }
    }

    #[test]
    #[ignore = "uses installed character-select preset, widgets, prefabs and lights"]
    fn cinematic_installed_sources_use_all_five_original_cameras() {
        let _ = d2r_assets::gamefiles::require();
        let root = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let centers = [[36., 0.5, 483.], [66., 0.5, 110.], [9., 0.5, -313.5], [16., 0.5, -789.], [20., 0.5, -1258.5]];
        for (index, center) in centers.into_iter().enumerate() {
            let act = (index + 1) as u8;
            let source = SceneSource::load(&root, act).unwrap();
            assert_eq!(source.viewpoint.player, center);
            assert!((source.viewpoint.player_yaw - 75_f32.to_radians()).abs() < 1e-5);
            let (v, p) = source.viewpoint.camera((1920, 1080));
            assert!((v[2] - 0.9998477).abs() < 1e-6 && (v[8] + 1.).abs() < 1e-6);
            assert!((p[0] - 1.46536255).abs() < 1e-6 && (p[5] - 2.60508895).abs() < 1e-6);
            assert_eq!((p[11], p[14]), (-1., 10.));
            let (preview_view, preview_projection) = presentation_camera(act, &source.viewpoint, (1920, 1080));
            assert_eq!(preview_view, v);
            assert_eq!(preview_projection[..14], p[..14]);
            assert_eq!(preview_projection[14], if act == 2 { 8. } else { 10. });
            assert_eq!(preview_projection[15], p[15]);
            let (host_view, host_projection) = host_camera(&preview_view, &preview_projection);
            assert_eq!(terrain::depth_convention(&host_projection).unwrap(), terrain::DepthConvention::Reversed);
            let clip = |view, projection| Mat4::from_cols_array(projection) * Mat4::from_cols_array(view);
            assert_eq!(clip(&host_view, &host_projection), clip(&preview_view, &preview_projection));
            let toward_eye = Vec3::from_array(source.viewpoint.eye) - Vec3::from_array(center);
            let toward_light = Vec3::new(-host_view[2], -host_view[6], -host_view[10]);
            assert!(toward_eye.dot(toward_light) > 0.);
            let lighting = Lighting::load(&root, &source).unwrap();
            assert!(!lighting.spots.is_empty());
            assert!(!lighting.fog.volumetric() && lighting.fog.depth_fog_density > 0.);
            assert_eq!(lighting.grading_lut, "data/hd/env/lut/default.dds");
            assert_eq!(lighting.exposure, env::exposure_scalar(if act == 2 { 4.1 } else { 4. }));
            assert_eq!(lighting.directional_set(Receiver::Stage).len(), [1, 1, 1, 2, 1][index]);
            assert_eq!(lighting.directional_set(Receiver::PreviewActor).len(), [1, 1, 2, 2, 2][index]);
            let monster_names: Vec<_> = lighting.directional_set(Receiver::LevelEnemy).iter().map(|l| l.entity.as_str()).collect();
            let expected: &[&str] = match act {
                1 | 2 => &[],
                3 | 5 => &["monster_back_light", "monster_fill_light", "global_key_light"],
                4 => &["monster_back_light", "monster_fill_light"],
                _ => unreachable!(),
            };
            assert_eq!(monster_names, expected, "Act {act} monster directional set");
            assert!(source.scene.placements.len() > 50);
            let catalog = Arc::new(SourceCatalog::import_only(&root, [0.; 3], ModelRoots::endless(&root)));
            let scene = WindowScene::from_pieces(catalog, &[&source.scene]).unwrap();
            let key = [source.key.x as i32, source.key.z as i32];
            let terrain = scene.try_terrain(key).unwrap();
            assert!(!terrain.indices.is_empty(), "Act {act} has no original terrain in owner {key:?}");
            let roots = ModelRoots::endless(&root);
            let actor_anchor = if act == 4 {
                let base = bank_template::base_packet(&mut |path| source::read(&root, path).map_err(bank_template::Error),
                    &source.biome, &source.viewpoint.profile).unwrap();
                let base = BasePacket::from_parts(base.cb, base.globals, base.count).unwrap();
                let header = |size: u32| {
                    let mut bytes = b"D2TCGPU8".to_vec();
                    bytes.extend(size.to_le_bytes());
                    bytes.extend(size.to_le_bytes());
                    Arc::<[u8]>::from(bytes)
                };
                let ring = packets::RingOutputs::resident(header(2304), header(2304), header(1152), header(1152), [[7; 32], [8; 32]]).unwrap();
                let (_, stats) = packets::packet::build_shared(packets::Family::Bank, &scene, &packets::Camera::source_fixture(),
                    &base, &ring, key, &terrain).unwrap();
                previous_anchor(act, center, &ActorFloor::load(act, &roots, &stats.receipts, false, None).unwrap()).unwrap()
            } else {
                previous_anchor(act, center, &ActorFloor::default()).unwrap()
            };
            let expected_y = if act == 4 { 1.3115933 } else { center[1] };
            assert_eq!([actor_anchor[0], actor_anchor[2]], [center[0], center[2]], "Act {act}");
            assert!((actor_anchor[1] - expected_y).abs() < 0.002, "Act {act}: {actor_anchor:?}");

            for flying in [false, true] {
                let mesh_min = [0.1, if flying { 2.5 } else { -0.25 }, -0.3];
                let stance = super::super::model_stance(mesh_min, flying);
                let world = super::super::cinematic_model(&Mat4::IDENTITY.to_cols_array(), stance, actor_anchor,
                    source.viewpoint.player_yaw).unwrap();
                let landed = Mat4::from_cols_array(&world).transform_point3(Vec3::from_array(mesh_min));
                assert!((landed.x - center[0]).abs() < 1e-4 && (landed.z - center[2]).abs() < 1e-4);
                let offset = if flying { mesh_min[1] } else { 0. };
                assert!((landed.y - actor_anchor[1] - offset).abs() < 1e-4, "Act {act}, flying={flying}");
            }
        }
    }
}
