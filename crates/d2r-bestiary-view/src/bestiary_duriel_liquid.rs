//! Source packets for the ordinary Duriel death timeline's liquid billboards.
use super::{ActorSet, EffectInstance, EffectProgram, InstanceConfig, M4, Placement, capture, connected::SocketTrack, timed_fx};
use d2r_render::map_particles::liquid_billboard::{LiquidMaterial, LiquidPacket, LiquidPipeline, LiquidSources, LiquidTextureCache, ScreenColorRow, MAX_QUADS};
use std::{path::Path, sync::{Arc, Mutex}};
pub(super) use d2r_render::map_particles::liquid_billboard::LiquidBillboardParticle;

#[derive(Default)]
pub(in crate::bestiary_view) struct ProgramCache(Mutex<Option<Arc<LiquidProgram>>>);

impl ProgramCache {
    pub(super) fn load(&self, extracted: &Path) -> Result<Arc<LiquidProgram>, String> {
        let mut cached = self.0.lock().map_err(|_| "Duriel liquid source cache poisoned")?;
        if let Some(program) = &*cached { return Ok(program.clone()); }
        let program = Arc::new(LiquidProgram::load(extracted)?);
        *cached = Some(program.clone());
        Ok(program)
    }
}

pub(super) struct LiquidProgram {
    pub program: Arc<EffectProgram>,
    pub(super) sources: Result<LiquidSources, String>,
    inputs: [Input; 15],
}

#[derive(Clone, Copy)]
enum Input { Slot(usize), Constant([u32; 4]) }

const COLUMNS: [(u32, &str, u32); 15] = [
    (2, "", 1), (0, "", 33), (1, "", 31), (4, "", 33),
    (105, "Liquid.Roughness", 31), (102, "Liquid.NormalIntensity", 31),
    (101, "Liquid.SpeckleIntensity", 31), (106, "Liquid.CubemapIntensity", 31),
    (103, "Liquid.AlphaThreshold", 31), (104, "Liquid.LiquidHardness", 31),
    (108, "Liquid.EdgeControl", 31), (107, "Liquid.EdgeHardness", 31),
    (100, "Liquid.LiquidBaseUVScaleAndOffset", 34), (110, "Liquid.EdgeColor", 33),
    (109, "Liquid.CenterColor", 33),
];

impl LiquidProgram {
    pub fn load(extracted: &Path) -> Result<Self, String> {
        let bytes = d2r_assets::gamefiles::read_under(extracted, timed_fx::DURIEL_GUSH).map_err(|e| e.to_string())?;
        let program = Arc::new(EffectProgram::bind(&bytes).map_err(|e| e.to_string())?);
        let model = program.model();
        let layer = program.layers.get(2).filter(|l| l.renderers.len() == 1)
            .ok_or("missing Duriel liquid renderer 2/0")?;
        let renderer = model.objects.iter().find(|o| o.uid_string() == layer.source_uid)
            .and_then(|cache| cache.links("Renderers").first().and_then(|&uid| model.object(uid)));
        if renderer.is_none_or(|r| r.string("FeatureSetPath") != "vfx/materials/Diablo_Liquid.pkma")
            || !program.unresolved_functions.is_empty()
        {
            return Err(format!("unsupported Duriel liquid program (unresolved callbacks {:?})", program.unresolved_functions));
        }
        let plans = capture::plan(&program).map_err(|e| e.to_string())?;
        let mut inputs = [Input::Constant([0; 4]); COLUMNS.len()];
        for (binding, (semantic, name, ty)) in inputs.iter_mut().zip(COLUMNS) {
            let plan = plans[2].inputs.iter().find(|p|
                p.renderer == 0 && p.semantic == semantic && p.name == name && p.native_type == ty);
            *binding = plan.and_then(|p| p.slot.map(|s| Input::Slot(usize::from(s))).or(p.constant.map(Input::Constant)))
                .ok_or_else(|| format!("unbound Duriel liquid renderer input {semantic} {name} (type {ty})"))?;
        }
        // The VM remains available for socket diagnostics if the renderer source fails to load.
        let sources = d2r_assets::source::ExtractedFolder::new(extracted).map_err(|e| e.to_string())
            .and_then(|mut assets| LiquidSources::load(&mut assets).map_err(|e| e.to_string()));
        Ok(Self { program, sources, inputs })
    }

