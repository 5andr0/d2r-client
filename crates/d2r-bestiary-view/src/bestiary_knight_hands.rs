//! Installed hand attachments, advanced and drawn through the original particle renderer.

use std::{path::Path, sync::Arc};

use glam::{Mat4, Vec3};
use d2r_assets::prepared::{self, Inputs, Outputs, Preparer};
use d2r_particles::pvm::{EffectInstance, EffectProgram, InstanceConfig, runtime::{RuntimeError, ViewInput}};
use d2r_render::map_actor::ActorSet;
use d2r_render::map_particles::{ParticleDraw, ParticleEffect, ParticleInstance, M4, ParticleStreamer, mat};
use d2r_render::map_particles::live_skull::enabled;
use d2r_render::map_particles::native_particles::NativeEffect;
use d2r_render::prepared::packaging::{self, SimulationHost, EffectSimulation};

use super::super::Hand;

#[path = "bestiary_knight_hands/clock.rs"]
mod clock;

struct HandPackage<'a> {
    source: &'a str,
    source_view: bool,
}

struct HandViewCapture;

impl EffectSimulation for HandViewCapture {
    fn instance(&self, program: Arc<EffectProgram>) -> Result<EffectInstance, String> {
        EffectInstance::new_with_source_scene_view(program, InstanceConfig::default()).map_err(|error| error.0)
    }

    fn tick_frame(&self, inst: &mut EffectInstance, frame: usize) -> Result<(), RuntimeError> {
        // Packet sizing only. The live effect receives its actual bone, root and current View.
        let eye = if frame % 2 == 0 { Vec3::new(16.0, 24.0, -30.0) } else { Vec3::new(-12.0, 12.0, -19.0) };
        let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y).to_cols_array();
        inst.tick_with_source_scene_view(1.0 / 60.0, ViewInput { view })
    }

    fn label(&self) -> String { "explicit two-view sizing at 60 Hz, strict installed scene side".into() }
}

impl Preparer for HandPackage<'_> {
    fn kind(&self) -> String {
        "bestiary-knight-hand".into()
    }

    fn version(&self) -> u32 {
        1
    }

    fn label(&self) -> String {
        self.source.into()
    }

    fn params(&self) -> Vec<u8> {
        let mut params = if self.source_view {
            format!("{} / 180 source capture frames / original Lit and soft variants / {}", self.source, HandViewCapture.label()).into_bytes()
        } else {
            format!("{} / 90 source capture frames / original Lit and soft variants / no reference stubs", self.source).into_bytes()
        };
        params.extend_from_slice(d2r_render::prepared::packaging::pack_rev_tag().as_bytes()); // Native vector field / soft ribbon pair (empty when both are off)
        params
    }

    fn prepare(&self, input: &Inputs, output: &mut Outputs) -> d2r_assets::Result<()> {
        let session = packaging::Session::new(input, "bestiary-knight-hand")?;
        let spec = packaging::EffectSpec {
            key: "hand".into(),
            source: self.source.into(),
            frames: if self.source_view { 180 } else { 90 },
            sim: InstanceConfig::default(),
            soft_ps: true,
            atlas_screen_aligned: false,
            lit: true,
            withhold_capsule_quads: false,
        };
        let options = packaging::PackOptions {
            host: self.source_view.then(|| SimulationHost(Arc::new(HandViewCapture))),
            axial_quads: true,
            painted_meshes: true,
            soft_all_records: true,
            default_mesh_adapter: true,
            ..Default::default()
        };
        packaging::pack_with(&session, &spec, &options, output)?;
        session.write_textures(output)
    }
}