    pub fn instance(&self) -> Result<EffectInstance, String> {
        EffectInstance::new(self.program.clone(), InstanceConfig {
            native_axes: true, no_scene_hit: true, ..InstanceConfig::default()
        }).map_err(|e| e.0)
    }
}

pub(super) struct LiquidEvent {
    pub schedule: Placement,
    pub sockets: SocketTrack,
}

impl LiquidEvent {
    pub fn load(actor: &ActorSet, event: &Placement) -> Result<Self, String> {
        let pair = event.connection.as_ref().ok_or("missing Duriel connected sockets")?;
        let index = actor.bone_names().iter().position(|n| n.eq_ignore_ascii_case(&event.bone))
            .ok_or_else(|| format!("unbound source socket {}", event.bone))?;
        let sockets = SocketTrack::sample(actor, &pair.clip, event, index, &pair.target)?;
        Ok(Self { schedule: event.clone(), sockets })
    }
}

pub(super) struct LiquidBank {
    pub material: Arc<LiquidProgram>,
    pub events: Vec<LiquidEvent>,
}

#[derive(Default)]
pub(super) struct LiquidFrame {
    pub world: M4,
    pub rows: Vec<LiquidBillboardParticle>,
}

impl LiquidFrame {
    pub fn sample(&mut self, material: &LiquidProgram, event: &LiquidEvent, inst: &mut EffectInstance,
        elapsed: f64, world: &M4, view: &M4) -> Result<(), String> {
        self.rows.clear();
        let Some(due) = event.schedule.due(elapsed) else { return Ok(()) };
        if inst.stopped_and_drained() { return Ok(()); }
        self.world = event.sockets.advance(inst, world, view, due)?;
        let pool = &inst.pools[2];
        for (p, particle) in pool.particles.iter().enumerate().filter(|(_, p)| !p.is_dead()) {
            let ext = &pool.ext[p * pool.ext_count..(p + 1) * pool.ext_count];
            let mut fields = [[0u32; 4]; COLUMNS.len()];
            for (field, input) in fields.iter_mut().zip(material.inputs) {
                *field = match input {
                    Input::Slot(s) => ext.get(s).ok_or("missing live Duriel liquid slot")?.l,
                    Input::Constant(words) => words,
                };
            }
            let [enabled, pos, size, axis, roughness, normal, speckle, cubemap, alpha, hardness,
                edge, edge_hardness, uv, edge_color, center_color] = fields;
            if enabled[0] == 0 { continue; }
            let xyz = |v: [u32; 4]| [v[0], v[1], v[2]].map(f32::from_bits);
            let scalar = |v: [u32; 4]| f32::from_bits(v[0]);
            self.rows.push(LiquidBillboardParticle {
                position: xyz(pos), size: scalar(size), axis0: xyz(axis), roughness: scalar(roughness),
                normal_intensity: scalar(normal), speckle_intensity: scalar(speckle),
                cubemap_intensity: scalar(cubemap), alpha_threshold: scalar(alpha),
                liquid_hardness: scalar(hardness), edge_control: scalar(edge), edge_hardness: scalar(edge_hardness),
                base_uv_scale_and_offset: uv.map(f32::from_bits), edge_color: xyz(edge_color), center_color: xyz(center_color),
                mask_distort: [0.; 5],
                plane5: None,
            });
        }
        Ok(())
    }
}

pub(super) fn packets<'a>(
    rows: &'a [LiquidBillboardParticle], world: &'a M4, view: &'a M4, projection: &'a M4, material: &'a LiquidMaterial,
) -> impl Iterator<Item = Result<LiquidPacket, String>> + 'a {
    rows.chunks(MAX_QUADS).map(|chunk| {
        LiquidPacket::build(chunk, world, view, projection, material).map_err(|e| e.to_string())?
            .ok_or_else(|| "empty populated liquid chunk".into())
    })
}

/// Both mouth layers share a clock and the same vertex format, but each
/// renderer owns a different liquid mask and normal map.
pub(super) fn mouth_packets<'a>(
    rows: &'a [ScreenColorRow], world: &'a M4, view: &'a M4, projection: &'a M4, material: &'a LiquidMaterial,
) -> impl Iterator<Item = Result<LiquidPacket, String>> + 'a {
    rows.chunks(MAX_QUADS).map(|chunk| {
        LiquidPacket::screen_color(chunk, world, view, projection, material).map_err(|e| e.to_string())?
            .ok_or_else(|| "empty mouth liquid packet".into())
    })
}

impl Receiver {
    fn encode_mouth(
        &mut self, root: &Path, encoder: &mut wgpu::CommandEncoder, view: &super::PreviewFrame<'_>,
        fx: &super::EffectsGpu, stats: &mut super::ParticleGpuStats, ui_frame: u64, trace: bool,
        sources: [&LiquidSources; 2], playback: &super::socket_records::Playback,
    ) -> Result<Option<wgpu::TextureView>, String> {
        if playback.mouth.iter().all(Vec::is_empty) { return fx.encode(encoder, view, stats); }
        let camera = view.authored;
        let err = |e: d2r_render::Error| e.to_string();
        let compare = d2r_render::map_terrain::depth_convention(&camera.projection).map_err(err)?.compare();
        let pipelines = match &mut self.mouth {
            Some((prior, pipelines)) if *prior == compare => pipelines,
            slot => {
                let mut textures = LiquidTextureCache::default();
                let mut load = |source: &LiquidSources| LiquidPipeline::new_shared(view.device, view.queue, root, source,
                    d2r_render::map_terrain::scene_depth_format(), compare, &mut textures).map_err(err);
                &mut slot.insert((compare, [load(sources[0])?, load(sources[1])?])).1
            }
        };
        let lighting = view.lighting.as_ref().ok_or("mouth liquid missing scene lighting")?;
        let [(_, environment), (_, brdf)] = lighting.images;
        let aa = if crate::sr::mode().is_some() { 0 } else {
            d2r_render::map_smaa::AaMode::from_env().map_err(err)?.setting()
        };
        let mut batches = Vec::new();
        for (i, rows) in playback.mouth.iter().enumerate().filter(|(_, rows)| !rows.is_empty()) {
            let pipeline = &pipelines[i];
            let material = sources[i].full_resolution_material(aa).map_err(err)?;
            let bindings = pipeline.prepare_frame(view.device, lighting.bank, lighting.lights,
                environment, brdf, None, &material).map_err(err)?;
            let draws = mouth_packets(rows, &playback.frame.world, &camera.view, &camera.projection, &material)
                .map(|packet| pipeline.prepare_draw(view.device, &packet?).map_err(err))
                .collect::<Result<Vec<_>, String>>()?;
            batches.push((i, bindings, draws));
        }
        fx.gpu.encode_preview_weighted(encoder, view.hdr, view.hdr_view, view.depth, stats, &mut |pass| {
            let mut commands = 0;
            for (i, bindings, draws) in &batches {
                for draw in draws {
                    let counts = pipelines[*i].encode(pass, bindings, draw);
                    commands += 1;
                    if trace {
                        println!("906 Bestiary mouth liquid ui_frame={ui_frame} layer={} tick={} quads={} indices={}",
                            sources[*i].at.0, playback.instance.frame, counts.quads, counts.indices);
                    }
                }
            }
            commands
        }).map_err(err)
    }
}