pub(super) fn load(repo: &Path, source: &str) -> Result<Arc<NativeEffect>, String> {
    let root = repo.join(".local/extracted");
    let bytes = d2r_assets::gamefiles::read_under(&root, source).map_err(|e| format!("{source}: {e}"))?;
    let program = EffectProgram::bind(&bytes).map_err(|e| format!("{source}: {e:?}"))?;
    let source_view = !program.reference_stubs.is_empty();
    if source_view {
        // Let the strict instance admit its exact callback inventory before attempting pack work.
        HandViewCapture.instance(Arc::new(program)).map_err(|e| format!("{source}: {e}"))?;
    }
    let effect = if packaging::direct::bestiary_direct_pvm_on() {
        let session = packaging::direct::DirectSession::shared(&root).map_err(|e| e.0)?;
        let spec = packaging::EffectSpec {
            key: "hand".into(),
            source: source.into(),
            frames: if source_view { 180 } else { 90 },
            sim: InstanceConfig::default(),
            soft_ps: true,
            atlas_screen_aligned: false,
            lit: true,
            withhold_capsule_quads: false,
        };
        let options = packaging::PackOptions {
            host: source_view.then(|| SimulationHost(Arc::new(HandViewCapture))),
            axial_quads: true,
            painted_meshes: true,
            soft_all_records: true,
            default_mesh_adapter: true,
            ..Default::default()
        };
        packaging::direct::bind_direct_effect_in(&session, &spec, &options, None, "bestiary-knight-hand")
            .map_err(|e| e.0)?
    } else {
        let cache = prepared::Cache::open(&prepared::default_dir(), prepared::mode()).map_err(|e| e.to_string())?;
        let input = prepared::source_or(vec![root.clone()]);
        let entry = cache.ensure(&HandPackage { source, source_view }, input.as_ref()).map_err(|e| e.to_string())?;
        ParticleEffect::load(source, &entry.dir.join("bundles/fx-hand"), &entry.dir).map_err(|e| e.to_string())?
    };
    NativeEffect::load(&root, effect).map(Arc::new).map_err(|e| e.to_string())
}

pub(super) struct ActiveHand {
    inst: EffectInstance,
    source: Arc<NativeEffect>,
    bone: usize,
    name: String,
    source_view: bool,
}

impl ActiveHand {
    pub(super) fn new(source: Arc<NativeEffect>, hand: &Hand, actor: &ActorSet) -> Result<Self, String> {
        if !hand.hard_kill {
            return Err(format!("{}: non-hard-kill hand attachment lifecycle unresolved", hand.program));
        }
        let bone = actor.bone_index(&hand.bone).ok_or_else(|| format!("{}: bone {:?} unavailable", hand.program, hand.bone))?;
        let source_view = !source.program.reference_stubs.is_empty();
        let inst = if source_view {
            HandViewCapture.instance(source.program.clone())?
        } else {
            EffectInstance::new(source.program.clone(), InstanceConfig::default()).map_err(|e| e.0)?
        };
        Ok(Self { inst, source, bone, name: hand.bone.clone(), source_view })
    }

    pub(super) fn update(&mut self, seconds: f64, actor_world: &M4, bones: &[M4], view: &M4, instance: u64, stream: &mut ParticleStreamer, draws: &mut Vec<ParticleDraw>) -> Result<(), String> {
        let bone = bones.get(self.bone).ok_or_else(|| format!("no current pose for {}", self.name))?;
        let world = mat(bone, actor_world);
        let input = ViewInput { view: mat(&world, view) };
        if !self.source_view {
            self.inst.set_view(input);
        }
        let end = clock::update_end(seconds, self.inst.frame);
        while self.inst.frame < end {
            if self.source_view {
                self.inst.tick_with_source_scene_view(1.0 / 60.0, input).map_err(|e| e.0)?;
            } else {
                self.inst.tick_frame(1.0 / 60.0).map_err(|e| e.0)?;
            }
        }
        stream.instances.insert(instance, ParticleInstance { serial: instance, window: (0, 0), key: self.source.effect.key.clone(), world, spawned: 0.0, entity_id: instance, source: self.name.clone(), owner: None, world_bounds: [0.; 6] });
        draws.extend(self.source.frames_indexed(&self.inst).map_err(|e| e.to_string())?.into_iter().filter(|(_, frame)| enabled(frame)).map(|(record, data)| {
            ParticleDraw { instance, record, frame: self.inst.frame as usize, data: Some(data) }
        }));
        Ok(())
    }
}