/// A page shares the original material pipeline across placements, replays and stages.
#[derive(Default)]
pub(in crate::bestiary_view) struct Receiver {
    pipeline: Option<(wgpu::CompareFunction, &'static str, LiquidPipeline)>,
    mouth: Option<(wgpu::CompareFunction, [LiquidPipeline; 2])>,
}

impl Receiver {
    pub(in crate::bestiary_view) fn encode(
        &mut self, root: &Path, encoder: &mut wgpu::CommandEncoder, view: &super::PreviewFrame<'_>,
        fx: &super::EffectsGpu, effects: &super::PreparedEffects, stats: &mut super::ParticleGpuStats,
        ui_frame: u64, trace: bool,
    ) -> Result<Option<wgpu::TextureView>, String> {
        if let (Some(sources), Some(playback)) = (effects.socket_source.as_ref().and_then(|s| s.mouth_materials()), &fx.socket_playback) {
            return self.encode_mouth(root, encoder, view, fx, stats, ui_frame, trace, sources, playback);
        }
        if fx.liquid_draws().next().is_none() { return fx.encode(encoder, view, stats); }

        let camera = view.authored;
        let err = |e: d2r_render::Error| e.to_string();
        let result = (|| {
            // Duriel and Scarab use different original materials. Never reuse
            // the previous selection's pipeline solely because depth matches.
            let (label, sources) = if let Some(bank) = &effects.liquid {
                ("Duriel", bank.material.sources.as_ref().map_err(Clone::clone)?)
            } else {
                ("Scarab", effects.socket_source.as_ref().and_then(|s| s.material()).ok_or("missing socket liquid material")?)
            };
            let compare = d2r_render::map_terrain::depth_convention(&camera.projection).map_err(err)?.compare();
            let pipeline = match &mut self.pipeline {
                Some((prior, key, pipeline)) if *prior == compare && *key == label => pipeline,
                slot => &mut slot.insert((compare, label, LiquidPipeline::new(view.device, view.queue, root, sources,
                    d2r_render::map_terrain::scene_depth_format(), compare).map_err(err)?)).2,
            };
            let lighting = view.lighting.as_ref().ok_or("liquid missing current scene lighting")?;
            let aa = if crate::sr::mode().is_some() { 0 } else {
                d2r_render::map_smaa::AaMode::from_env().map_err(err)?.setting()
            };
            let material = sources.full_resolution_material(aa).map_err(err)?;
            let [(_, environment), (_, brdf)] = lighting.images;
            let bindings = pipeline.prepare_frame(view.device, lighting.bank, lighting.lights,
                environment, brdf, None, &material).map_err(err)?;
            let mut events = Vec::new();
            for (placement, world, rows) in fx.liquid_draws() {
                let draws = packets(rows, world, &camera.view, &camera.projection, &material)
                    .map(|packet| pipeline.prepare_draw(view.device, &packet?).map_err(err))
                    .collect::<Result<Vec<_>, String>>()
                    .map_err(|reason| format!("{label} liquid placement {placement}: {reason}"))?;
                events.push((placement, draws));
            }
            let mut receipts = Vec::with_capacity(events.len());
            let transmission = fx.gpu.encode_preview_weighted(encoder, view.hdr, view.hdr_view, view.depth, stats,
                &mut |pass| {
                    let mut commands = 0;
                    for (placement, draws) in &events {
                        let mut quads = 0;
                        let mut indices = 0;
                        for draw in draws {
                            let counts = pipeline.encode(pass, &bindings, draw);
                            quads += counts.quads;
                            indices += counts.indices;
                            commands += 1;
                        }
                        receipts.push((*placement, quads, indices));
                    }
                    commands
                }).map_err(err)?;
            if trace {
                for (placement, particles, indices) in receipts {
                    println!("906 Bestiary {label} liquid draw ui_frame={ui_frame} placement={placement} particles={particles} refused=0 indices={indices}");
                }
            }
            Ok(transmission)
        })();
        if trace && result.is_err() {
            let label = if effects.liquid.is_some() { "Duriel" } else { "Scarab" };
            for (placement, _, _) in fx.liquid_draws() {
                println!("906 Bestiary {label} liquid draw ui_frame={ui_frame} placement={placement} particles=0 refused=1");
            }
        }
        result
    }
}
