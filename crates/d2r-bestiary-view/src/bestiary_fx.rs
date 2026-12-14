//! Installed ambient object effects and attached particle lights for Bestiary actors.
use std::{collections::{BTreeMap, BTreeSet}, path::Path, sync::Arc};

use glam::{Mat4, Quat, Vec3};
use d2r_animation::Pose;
use d2r_assets::actor::{ActorDefinition, diagnostic_lod_path};
use d2r_assets::prepared::{self, Inputs, Outputs, Preparer};
use d2r_assets::source::AssetBytes;
use d2r_particles::playback::read_captured_geometry;
use d2r_particles::pvm::{EffectInstance, EffectProgram, InstanceConfig, capture::{self, LayerPlan}, runtime::ViewInput};
use d2r_render::map_actor::{ActorSet, PartMesh};
use d2r_render::map_lights::{MapLightSources, WorldPointLight};
use d2r_render::map_particle_lights::{LightRenderer, admit, light_renderers, light_samples};
use d2r_render::map_particles::{Catalogue, ParticleDraw, ParticleEffect, ParticleFrame, ParticleInstance, M4, ParticleStreamer, mat};
use d2r_render::map_particles::castapi::diabclip::{OBJFX_SIDE, objfx_side};
use d2r_render::map_particles::particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewGpuAssets, PreviewSources};
use d2r_render::map_particles::live_skull::enabled;
use d2r_render::map_particles::native_particles::NativeEffect;
use d2r_render::map_particles::pack::read_file;
use d2r_render::prepared::packaging;
use serde::Serialize;
use serde_json::Value;

use super::skills::skull::fx::PreviewFrame;
use super::timed_fx::{self, Placement};
use super::fallen_death::Socket;
#[path = "bestiary_connected_fx.rs"]
mod connected;
#[path = "bestiary_fx/mounted_helm.rs"]
pub(super) mod mounted_helm;
#[path = "bestiary_duriel_liquid.rs"]
mod liquid;
#[path = "bestiary_fx/socket_records.rs"]
mod socket_records;
use liquid::LiquidBillboardParticle;
pub(super) use liquid::{ProgramCache, Receiver};
#[path = "bestiary_fallen_decal.rs"]
pub(super) mod fallen_decals;
#[path = "bestiary_maggot_fastlit.rs"]
mod maggot_fastlit;
#[path = "bestiary_fx/vampire_cast.rs"]
pub(in crate::bestiary_view) mod vampire_cast;
#[path = "bestiary_fx/monster_fx_seam.rs"]
pub mod monster_fx_seam;

#[cfg(test)]
#[path = "bestiary_fx/vampire_cast_tests.rs"]
mod vampire_cast_tests;
#[cfg(test)]
#[path = "bestiary_fx/willowisp_cast_tests.rs"]
mod willowisp_cast_tests;
#[cfg(test)]
#[path = "bestiary_fx/jamella_runes_tests.rs"]
mod jamella_runes_tests;

const WILLOWISP_CAST: &str = "data/hd/vfx/particles/character/enemy/willowisp1/vfx_willowisp_cast.particles";

#[derive(Debug, Serialize)]
pub(super) struct Binding {
    entity: String,
    program: String,
    model: Option<String>,
    position_only: bool,
    light_socket: Option<String>,
    context_override: bool,
    mount: Option<MountBinding>,
    authored: bool,
}

#[derive(Debug, Serialize)]
struct MountBinding {
    socket: String,
    local: M4,
    position_only: bool,
}

impl MountBinding {
    fn read(attachment: &Value, transform: Option<&Value>) -> Result<Self, String> {
        let socket = attachment["targetbone"].as_str().filter(|name| !name.is_empty())
            .ok_or("missing authored socket")?.to_owned();
        let Some(transform) = transform else {
            return Ok(Self { socket, local: Mat4::IDENTITY.to_cols_array(), position_only: false });
        };
        let vector = |field: &str, default: f32| -> Result<Vec3, String> {
            let component = |axis: &str| transform[field][axis].as_f64().map_or(Ok(default), |n| {
                (n as f32).is_finite().then_some(n as f32).ok_or_else(|| format!("nonfinite {field}"))
            });
            Ok(Vec3::new(component("x")?, component("y")?, component("z")?))
        };
        let translation = vector("position", 0.)?;
        let scale = vector("scale", 1.)?;
        let rotation = vector("orientation", 0.)?;
        let orientation = Quat::from_xyzw(rotation.x, rotation.y, rotation.z,
            transform["orientation"]["w"].as_f64().unwrap_or(1.) as f32);
        if !orientation.is_finite() || (orientation.length_squared() - 1.).abs() > 1e-3 {
            return Err("non-unit authored effect orientation".into());
        }
        let local = Mat4::from_scale_rotation_translation(scale, orientation.normalize(), translation).to_cols_array();
        Ok(Self { socket, local, position_only: transform["inheritOnlyPosition"] == true })
    }
}

pub(super) fn bindings(entity: &Value, definition: &ActorDefinition, installed: impl Fn(&str) -> bool, tyrael: bool) -> Result<Vec<Binding>, String> {
    let mut result = Vec::new();
    for entity in entity["entities"].as_array().into_iter().flatten() {
        let components = entity["components"].as_array().into_iter().flatten();
        for c in components.clone() {
            let Some(kind @ ("ObjectEffectDefinitionComponent" | "VfxDefinitionComponent")) = c["type"].as_str() else { continue };
            let name = entity["name"].as_str().ok_or("unnamed effect entity")?;
            let program = c["filename"].as_str().filter(|p| installed(p)).ok_or_else(|| format!("{name}: effect program is absent from installed storage"))?;
            let attachment = components.clone().find(|c| c["type"] == "EntityAttachmentDefinitionComponent");
            let mut position_only = false;
            let mut light_socket = None;
            if tyrael {
                let transform = components.clone().find(|c| c["type"] == "TransformDefinitionComponent")
                    .ok_or_else(|| format!("{name}: missing source transform"))?;
                for axis in ["x", "y", "z"] {
                    if transform["position"][axis].as_f64() != Some(0.)
                        || transform["orientation"][axis].as_f64() != Some(0.)
                        || transform["scale"][axis].as_f64() != Some(1.)
                    {
                        return Err(format!("{name}: unsupported local effect transform"));
                    }
                }
                if transform["orientation"]["w"].as_f64() != Some(1.) {
                    return Err(format!("{name}: unsupported local effect orientation"));
                }
                position_only = transform["inheritOnlyPosition"].as_bool().ok_or_else(|| format!("{name}: missing inheritance mode"))?;
                if let Some(attachment) = attachment {
                    if kind != "VfxDefinitionComponent" || position_only {
                        return Err(format!("{name}: unsupported attached effect source"));
                    }
                    light_socket = Some(attachment["targetbone"].as_str()
                        .ok_or_else(|| format!("{name}: missing light socket"))?.to_owned());
                }
            }
            let model = if kind == "ObjectEffectDefinitionComponent" {
                let mut models = definition.models.iter().filter(|model| model.entity == name);
                let model = models.next().ok_or_else(|| format!("{name}: no model on the declaring entity"))?;
                if models.next().is_some() {
                    return Err(format!("{name}: multiple context models"));
                }
                Some(model.logical_filename.clone())
            } else {
                if attachment.is_some() && light_socket.is_none() {
                    return Err(format!("{name}: effect has an unresolved attachment transform"));
                }
                None
            };
            let context_override = tyrael && model.is_some();
            result.push(Binding { entity: name.to_owned(), program: program.to_owned(), model, position_only, light_socket, context_override,
                mount: None, authored: false });
        }
    }
    Ok(result)
}

/// Direct unit presentation components. Timeline-emitted effects are owned by
/// their event path. ObjectFX follows the exact selected model on its entity.
pub(super) fn direct_bindings(
    definition: &Value, selected: &ActorDefinition, timeline: Option<&Value>,
) -> Vec<Binding> {
    let event_programs: BTreeSet<_> = timeline.into_iter()
        .flat_map(|source| source["timelines"].as_object().into_iter().flatten())
        .flat_map(|(_, clip)| clip["animationEvents"].as_array().into_iter().flatten())
        .filter(|event| matches!(event["type"].as_str(), Some("SpawnVFX" | "SpawnVFXConnected" | "SpawnObjectEffect")))
        .flat_map(|event| event["eventParams"].as_array().into_iter().flatten())
        .filter_map(|param| param["value"].as_str().filter(|value| value.ends_with(".particles")))
        .map(str::to_ascii_lowercase).collect();
    let mut seen = BTreeSet::new();
    let mut bindings = Vec::new();
    for entity in definition["entities"].as_array().into_iter().flatten() {
        let Some(name) = entity["name"].as_str() else { continue };
        let components = entity["components"].as_array().into_iter().flatten();
        let get = |kind: &str| components.clone().find(|component| component["type"] == kind);
        let transform = get("TransformDefinitionComponent");
        for component in components.clone() {
            let Some(program) = component["filename"].as_str().filter(|p| !p.is_empty()) else { continue };
            let kind = component["type"].as_str();
            let (model, mount, position_only) = match kind {
                Some("ObjectEffectDefinitionComponent") => {
                    if component["isWarlockWeaponVfx"] == true {
                        continue;
                    }
                    let mut models = selected.models.iter().filter(|model| model.entity == name);
                    let Some(model) = models.next().filter(|_| models.next().is_none()) else { continue };
                    (Some(model.logical_filename.clone()), None, transform.is_some_and(|t| t["inheritOnlyPosition"] == true))
                }
                Some("VfxDefinitionComponent") => {
                    let Some(attachment) = get("EntityAttachmentDefinitionComponent") else { continue };
                    if let Some(part) = get("UnitPartComponent") && !selected.models.iter().any(|model| {
                        part["part"].as_str() == Some(model.part.as_str())
                            && part["variant"].as_str() == Some(model.variant.as_str())
                    }) {
                        continue;
                    }
                    let mount = match MountBinding::read(attachment, transform) {
                        Ok(mount) => mount,
                        Err(reason) => {
                            println!("906 Bestiary authored effect {name}/{program}: {reason}");
                            continue;
                        }
                    };
                    (None, Some(mount), false)
                }
                _ => continue,
            };
            let key = program.to_ascii_lowercase();
            if event_programs.contains(&key) || !seen.insert((name, key)) {
                continue;
            }
            bindings.push(Binding { entity: name.to_owned(), program: program.to_owned(), model,
                position_only, light_socket: None, context_override: false, mount, authored: true });
        }
    }
    bindings
}

struct Package<'a> {
    program: &'a str,
    context: Option<&'a str>,
    context_override: bool,
    authored: bool,
    timed: bool,
}

impl Package<'_> {
    fn source_fresnel(&self) -> bool {
        self.authored || self.program.starts_with("data/hd/vfx/particles/character/npc/izualghost/")
    }
}

impl Preparer for Package<'_> {
    fn kind(&self) -> String {
        // Cache::ensure memoizes by kind, including within a single actor's multi-effect load.
        let identity = prepared::sha256_hex(&self.params());
        format!("bestiary-object-effect-{}", &identity[..16])
    }
    fn version(&self) -> u32 {
        // +1 shape_frame: Shape samples in the graph's Y-up frame change baked captures (object fires, braziers,
        // altars, spires); every object-effect generation moves up by one.
        1 + self.version_before_shape_frame()
    }
    fn label(&self) -> String { self.program.into() }
    fn params(&self) -> Vec<u8> {
        let mut params = self.params_before_shape_frame();
        params.extend_from_slice(d2r_particles::pvm::bind::shape_frame_tag().as_bytes()); // own key (and kind) under D2R_SHAPE_FRAME=0
        params.extend_from_slice(d2r_render::prepared::packaging::pack_rev_tag().as_bytes()); // Native vector field / soft ribbon pair (empty when both are off)
        params
    }

    fn prepare(&self, inputs: &Inputs, outputs: &mut Outputs) -> d2r_assets::Result<()> {
        self.prepare_package(inputs, outputs)
    }
}

impl Package<'_> {
    fn version_before_shape_frame(&self) -> u32 {
        if self.timed && (self.program.eq_ignore_ascii_case(packaging::ARACH_SLIME_SPURT)
            || self.program.eq_ignore_ascii_case(timed_fx::FINGER_ATTACK)
            || maggot_fastlit::is_attack(self.program) || self.program.eq_ignore_ascii_case(vampire_cast::PROGRAM)) {
            2
        } else if self.timed {
            1
        } else if packaging::is_wraith_wing_program(self.program) {
            4
        } else if self.authored && self.context_override {
            // The params omit the override: a separate version keeps a former default-mesh package from being reused.
            5
        } else if self.authored {
            3
        } else if self.source_fresnel() || self.context_override {
            2
        } else {
            1
        }
    }
    fn params_before_shape_frame(&self) -> Vec<u8> {
        if self.timed { serde_json::to_vec(&(self.program, self.context, "timeline")).unwrap() }
        else { serde_json::to_vec(&(self.program, self.context)).unwrap() }
    }

    fn direct_spec_and_options(&self) -> (packaging::EffectSpec, packaging::PackOptions) {
        let detonation = self.timed && packaging::bestiary_detonation_program(self.program);
        let maggot_attack = self.timed && maggot_fastlit::is_attack(self.program);
        let no_scene_hit = detonation || maggot_attack || (self.timed && self.program.eq_ignore_ascii_case(timed_fx::FINGER_ATTACK));
        let spec = packaging::EffectSpec {
            key: "ambient".into(), source: self.program.into(),
            frames: if self.authored { 180 } else { 90 },
            sim: InstanceConfig { native_axes: self.authored, no_scene_hit, ..InstanceConfig::default() },
            soft_ps: true, atlas_screen_aligned: false, lit: true, withhold_capsule_quads: false,
        };
        let options = packaging::PackOptions {
            host: None,
            axial_quads: true, painted_meshes: true, soft_all_records: true, default_mesh_adapter: true,
            uber_fresnel_bools: self.source_fresnel(),
            ribbon_slots_power_of_two: self.authored,
            variant_seeds: u32::from(self.authored),
            context_mesh_override: self.context_override,
            bestiary_detonation: detonation, cinematic_fastlit_billboards: detonation || maggot_attack
                || (self.timed && self.program.eq_ignore_ascii_case(packaging::ARACH_SLIME_SPURT)),
            omit_standard_mesh: self.timed, ..Default::default()
        };
        (spec, options)
    }

    fn bind_direct(&self, legacy: &Path) -> Result<Arc<ParticleEffect>, String> {
        let session = packaging::direct::DirectSession::shared(legacy).map_err(|e| e.0)?;
        let (spec, options) = self.direct_spec_and_options();
        let effect = packaging::direct::bind_direct_effect_in(
            &session,
            &spec,
            &options,
            self.context,
            "bestiary-object-effect",
        )
        .map_err(|e| e.0)?;
        if effect.records.is_empty() {
            return Err("no original visual draws".into());
        }
        Ok(effect)
    }

    fn prepare_package(&self, inputs: &Inputs, outputs: &mut Outputs) -> d2r_assets::Result<()> {
        let session = packaging::Session::new(inputs, "bestiary-object-effect")?;
        let detonation = self.timed && packaging::bestiary_detonation_program(self.program);
        let maggot_attack = self.timed && maggot_fastlit::is_attack(self.program);
        let no_scene_hit = detonation || maggot_attack || (self.timed && self.program.eq_ignore_ascii_case(timed_fx::FINGER_ATTACK));
        let spec = packaging::EffectSpec {
            key: "ambient".into(), source: self.program.into(),
            frames: if self.authored { 180 } else { 90 },
            sim: InstanceConfig { native_axes: self.authored, no_scene_hit, ..InstanceConfig::default() },
            soft_ps: true, atlas_screen_aligned: false, lit: true, withhold_capsule_quads: false,
        };
        let host = if self.timed && self.program.eq_ignore_ascii_case(vampire_cast::PROGRAM) {
            Some(vampire_cast::host(&session, spec.sim.clone())?)
        } else { None };
        let options = packaging::PackOptions {
            host,
            axial_quads: true, painted_meshes: true, soft_all_records: true, default_mesh_adapter: true,
            uber_fresnel_bools: self.source_fresnel(),
            ribbon_slots_power_of_two: self.authored,
            variant_seeds: u32::from(self.authored),
            context_mesh_override: self.context_override,
            bestiary_detonation: detonation, cinematic_fastlit_billboards: detonation || maggot_attack
                || (self.timed && self.program.eq_ignore_ascii_case(packaging::ARACH_SLIME_SPURT)),
            omit_standard_mesh: self.timed, ..Default::default()
        };
        let count = packaging::pack_with_context(&session, &spec, &options, self.context, outputs)?;
        if count == 0 {
            return Err(d2r_assets::Error("no original visual draws".into()));
        }
        session.write_textures(outputs)
    }
}

/// Prefer the owning entity's model for animated effects. The packer already handles an empty
/// `General.Mesh`. Override a single animated renderer's explicit mesh, such as the default
/// sphere in the Tyrael and Hadriel wing programs.
fn names_own_object_mesh(extracted: &Path, program: &str) -> Result<bool, String> {
    let bytes = d2r_assets::gamefiles::read_under(extracted, program).map_err(|e| format!("{program}: {e}"))?;
    let program = EffectProgram::bind(&bytes).map_err(|e| format!("{program}: {e:?}"))?;
    Ok(names_own_object_mesh_in(&program))
}

fn names_own_object_mesh_in(program: &EffectProgram) -> bool {
    let mut models = program.layers.iter().flat_map(|layer| &layer.renderers).filter(|renderer| renderer.model.is_some());
    matches!((models.next(), models.next()), (Some(renderer), None) if renderer.model == Some(false)
        && renderer.inputs.iter().any(|input| input.name == "ModelInstanceTracking.AnimatedModelInstanceIds"))
}

struct SourceEffect {
    source: Arc<NativeEffect>,
    entity: String,
    context_parts: Vec<Option<usize>>,
    position_only: bool,
    mount: Option<Mount>,
    connected: Option<connected::SocketTrack>,
    cast_track: Option<vampire_cast::Track>,
    authored: bool,
    lights: Vec<LightRenderer>,
    schedule: Option<Placement>,
}

struct Mount {
    socket: Socket,
    local: M4,
    position_only: bool,
    /// Timed SpawnVFX `translationOffset` ([`Placement::offset`]), in the frame of the socket.
    offset: [f32; 3],
}

impl Mount {
    fn in_actor_space(&self, pose: &Pose) -> M4 {
        let socket = self.socket.parent(&pose.world);
        let (parent, _) = effect_world(self.position_only, socket);
        let mut mount = mat(&self.local, &parent);
        let shift = socket_offset_in_actor_space(socket, self.offset);
        mount[12..15].iter_mut().zip(shift).for_each(|(at, by)| *at += by);
        mount
    }
}

/// The actor-space shift of a SpawnVFX `translationOffset` on the socket `socket` (actor space): the offset in the
/// socket's frame, so it turns and scales with the bone (attached) or the unit (detached: the identity socket at the
/// unit origin), as the engine's spawn transform places it (`spawn_offset`).
pub(super) fn socket_offset_in_actor_space(socket: &M4, offset: [f32; 3]) -> [f32; 3] {
    let shift = d2r_render::map_particles::castapi::spawn_offset::attached_offset(offset, socket);
    if shift.iter().all(|c| c.is_finite()) { shift } else { [0.; 3] }
}

impl SourceEffect {
    fn instance(&self, color_variant: Option<i32>) -> Result<EffectInstance, String> {
        let color_variant = color_variant.filter(|_| {
            self.schedule.is_none() || self.connected.is_some()
                || self.source.effect.key.eq_ignore_ascii_case(WILLOWISP_CAST)
        });
        let no_scene_hit = self.connected.is_some() || (self.schedule.is_some()
            && (packaging::bestiary_detonation_program(&self.source.effect.key) || maggot_fastlit::is_attack(&self.source.effect.key)));
        instance_with_axes(&self.source, self.context_parts.iter().any(Option::is_some), self.authored, color_variant, no_scene_hit)
    }

    fn posed_frames(&self, inst: &EffectInstance,
        mut pose_part: impl FnMut(usize) -> Result<Vec<([f32; 3], [f32; 3])>, String>) -> Result<Vec<ParticleFrame>, String>
    {
        let mut frames = self.source.frames(inst).map_err(|e| e.to_string())?;
        let mut posed = BTreeMap::new();
        for (frame, part) in frames.iter_mut().zip(&self.context_parts) {
            let Some(part) = part.filter(|_| enabled(frame)) else { continue };
            let vertices = match posed.entry(part) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => entry.insert(pose_part(part)?),
            };
            frame.side.insert(OBJFX_SIDE, objfx_side(std::slice::from_ref(vertices), &frame.sample, [0.; 3]));
        }
        Ok(frames)
    }

    fn posed_frames_indexed(&self, inst: &EffectInstance,
        mut pose_part: impl FnMut(usize) -> Result<Vec<([f32; 3], [f32; 3])>, String>) -> Result<Vec<(usize, ParticleFrame)>, String>
    {
        let mut frames = self.source.frames_indexed(inst).map_err(|e| e.to_string())?;
        let mut posed = BTreeMap::new();
        for (record, frame) in &mut frames {
            let Some(part) = self.context_parts.get(*record).copied().flatten().filter(|_| enabled(frame)) else { continue };
            let vertices = match posed.entry(part) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => entry.insert(pose_part(part)?),
            };
            frame.side.insert(OBJFX_SIDE, objfx_side(std::slice::from_ref(vertices), &frame.sample, [0.; 3]));
        }
        Ok(frames)
    }
}

fn context_parts(source: &NativeEffect, candidates: &[(usize, &str, usize)]) -> Result<Vec<Option<usize>>, String> {
    if candidates.is_empty() {
        return Ok(vec![None; source.effect.records.len()]);
    }

    let geometry = if source.effect.direct_pvm.is_some() {
        None
    } else {
        let asset = source.effect.bundle.join("asset.d12");
        let bytes = read_file(&asset).map_err(|e| e.to_string())?;
        Some(
            read_captured_geometry(&AssetBytes::new(asset.to_string_lossy().as_ref(), bytes))
                .map_err(|e| e.to_string())?,
        )
    };
    let model = source.program.model();
    source.configs.iter().zip(&source.effect.records).enumerate().map(|(ri, (config, record))| {
        if !config.mesh {
            return Ok(None);
        }
        let uid = &source.program.layers[config.layer].source_uid;
        let layer = model.objects.iter().find(|o| &o.uid_string() == uid).ok_or("object effect layer")?;
        let renderers = layer.links("Renderers");
        let renderer = renderers.get(config.renderer as usize).and_then(|&id| model.object(id)).ok_or("object effect renderer")?;
        if source.program.layers[config.layer].renderers[config.renderer as usize].model != Some(true)
            && renderer.links("Properties").into_iter().filter_map(|id| model.object(id))
                .any(|p| p.string("PropertyName") == "General.Mesh" && !p.string("PropertyValueStr").is_empty()) {
            return Ok(None);
        }

        let (mesh_name, mesh_vertex_count): (&str, usize) = if let Some(direct) = source.effect.direct_pvm.as_ref() {
            let tpl = direct.templates.get(ri).ok_or("object effect direct template")?;
            (tpl.part_name.as_str(), tpl.vertex_count)
        } else {
            let mesh = geometry.as_ref().unwrap().get(record.part as usize).ok_or("object effect geometry part")?;
            (mesh.name.as_str(), mesh.vertex_count as usize)
        };
        // Each draw retains its original indices and UVs. Equal vertex counts do not identify a mesh.
        let mut matches = candidates.iter().filter_map(|&(i, name, count)|
            (name == mesh_name && count == mesh_vertex_count).then_some(i));
        match (matches.next(), matches.next()) {
            (Some(part), None) => Ok(Some(part)),
            _ => Err(format!("{}: no unique posed model mesh for {mesh_name}", source.effect.key)),
        }
    }).collect()
}

struct AttachedLight {
    program: Arc<EffectProgram>,
    path: String,
    bone: usize,
    plans: Vec<LayerPlan>,
    renderers: Vec<LightRenderer>,
}

impl AttachedLight {
    fn load(read_root: &Path, path: &str, bone: usize) -> Result<Self, String> {
        let bytes = d2r_assets::gamefiles::read_under(read_root, path).map_err(|e| e.to_string())?;
        let program = Arc::new(EffectProgram::bind(&bytes).map_err(|e| e.0)?);
        let plans = capture::plan(&program).map_err(|e| e.0)?;
        let renderers = light_renderers(&program, &plans)?;
        if renderers.is_empty() || renderers.len() != program.layers.iter().map(|layer| layer.renderers.len()).sum::<usize>() {
            return Err(format!("{path}: the attached program is not an original light-only source"));
        }
        Ok(Self { program, path: path.to_owned(), bone, plans, renderers })
    }

    fn instance(&self) -> Result<EffectInstance, String> {
        EffectInstance::new(self.program.clone(), InstanceConfig::default()).map_err(|e| e.0)
    }

    fn points(&self, inst: &mut EffectInstance, pose: &Pose, world: &M4, view: &M4, due: u64) -> Result<Vec<WorldPointLight>, String> {
        let mount = mat(&pose.world[self.bone], world);
        advance(inst, &mount, view, due)?;
        let samples = light_samples(inst, &self.plans, &self.renderers, &mount);
        let mut sources = MapLightSources::default();
        admit(&mut sources, &self.path, &samples);
        Ok(sources.points)
    }
}

pub(super) struct PreparedEffects {
    pub color_variant: Option<i32>,
    catalogue: Arc<Catalogue>,
    sources: Vec<SourceEffect>,
    helm: Option<Box<mounted_helm::Prepared>>,
    liquid: Option<liquid::LiquidBank>,
    socket_source: Option<socket_records::Source>,
    light: Option<AttachedLight>,
    pub parts: Arc<Vec<PartMesh>>,
    /// Translated pairs and immutable GPU assets made on the unit's load thread.
    preview: Option<(Arc<PreviewSources>, Arc<PreviewGpuAssets>)>,
}

/// A timeline event can use the existing posed object-effect renderer without
/// starting the actor's always-on ambient effects or their separate GPU bank.
pub(super) struct TimelineObject {
    source: SourceEffect,
    parts: Vec<(d2r_assets::model::Mesh, Vec<u32>)>,
}

impl TimelineObject {
    pub(super) fn load(root: &Path, actor: &ActorSet, program: &str, model: &str) -> Result<Self, String> {
        use d2r_assets::{actor::bone_palette, gr2::Reader, model::read_model};

        // An actor's ambient context bank exposes hidden meshes only. This
        // event references the same visible torso resource as the actor.
        let legacy = root.join(".local/extracted");
        let path = diagnostic_lod_path(model, actor.lod).map_err(|error| error.to_string())?;
        let bytes = d2r_assets::gamefiles::read_under(&legacy, &path).map_err(|error| error.to_string())?;
        let loaded = read_model(&mut Reader::new(&bytes).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
        let parts: Vec<_> = loaded.meshes.into_iter().filter(|mesh| mesh.skinned).map(|mesh| {
            let palette = bone_palette(&mesh, actor.skeleton()).map_err(|error| error.to_string())?;
            Ok::<_, String>((mesh, palette))
        }).collect::<Result<_, _>>()?;
        let candidates: Vec<_> = parts.iter().enumerate().map(|(i, (mesh, _))| (i, mesh.name.as_str(), mesh.vertices.len())).collect();
        let pkg = Package { program, context: Some(&path), context_override: false, authored: false, timed: false };
        let effect = if packaging::direct::bestiary_direct_pvm_on() {
            pkg.bind_direct(&legacy)?
        } else {
            let cache = prepared::Cache::open(&prepared::default_dir(), prepared::mode()).map_err(|e| e.to_string())?;
            let input = prepared::source_or(vec![legacy.clone()]);
            let entry = cache.ensure(&pkg, input.as_ref()).map_err(|e| e.to_string())?;
            ParticleEffect::load(program, &entry.path("bundles/fx-ambient"), &entry.dir).map_err(|e| e.to_string())?
        };
        let source = NativeEffect::load(&legacy, effect).map_err(|e| e.to_string())?;
        let context_parts = context_parts(&source, &candidates)?;
        if !context_parts.iter().any(Option::is_some) { return Err("timeline effect has no original posed mesh records".into()); }
        Ok(Self { source: SourceEffect { source: Arc::new(source), entity: model.into(), context_parts, position_only: false,
            mount: None, connected: None, cast_track: None, authored: false, lights: Vec::new(), schedule: None }, parts })
    }

    pub(super) fn effect(&self) -> &Arc<ParticleEffect> { &self.source.source.effect }

    pub(super) fn instance(&self) -> Result<EffectInstance, String> { instance(&self.source.source, true) }

    pub(super) fn frames_indexed(&self, inst: &EffectInstance, skin: &[M4]) -> Result<Vec<(usize, ParticleFrame)>, String> {
        use glam::{Mat4, Vec3};

        self.source.posed_frames_indexed(inst, |part| {
            let (mesh, palette) = &self.parts[part];
            mesh.vertices.iter().map(|v| {
                let mut blend = [0.0; 16];
                for (&index, weight) in v.joints.iter().zip(v.weights).filter(|(_, weight)| *weight != 0.0) {
                    let bone = palette.get(index as usize).ok_or("timeline context mesh joint outside palette")?;
                    let matrix = skin.get(*bone as usize).ok_or("timeline context mesh bone absent from pose")?;
                    for (dst, src) in blend.iter_mut().zip(*matrix) { *dst += src * weight; }
                }
                let pose = Mat4::from_cols_array(&blend);
                Ok((pose.transform_point3(Vec3::from_array(v.position)).to_array(),
                    pose.transform_vector3(Vec3::from_array(v.normal)).normalize_or_zero().to_array()))
            }).collect()
        })
    }

    pub(super) fn frames(&self, inst: &EffectInstance, skin: &[M4]) -> Result<Vec<ParticleFrame>, String> {
        use glam::{Mat4, Vec3};

        self.source.posed_frames(inst, |part| {
            let (mesh, palette) = &self.parts[part];
            mesh.vertices.iter().map(|v| {
                let mut blend = [0.0; 16];
                for (&index, weight) in v.joints.iter().zip(v.weights).filter(|(_, weight)| *weight != 0.0) {
                    let bone = palette.get(index as usize).ok_or("timeline context mesh joint outside palette")?;
                    let matrix = skin.get(*bone as usize).ok_or("timeline context mesh bone absent from pose")?;
                    for (dst, src) in blend.iter_mut().zip(*matrix) { *dst += src * weight; }
                }
                let pose = Mat4::from_cols_array(&blend);
                Ok((pose.transform_point3(Vec3::from_array(v.position)).to_array(),
                    pose.transform_vector3(Vec3::from_array(v.normal)).normalize_or_zero().to_array()))
            }).collect()
        })
    }
}

impl PreparedEffects {
    /// Translate the pairs and build the pipelines, records and images of
    /// [`EffectsGpu::new`] here (the unit's load thread), so the frame only makes its targets.
    pub fn prepare_gpu(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, root: &Path, compare: wgpu::CompareFunction) -> Result<(), String> {
        let sources = Arc::new(PreviewSources::prepare(root, self.catalogue.clone()).map_err(|e| e.to_string())?);
        let assets = MapParticlesGpu::prepare_preview_assets(device, queue, root, &sources, compare).map_err(|e| e.to_string())?;
        self.preview = Some((sources, assets));
        Ok(())
    }

    pub fn load(root: &Path, bindings: &[Binding], actor: &ActorSet) -> Result<Self, String> {
        let legacy = root.join(".local/extracted");
        let direct = packaging::direct::bestiary_direct_pvm_on();
        let cache = if direct { None } else { Some(prepared::Cache::open(&prepared::default_dir(), prepared::mode()).map_err(|e| e.to_string())?) };
        let input = if direct { None } else { Some(prepared::source_or(vec![legacy.clone()])) };
        let parts = actor.parts();
        let mut effects = BTreeMap::new();
        let mut sources = Vec::new();
        let mut light = None;
        let mut prepared = BTreeMap::<String, (Option<String>, Arc<NativeEffect>)>::new();
        for binding in bindings {
            if let Some(socket) = binding.light_socket.as_deref() {
                let bone = actor.bone_names().iter().position(|bone| bone.eq_ignore_ascii_case(socket))
                    .ok_or_else(|| format!("{}: missing source light socket {socket}", binding.entity))?;
                if light.is_some() {
                    return Err(format!("{}: multiple attached light programs", binding.entity));
                }
                light = Some(AttachedLight::load(&legacy, &binding.program, bone)?);
                continue;
            }
            let load = (|| -> Result<SourceEffect, String> {
                let mount = binding.mount.as_ref().map(|mount| {
                    let bone = actor.bone_names().iter().position(|bone| bone.eq_ignore_ascii_case(&mount.socket))
                        .ok_or_else(|| format!("missing original socket {}", mount.socket))?;
                    Ok::<_, String>(Mount { socket: Socket::Following(bone), local: mount.local, position_only: mount.position_only, offset: [0.; 3] })
                }).transpose()?;
                let context = binding.model.as_ref().map(|model| diagnostic_lod_path(model, actor.lod)).transpose().map_err(|e| e.to_string())?;
                let contexts: Vec<_> = parts.iter().enumerate()
                    .filter(|(_, part)| part.entity == binding.entity && binding.model.as_ref() == Some(&part.model))
                    .map(|(i, part)| (i, part.mesh.as_str(), part.vertex_count())).collect();
                if context.is_some() && contexts.is_empty() {
                    return Err("no posed model on the declaring entity".into());
                }
                // Authored ObjectFX follow the same native owning-model rule as the Tyrael bindings.
                let context_override = binding.context_override || (binding.authored && context.is_some()
                    && names_own_object_mesh(&legacy, &binding.program)?);
                let source = if let Some((path, source)) = prepared.get(&binding.program) {
                    if path != &context { return Err("same effect declares different model contexts".into()); }
                    source.clone()
                } else {
                    let package = Package { program: &binding.program, context: context.as_deref(),
                        context_override, authored: binding.authored, timed: false };
                    let effect = if direct {
                        package.bind_direct(&legacy)?
                    } else {
                        let entry = cache.as_ref().unwrap().ensure(&package, input.as_ref().unwrap().as_ref()).map_err(|e| e.to_string())?;
                        ParticleEffect::load(&binding.program, &entry.path("bundles/fx-ambient"), &entry.dir).map_err(|e| e.to_string())?
                    };
                    let mut source = NativeEffect::load(&legacy, effect).map_err(|e| e.to_string())?;
                    if context_override && !source.direct_pvm {
                        Arc::get_mut(&mut source.program).ok_or("shared ObjectFX program before binding")?
                            .bind_object_model().map_err(|e| e.0)?;
                    }
                    let source = Arc::new(source);
                    prepared.insert(binding.program.clone(), (context, source.clone()));
                    source
                };
                let context_parts = context_parts(&source, &contexts)?;
                let lights = if binding.authored {
                    light_renderers(&source.program, &source.plans)?
                } else { Vec::new() };
                let entry = SourceEffect { source, entity: binding.entity.clone(), context_parts,
                    position_only: binding.position_only, mount, connected: None, cast_track: None, authored: binding.authored, lights, schedule: None };
                entry.instance(None)?.tick_frame(1. / 60.).map_err(|e| e.0)?;
                Ok(entry)
            })();
            match load {
                Ok(entry) => {
                    effects.entry(binding.program.clone()).or_insert_with(|| entry.source.effect.clone());
                    sources.push(entry);
                }
                Err(error) if binding.authored => {
                    println!("906 Bestiary authored effect withheld {}/{}: {error}", binding.entity, binding.program);
                }
                Err(error) => return Err(format!("{}/{}: {error}", binding.entity, binding.program)),
            }
        }
        Ok(Self { catalogue: Arc::new(Catalogue { effects }), sources, helm: None, liquid: None, socket_source: None, light, parts, color_variant: None, preview: None })
    }

    pub(super) fn timed(root: &Path, actor: &ActorSet, id: &str, mode: &str, events: &[Placement], liquid_program: &ProgramCache) -> Self {
        let legacy = root.join(".local/extracted");
        let direct = packaging::direct::bestiary_direct_pvm_on();
        let cache = if direct { Ok(None) } else { prepared::Cache::open(&prepared::default_dir(), prepared::mode()).map(Some).map_err(|e| e.to_string()) };
        let input = if direct { None } else { Some(prepared::source_or(vec![legacy.clone()])) };
        let mut effects = BTreeMap::new();
        let mut loaded = BTreeMap::<String, Arc<NativeEffect>>::new();
        let mut sources = Vec::new();
        let mut liquid_events = Vec::new();
        let mut socket_source = None;
        for event in events {
            let program = &event.program;
            // These clips have a single socket-only occurrence. The generic packer
            // deliberately omits their materials and rejects the resulting empty pack.
            if matches!(program.as_str(), socket_records::CATAPULT | socket_records::SCARAB | socket_records::MOUTH) {
                if socket_source.is_some() {
                    timed_fx::report(id, mode, program, Some(event.time), "duplicate timed socket renderer");
                    continue;
                }
                match socket_records::Source::load(&legacy, actor, id, mode, event) {
                    Ok(source) => socket_source = Some(source),
                    Err(reason) => timed_fx::report(id, mode, program, Some(event.time), &reason),
                }
                continue;
            }
            if program == timed_fx::DURIEL_GUSH {
                // This material has its own particle streams and shader family.
                // Sending it through the generic packer would select the Uber shaders.
                match liquid::LiquidEvent::load(actor, event) {
                    Ok(pair) => liquid_events.push(pair),
                    Err(reason) => timed_fx::report(id, mode, program, Some(event.time), &reason),
                }
                continue;
            }
            let load = (|| -> Result<SourceEffect, String> {
                // Only followers and tracks require a socket. Detached events
                // use the unit frame even when the timeline names no bone.
                let bone = actor.bone_names().iter().position(|name| name.eq_ignore_ascii_case(&event.bone));
                let require_bone = || bone.ok_or_else(|| format!("unbound source socket {}", event.bone));
                let socket = match event.detached_clip.as_deref() {
                    Some(clip) => Socket::detached(actor, clip, event.time)?,
                    None => Socket::Following(require_bone()?),
                };
                let connected = event.connection.as_ref().map(|connection| {
                    connected::SocketTrack::sample(actor, &connection.clip, event, require_bone()?, &connection.target)
                }).transpose()?;
                let source = if let Some(source) = loaded.get(program) {
                    Arc::clone(source)
                } else {
                    let pkg = Package {
                        program, context: None, context_override: false, authored: true, timed: true,
                    };
                    let effect = if direct {
                        pkg.bind_direct(&legacy)?
                    } else {
                        let entry = cache.as_ref().map_err(Clone::clone)?.as_ref().unwrap().ensure(&pkg, input.as_ref().unwrap().as_ref()).map_err(|e| e.to_string())?;
                        let bundle = entry.path("bundles/fx-ambient");
                        if let Ok(json) = std::fs::read(bundle.join("effect.json"))
                            && let Ok(doc) = serde_json::from_slice::<Value>(&json)
                        {
                            for note in doc["notes"].as_array().into_iter().flatten().filter_map(Value::as_str)
                                .filter(|note| !note.contains("Diablo_Light.pkma"))
                                .filter(|note| note.starts_with("Omitted") || note.contains("not ported")
                                    || note.contains("not applied") || note.contains("outside source-grid")
                                    || note.contains("Unmapped"))
                            {
                                timed_fx::report(id, mode, program, Some(event.time), note);
                            }
                        }
                        ParticleEffect::load(program, &bundle, &entry.dir).map_err(|e| e.to_string())?
                    };
                    let source = Arc::new(NativeEffect::load(&legacy, effect).map_err(|e| e.to_string())?);
                    loaded.insert(program.clone(), source.clone());
                    source
                };
                let lights = light_renderers(&source.program, &source.plans)?;
                let cast_track = program.eq_ignore_ascii_case(vampire_cast::PROGRAM)
                    .then(|| vampire_cast::Track::for_actor(actor, require_bone()?)).transpose()?;
                let source = SourceEffect { source, entity: id.into(), context_parts: Vec::new(), position_only: false,
                    mount: connected.is_none().then_some(Mount { socket, local: event.local, position_only: false, offset: event.offset }), connected, cast_track, authored: true,
                    lights, schedule: Some(event.clone()) };
                let mut probe = source.instance(None)?;
                if maggot_fastlit::is_attack(program) {
                    timed_fx::report(id, mode, program, Some(event.time), maggot_fastlit::DECAL_OMISSION);
                }
                if let Some(track) = &source.connected {
                    track.check_binding(&probe)?;
                    timed_fx::report(id, mode, program, Some(event.time), "scene.intersect has no preview collision geometry; contact-dependent particles receive no hit");
                } else {
                    probe.tick_frame(1. / 60.).map_err(|e| e.0)?;
                }
                Ok(source)
            })();
            match load {
                Ok(source) => {
                    effects.entry(program.clone()).or_insert_with(|| source.source.effect.clone());
                    if packaging::bestiary_detonation_program(program) {
                        eprintln!("906 Bestiary Detonate bound actor={id} mode={mode} time={:.6}s reference={program} socket={} translation={:?} records={} lights={}",
                            event.time, event.bone, &event.local[12..15], source.source.effect.records.len(), source.lights.len());
                    }
                    sources.push(source);
                }
                Err(reason) => timed_fx::report(id, mode, program, Some(event.time), &reason),
            }
        }
        let liquid = if liquid_events.is_empty() { None } else {
            match liquid_program.load(&legacy).and_then(|material| {
                liquid_events[0].sockets.check_binding(&material.instance()?)?;
                Ok(liquid::LiquidBank { material, events: liquid_events })
            }) {
                Ok(bank) => Some(bank),
                Err(reason) => { timed_fx::report(id, mode, timed_fx::DURIEL_GUSH, None, &reason); None }
            }
        };
        Self { catalogue: Arc::new(Catalogue { effects }), sources, helm: None, liquid, socket_source, light: None, parts: actor.parts(), color_variant: None, preview: None }
    }

    pub fn is_empty(&self) -> bool { self.helm.is_none() && self.sources.is_empty() && self.light.is_none() && self.liquid.is_none() && self.socket_source.is_none() }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.sources.iter().map(|effect| effect.source.effect.key.as_str())
            .chain(self.helm.iter().map(|helm| helm.program()))
            .chain(self.liquid.iter().map(|_| timed_fx::DURIEL_GUSH))
            .chain(self.light.iter().map(|light| light.path.as_str()))
            .chain(self.socket_source.iter().map(|source| source.event.program.as_str()))
    }

    #[cfg(test)]
    pub fn posed_meshes(&self, program_suffix: &str) -> Vec<&str> {
        self.sources.iter().filter(|s| s.source.effect.key.ends_with(program_suffix))
            .flat_map(|s| s.context_parts.iter().flatten().map(|&i| self.parts[i].mesh.as_str()))
            .collect()
    }

    #[cfg(test)]
    pub fn fresnel_flags(&self, program_suffix: &str) -> Vec<[u32; 3]> {
        self.sources.iter().filter(|s| s.source.effect.key.ends_with(program_suffix))
            .flat_map(|s| s.source.effect.records.iter())
            .map(|record| [52, 56, 60].map(|offset| {
                u32::from_le_bytes(record.material[offset..offset + 4].try_into().unwrap())
            }))
            .collect()
    }
}

fn instance(source: &NativeEffect, mesh: bool) -> Result<EffectInstance, String> {
    instance_with_axes(source, mesh, false, None, false)
}

fn instance_with_axes(source: &NativeEffect, mesh: bool, native_axes: bool, color_variant: Option<i32>, no_scene_hit: bool) -> Result<EffectInstance, String> {
    let config = InstanceConfig { native_axes, color_variant, no_scene_hit, ..InstanceConfig::default() };
    let mut instance = EffectInstance::new(source.program.clone(), config).map_err(|e| e.0)?;
    instance.set_object_context(mesh);
    Ok(instance)
}

fn advance(inst: &mut EffectInstance, world: &M4, view: &M4, due: u64) -> Result<(), String> {
    inst.set_view(ViewInput { view: mat(world, view) });
    let end = due.min(inst.frame + 8);
    while inst.frame < end {
        inst.tick_frame(1. / 60.).map_err(|e| e.0)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct MountPose {
    tick: u64,
    rotation: Quat,
    position: Vec3,
}

/// The authored VM writes positions in its scene space. Use actor space as
/// that scene so an animated bone can leave a trail while camera orbit and
/// preview scale still move the whole presentation together.
fn advance_mounted(
    inst: &mut EffectInstance, bone: M4, world: &M4, view: &M4,
    due: u64, previous: &mut Option<MountPose>,
) -> Result<M4, String> {
    let (scale, rotation, position) = Mat4::from_cols_array(&bone).to_scale_rotation_translation();
    if !rotation.is_finite() || !position.is_finite() || !scale.is_finite()
        || scale.x <= 0. || !scale.abs_diff_eq(Vec3::splat(scale.x), 1e-3)
    {
        return Err("authored mount requires a finite rigid or uniformly scaled pose".into());
    }
    let draw = mat(&Mat4::from_scale(Vec3::splat(scale.x)).to_cols_array(), world);
    inst.set_view(ViewInput { view: mat(&draw, view) });
    let next = MountPose { tick: due, rotation, position: position / scale.x };
    let old = previous.unwrap_or(next);
    let steps = due.saturating_sub(old.tick);
    let velocity = if steps == 0 { Vec3::ZERO } else { (next.position - old.position) * (60. / steps as f32) };
    let end = due.min(inst.frame + 8);
    while inst.frame < end {
        let fraction = if steps == 0 { 1. } else { (inst.frame + 1).saturating_sub(old.tick) as f32 / steps as f32 };
        let shift = old.position.lerp(next.position, fraction);
        let rotation = old.rotation.slerp(next.rotation, fraction);
        inst.set_owner_pose(shift.to_array(), rotation.to_array());
        inst.set_owner_velocity(velocity.to_array());
        inst.tick_frame(1. / 60.).map_err(|e| e.0)?;
    }
    *previous = Some(next);
    Ok(draw)
}

fn effect_world(position_only: bool, world: &M4) -> (M4, M4) {
    let identity = glam::Mat4::IDENTITY.to_cols_array();
    if !position_only {
        return (*world, identity);
    }
    let mut emitter = identity;
    emitter[12..15].copy_from_slice(&world[12..15]);
    let mut context = *world;
    // Vertices still follow the actor's posed mesh. Only the effect owner
    // drops the parent basis, so express the vertices in that owner's space.
    context[12..15].fill(0.);
    (emitter, context)
}

/// Continuous preview effects run on their own clock. A freshly built instance
/// (new selection, palette, Ghostly or rank skin, stage) starts at tick one
/// instead of replaying the scene time it did not exist for; instances that
/// stay alive keep advancing. Scheduled timeline sources keep the scene or
/// cycle time they were placed on.
#[derive(Default)]
struct InstanceClock {
    origin: f64,
}

impl InstanceClock {
    fn restart(&mut self, elapsed: f64) {
        self.origin = elapsed;
    }

    fn age(&self, elapsed: f64) -> f64 {
        (elapsed - self.origin).max(0.)
    }
}

#[cfg(test)]
#[test]
fn continuous_effects_advance_only_time_since_their_instances_were_built() {
    let mut clock = InstanceClock::default();
    // Wraith palette changes, a Ghostly or rank skin rebind and a reselection after a long idle.
    for start in [0., 1700., 1714., 1730., 0.] {
        clock.restart(start);
        for frame in 0..120 {
            let delta = frame as f64 / 60.;
            assert!((clock.age(start + delta) - delta).abs() < 1e-10);
        }
    }
}

pub(super) struct EffectsGpu {
    gpu: MapParticlesGpu,
    stream: ParticleStreamer,
    pub extent: [u32; 2],
    serial: u64,
    cycle: u64,
    last_elapsed: f64,
    clock: InstanceClock,
    color_variant: Option<i32>,
    instances: Vec<Option<EffectInstance>>,
    helm: mounted_helm::Playback,
    liquid: Vec<(EffectInstance, liquid::LiquidFrame)>,
    mounts: Vec<Option<MountPose>>,
    withheld: BTreeSet<usize>,
    light: Option<EffectInstance>,
    socket_playback: Option<socket_records::Playback>,
    points: Vec<WorldPointLight>,
    donor: Option<String>,
}

impl EffectsGpu {
    pub fn new(root: &Path, effects: &PreparedEffects, view: &PreviewFrame<'_>) -> Result<Self, String> {
        let extent = [view.authored.width, view.authored.height];
        let gpu = match &effects.preview {
            // The assets made on the load thread (refused for another device or depth convention)
            Some((sources, assets)) => MapParticlesGpu::prepare_cached_preview(view.device, view.queue, root, sources,
                view.depth, &view.authored.projection, extent, Some(assets.clone())).map(|(gpu, _)| gpu),
            None => MapParticlesGpu::prepare_preview(view.device, view.queue, root, &effects.catalogue,
                view.depth, &view.authored.projection, extent),
        }.map_err(|e| e.to_string())?;
        let stream = ParticleStreamer::new(effects.catalogue.clone(), BTreeMap::new()).map_err(|e| e.to_string())?;
        Ok(Self { gpu, stream, extent, helm: Default::default(), serial: 0, cycle: 0, last_elapsed: 0., clock: InstanceClock::default(), color_variant: None, instances: Vec::new(), mounts: Vec::new(),
            withheld: BTreeSet::new(), liquid: Vec::new(), light: None, socket_playback: None, points: Vec::new(), donor: None })
    }

    pub fn stage(&mut self, effects: &PreparedEffects, serial: u64, elapsed: f64, pose: &Pose, world: &M4, view: &PreviewFrame<'_>, legacy_variant: bool, helm_world: Option<M4>) -> Result<ParticleGpuStats, String> {
        let variant = if legacy_variant { None } else { effects.color_variant };
        self.stage_with(effects, serial, 0, elapsed, pose, world, view, variant, "", true, helm_world)
    }

    pub fn stage_cycle(&mut self, effects: &PreparedEffects, serial: u64, cycle: u64, elapsed: f64, pose: &Pose, world: &M4, view: &PreviewFrame<'_>, color_variant: Option<i32>, diagnostic_mode: &str) -> Result<ParticleGpuStats, String> {
        self.stage_with(effects, serial, cycle, elapsed, pose, world, view, color_variant, diagnostic_mode, false, None)
    }

    /// `continuous`: unscheduled sources and the attached light advance on the
    /// instance clock; otherwise they follow `elapsed` like the scheduled ones.
    fn stage_with(&mut self, effects: &PreparedEffects, serial: u64, cycle: u64, elapsed: f64, pose: &Pose, world: &M4, view: &PreviewFrame<'_>, color_variant: Option<i32>, diagnostic_mode: &str, continuous: bool, helm_world: Option<M4>) -> Result<ParticleGpuStats, String> {
        if self.gpu.lit() {
            let input = view.lighting.as_ref().ok_or("no lighting donor for original actor effects")?;
            if self.donor.as_deref() != Some(input.donor) {
                let [a, b] = input.images.clone();
                self.gpu.set_lit_images(a, b).map_err(|e| e.to_string())?;
                self.donor = Some(input.donor.to_owned());
            }
            self.gpu.set_environment(view.queue, input.bank, input.lights).map_err(|e| e.to_string())?;
        }
        if self.serial != serial || self.cycle != cycle || self.color_variant != color_variant || self.instances.len() != effects.sources.len()
            || self.liquid.len() != effects.liquid.as_ref().map_or(0, |bank| bank.events.len())
            || self.socket_playback.is_some() != effects.socket_source.is_some()
            || elapsed < self.last_elapsed
        {
            self.instances = effects.sources.iter().map(|source| source.instance(color_variant).map(Some)).collect::<Result<_, _>>()?;
            self.liquid = effects.liquid.iter().flat_map(|bank| bank.events.iter().map(|_| bank.material.instance()
                .map(|inst| (inst, liquid::LiquidFrame::default())))).collect::<Result<_, _>>()?;
            self.mounts = vec![None; self.instances.len()];
            self.withheld.clear();
            self.stream.instances.clear();
            self.helm = Default::default();
            self.light = effects.light.as_ref().map(AttachedLight::instance).transpose()?;
            self.socket_playback = effects.socket_source.as_ref().map(socket_records::Source::playback).transpose()?;
            self.serial = serial;
            self.cycle = cycle;
            self.color_variant = color_variant;
            self.clock.restart(elapsed);
        }
        self.last_elapsed = elapsed;
        if let Some(bank) = &effects.liquid {
            for (event, (inst, packet)) in bank.events.iter().zip(&mut self.liquid) {
                packet.sample(&bank.material, event, inst, elapsed, world, &view.authored.view)?;
            }
        }
        let mut draws = Vec::new();
        let clock = if continuous { self.clock.age(elapsed) } else { elapsed };
        let due = (clock.max(0.) * 60.).floor() as u64 + 1;
        self.points = match (&effects.light, &mut self.light) {
            (Some(light), Some(inst)) => light.points(inst, pose, world, &view.authored.view, due)?,
            _ => Vec::new(),
        };
        if let (Some(source), Some(playback)) = (&effects.socket_source, &mut self.socket_playback) {
            if let Err(reason) = playback.sample(source, elapsed, pose, world, &view.authored.view, &mut self.points) {
                playback.clear_rows();
                timed_fx::report(&source.actor, diagnostic_mode, &source.event.program, Some(source.event.time), &reason);
            } else if super::native_drag_trace() {
                println!("906 Bestiary socket actor={} mode={diagnostic_mode} serial={serial} cycle={cycle} pose={elapsed:.6} reference={} socket={} tick={} liquid={} lights={}",
                    source.actor, source.event.program, source.event.bone, playback.instance.frame, playback.row_count(), self.points.len());
            }
        }
        for (i, (source, inst)) in effects.sources.iter().zip(&mut self.instances).enumerate() {
            if self.withheld.contains(&i) { continue; }
            if source.schedule.as_ref().is_some_and(|e| e.expired(elapsed)) {
                inst.take();
                self.stream.instances.remove(&(i as u64));
                continue;
            }
            let Some(inst) = inst else { continue };
            let starting = inst.frame == 0;
            let due = if let Some(event) = &source.schedule {
                let Some(due) = event.due(elapsed) else { continue };
                if source.connected.is_none() && event.end.is_some_and(|end| elapsed >= end) {
                    inst.stop_effect();
                }
                due
            } else { due };
            let (mut emitter, context) = effect_world(source.position_only, world);
            if let Some(track) = &source.connected {
                emitter = track.advance(inst, world, &view.authored.view, due)?;
            } else if let Some(track) = &source.cast_track {
                emitter = track.advance(inst, world, &view.authored.view, due)?;
            } else if let Some(mount) = &source.mount {
                match advance_mounted(inst, mount.in_actor_space(pose), world, &view.authored.view, due, &mut self.mounts[i]) {
                    Ok(draw) => emitter = draw,
                    Err(reason) => {
                        if let Some(event) = &source.schedule {
                            timed_fx::report(&source.entity, diagnostic_mode, &event.program, Some(event.time), &reason);
                        } else {
                            println!("906 Bestiary authored effect withheld {}/{}: {reason}", source.entity, source.source.effect.key);
                        }
                        self.withheld.insert(i);
                        continue;
                    }
                }
            } else {
                advance(inst, &emitter, &view.authored.view, due)?;
            }
            let previous_light_count = self.points.len();
            if !source.lights.is_empty() {
                let mut light = MapLightSources::default();
                let samples = light_samples(inst, &source.source.plans, &source.lights, &emitter);
                admit(&mut light, &source.source.effect.key, &samples);
                self.points.extend(light.points);
            }
            let frames = source.posed_frames_indexed(inst, |part| {
                let mut vertices = Vec::new();
                effects.parts[part].posed(&pose.skin, &context, &mut vertices);
                Ok(vertices)
            })?;
            if starting && let Some(event) = &source.schedule
                && super::native_drag_trace()
            {
                println!("906 Bestiary timeline dispatch actor={} mode={diagnostic_mode} serial={serial} cycle={cycle} time={:.6}s tick={} reference={} socket={}{}",
                    source.entity, event.time, inst.frame, event.program, event.bone,
                    event.connection.as_ref().map_or_else(String::new, |c| format!(" target={}", c.target)));
            }
            if let Some(event) = &source.schedule && super::native_drag_trace() {
                let live = frames.iter().filter(|(_, frame)| enabled(frame)).count();
                let lights = self.points.len() - previous_light_count;
                println!("906 Bestiary timeline source actor={} mode={diagnostic_mode} serial={serial} cycle={cycle} pose={elapsed:.6} reference={} socket={} tick={} records={live} lights={lights}",
                    source.entity, event.program, event.bone, inst.frame);
            }
            if source.connected.is_some() && super::native_drag_trace() {
                let live = frames.iter().filter(|(_, f)| enabled(f)).count();
                println!("906 Bestiary connected frame actor={} mode={diagnostic_mode} serial={serial} cycle={cycle} placement={i} time={elapsed:.6} tick={} records={live} palette={color_variant:?}",
                    source.entity, inst.frame);
            }
            let id = i as u64;
            self.stream.instances.insert(id, ParticleInstance { serial: id, window: (0, 0), key: source.source.effect.key.clone(), world: emitter,
                spawned: 0., entity_id: serial, source: source.entity.clone(), owner: None, world_bounds: [0.; 6] });
            draws.extend(frames.into_iter().filter(|(_, f)| enabled(f)).map(|(record, data)| {
                ParticleDraw { instance: id, record, frame: inst.frame as usize, data: Some(data) }
            }));
        }
        if let Err(error) = self.helm.stage(effects, helm_world, &view.authored.view, serial, elapsed, &mut self.stream, &mut draws) {
            self.helm.withhold(error);
        }
        let stats = self.gpu.update(view.device, view.queue, &self.stream, &draws, &view.authored.view, &view.authored.projection).map_err(|e| e.to_string())?;
        drop(self.gpu.take_released());
        Ok(stats)
    }

    pub fn points(&self) -> &[WorldPointLight] { &self.points }

    /// One populated batch per source occurrence, in timeline order. Camera/view is external.
    pub fn liquid_draws(&self) -> impl Iterator<Item = (usize, &M4, &[LiquidBillboardParticle])> {
        self.liquid.iter().enumerate().filter(|(_, (_, packet))| !packet.rows.is_empty())
            .map(|(index, (_, packet))| (index, &packet.world, packet.rows.as_slice()))
            .chain(self.socket_playback.iter().filter(|p| !p.frame.rows.is_empty())
                .map(|p| (0, &p.frame.world, p.frame.rows.as_slice())))
    }

    pub fn trace_liquid(&self, effects: &PreparedEffects, actor: &str, mode: &str, ui_frame: u64, time: f32) {
        if let Some(bank) = &effects.liquid {
            for (event, (inst, packet)) in bank.events.iter().zip(&self.liquid) {
                println!("906 Bestiary Duriel liquid ui_frame={ui_frame} actor={actor} mode={mode} serial={} cycle={} socket={} time={time:.6} tick={} stopped={} particles={}",
                    self.serial, self.cycle, event.schedule.bone, inst.frame, inst.is_stopped(), packet.rows.len());
            }
        }
    }

    pub fn update_lighting(&mut self, queue: &wgpu::Queue, bank: &[u8],
        grid: &d2r_render::map_lights::LightGrid) -> Result<(), String> {
        if self.gpu.lit() {
            self.gpu.set_environment(queue, bank, grid).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn encode(&self, enc: &mut wgpu::CommandEncoder, view: &PreviewFrame<'_>, stats: &mut ParticleGpuStats) -> Result<Option<wgpu::TextureView>, String> {
        self.gpu.encode(enc, view.hdr, view.hdr_view, view.depth, None, stats).map_err(|e| e.to_string())?;
        Ok(self.gpu.preview_transmission())
    }

    /// The ambient particle instance as the host of a joint preview frame
    /// (the Hydra heads' HydraMissile joins its weighted accumulation and resolve).
    pub(super) fn particles(&self) -> &MapParticlesGpu {
        &self.gpu
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Vec3};

    #[test]
    #[ignore = "loads installed actor, timeline and original detonation packages"]
    fn installed_suicide_minion_timed_effects() {
        use d2r_bestiary::{page, support::NoEngine};
        use super::super::{load_for, source_for};

        let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let catalogue = d2r_ui::bestiary::load_catalogue(&read, None).unwrap();
        let mut bestiary = d2r_ui::bestiary::Bestiary::default();
        bestiary.wait_loaded().unwrap();
        for i in 1..=11 {
            let id = format!("suicideminion{i}");
            let entry = catalogue.entries.iter().find(|e| e.id == id).unwrap();
            let info = catalogue.tables.info(entry, &NoEngine);
            assert!(info.skills.is_empty(), "{id}");
            let cold = page::suicide_detonation_cold(&id);
            let pick = page::anim_picks(&info, &catalogue.tables).into_iter()
                .find(|pick| pick.key.as_deref() == Some("DT")).unwrap();
            assert_eq!(pick.label, if i == 8 { "Detonate (Cold Demo)" } else { "Death / Detonate" });
            assert!(bestiary.select_by_name(&id) && bestiary.pick_anim("DT"));
            let serial = bestiary.preview_serial();
            assert!(bestiary.pick_anim("DT"));
            assert_eq!(bestiary.preview_serial(), serial + 1, "{id}: replay");
            let preview = source_for(page::SUICIDE_MINION_HD, Some(&id), None, &read)
                .unwrap_or_else(|err| panic!("{id}: {err}"));
            let head = preview.definition.models.iter().find(|part| part.part == "head").unwrap();
            assert_eq!(head.variant, if (4..=6).contains(&i) { "med" } else { "hvy" }, "{id}");
            let placements: Vec<_> = timed_fx::detonation(&read, cold).into_iter()
                .map(|(_, _, event)| event.unwrap()).collect();
            assert_eq!(placements[0].local[13], 5.5);
            assert_eq!(placements.len(), if i == 8 { 3 } else { 1 });
            if i == 8 {
                assert_eq!(placements[1].local[13], 0.);
                assert_eq!(placements[2].local[13], 5.25);
                assert!(placements[1..].iter().all(|event| event.time == 0.44));
            }
            println!("DET-ROW {id} head={} picker={} dispatch={} offsets={:?}", head.variant, pick.label, placements.len(),
                placements.iter().map(|event| (event.time, event.local[13])).collect::<Vec<_>>());
        }
        let zombie = catalogue.entries.iter().find(|e| e.id == "zombie1").unwrap();
        assert!(!page::supports_suicide_detonation(&catalogue.tables.info(zombie, &NoEngine)));
        assert!(bestiary.select_by_name("zombie1") && bestiary.pick_anim("DT"));
        let serial = bestiary.preview_serial();
        assert!(bestiary.pick_anim("DT"));
        assert_eq!(bestiary.preview_serial(), serial, "ordinary control keeps prior reselection semantics");
        let unit = load_for(&root, page::SUICIDE_MINION_HD, Some("suicideminion8"), None, None, &wgpu::Limits::default())
            .unwrap();
        let layers = unit.layer_visibility.as_ref().unwrap();
        assert_eq!(layers.mask("death", 0.) & 30, 6);
        assert_eq!(layers.mask("death", 0.30001) & 30, 16);
        assert!(layers.mask("dead", 0.) & 16 != 0);
        assert_ne!(unit.set.preview_hidden_layers(layers.mask("death", 0.)),
            unit.set.preview_hidden_layers(layers.mask("death", 0.30001)));
        assert_eq!(unit.set.duration("death").unwrap(), 2.);
        let timeline = unit.timeline.as_ref().unwrap();
        assert!(timeline.placements("suicideminion8", "cpu/DT", "death").is_empty());
        let events: Vec<_> = timed_fx::detonation(&read, true).into_iter()
            .map(|(_, _, event)| event.unwrap()).collect();
        let effects = PreparedEffects::timed(&root, &unit.set, "suicideminion8", "cpu/DT", &events, &Default::default());
        assert_eq!(effects.sources.len(), 3);
        for effect in &effects.sources {
            let schedule = effect.schedule.as_ref().unwrap();
            let mut instance = effect.instance(None).unwrap();
            let mut first = None;
            let mut last = None;
            let mut peak = 0;
            for tick in 0..180 {
                instance.tick_frame(1. / 60.).unwrap();
                let visible = effect.source.frames(&instance).unwrap().iter().filter(|frame| enabled(frame)).count();
                if visible > 0 {
                    first.get_or_insert(tick);
                    last = Some(tick);
                    peak = peak.max(visible);
                }
            }
            assert!(peak > 0 && last > first, "{}", schedule.program);
            println!("DET-FX {} time={:.3} records={} visible={first:?}..{last:?} peak={peak} light_renderers={}",
                schedule.program, schedule.time, effect.source.effect.records.len(), effect.lights.len());
        }
        let afflicted = load_for(&root, "bighead1", None, None, None, &wgpu::Limits::default()).unwrap();
        let timeline = afflicted.timeline.as_ref().unwrap();
        let events = timeline.placements("bighead1", "cpu/A2", "attack2");
        assert_eq!(events.len(), 1);
        assert!((events[0].time - 0.1).abs() < 1e-6);
        let effects = PreparedEffects::timed(&root, &afflicted.set, "bighead1", "cpu/A2", &events, &Default::default());
        assert_eq!(effects.sources.len(), 1);
        println!("DET-GENERIC actor=bighead1 mode=A2 clip=attack2 time={:.6} socket={} reference={} records={}",
            events[0].time, events[0].bone, events[0].program, effects.sources[0].source.effect.records.len());
    }

    #[test]
    #[ignore = "reads installed Wraith catalogue, materials and particle programs"]
    fn installed_wraith_particle_palette() {
        use super::super::boss_appearance::Encounter;
        let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let game = d2r_assets::gamefiles::require();
        let catalogue = d2r_ui::bestiary::load_catalogue(&|path| game.read(path).map_err(|e| e.to_string()), None).unwrap();
        let table = &catalogue.tables.monstats;
        for (id, expected) in [("wraith1", 2), ("wraith2", 3), ("wraith3", 4), ("wraith4", 5), ("wraith5", 6),
            ("wraith6", 2), ("wraith7", 2), ("wraith8", 2), ("wraith9", 2)] {
            let row = table.find("Id", id).unwrap();
            let trans_lvl = table.get(row, "TransLvl").parse::<i32>().unwrap();
            assert_eq!(trans_lvl + 2, expected, "{id}");
            assert_eq!(catalogue.tables.hd_dirs[id], "wraith1", "{id}");
            if matches!(id, "wraith3" | "wraith8" | "wraith9") {
                assert_eq!(table.get(row, "NameStr"), "Specter");
            }
            if !matches!(id, "wraith1" | "wraith3") {
                continue;
            }
            let unit = super::super::load_monster_preview(&root, &catalogue.tables.hd_dirs[id], None, None,
                Some(Encounter::MaterialVariant(trans_lvl)), false, &wgpu::Limits::default()).unwrap();
            let effects = unit.effects.as_ref().unwrap();
            assert_eq!(effects.color_variant, Some(expected));
            assert_eq!(unit.appearance.as_ref().unwrap().entry, expected as usize);
            for (suffix, offset) in [("wraith1_objectFX.particles", 112), ("wraith1_neutral_lwrist.particles", 112),
                ("wraith1_neutral_rwrist.particles", 112), ("wraith1_neutral_lwing.particles", 220),
                ("wraith1_neutral_rwing.particles", 220), ("wraith1_neutral.particles", 220)] {
                let source = effects.sources.iter().find(|source| source.source.effect.key.ends_with(suffix)).unwrap();
                for (config, textures) in source.source.configs.iter().zip(&source.source.effect.textures) {
                    if packaging::is_wraith_wing_program(&source.source.effect.key)
                        && (config.layer, config.renderer) == (2, 0)
                    {
                        for (cached, path) in textures.iter().zip(packaging::WRAITH_WING_NOISE) {
                            assert_eq!(cached.extension().unwrap(), "texture", "{id}/{suffix}");
                            let original = game.read(path).unwrap();
                            let texture = d2r_assets::texture::read_texture(&original).unwrap();
                            assert_eq!(texture.format, d2r_assets::texture::Format::Bc4);
                            assert_eq!((texture.width, texture.height, texture.mips.len()), (512, 512, 10));
                            assert_eq!(std::fs::read(cached).unwrap(), original);
                        }
                        assert!(textures[2..].iter().all(|path| path.extension().unwrap() == "png"));
                    } else {
                        assert!(textures.iter().all(|path| path.extension().unwrap() == "png"), "{id}/{suffix}");
                    }
                }
                let compare = |selector| {
                    let mut instance = source.instance(selector).unwrap();
                    instance.tick_frame(1. / 60.).unwrap();
                    instance.tick_frame(1. / 60.).unwrap();
                    source.source.frames(&instance).unwrap()
                };
                let legacy = compare(None);
                let installed = compare(effects.color_variant);
                let (legacy, installed) = legacy.iter().zip(&installed)
                    .find(|(a, b)| enabled(a) && enabled(b)).expect("live slot in both palettes");
                let word = |f: &ParticleFrame, offset: usize| f32::from_le_bytes(f.sample[offset..offset + 4].try_into().unwrap());
                if offset == 112 {
                    let rgb = |f| [112, 116, 120].map(|offset| word(f, offset));
                    assert_eq!(rgb(legacy), [0.; 3], "{id}/{suffix}");
                    let [r, g, b] = rgb(installed);
                    assert!(if expected == 2 { b > g && g > r } else { r > g && g > b }, "{id}/{suffix}: {r} {g} {b}");
                } else {
                    let expected_atlas_v = if expected == 2 { 0.02 } else { 0.35333335 };
                    assert!((word(installed, offset) - expected_atlas_v).abs() < 1e-6, "{id}/{suffix}");
                    assert!(word(legacy, offset) < 0.);
                }
            }
        }
    }

    #[test]
    #[ignore = "loads installed monster models and their authored presentation programs"]
    fn bestiary_authored_monster_effects() {
        let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let _ = d2r_assets::gamefiles::require();
        let limits = wgpu::Limits::default();
        let world = Mat4::IDENTITY.to_cols_array();
        for (dir, required) in [
            ("wraith1", vec!["vfx_wraith1_neutral.particles", "vfx_wraith1_neutral_lwing.particles",
                "vfx_wraith1_neutral_rwing.particles", "vfx_wraith1_neutral_lwrist.particles",
                "vfx_wraith1_neutral_rwrist.particles", "vfx_wraith1_objectFX.particles"]),
            ("flyingscimitar", vec!["vfx_flyingscimitar.particles"]),
            ("firegolem", vec!["vfx_fire_golem_head_fire.particles", "vfx_fire_golem_RShoulder_fire.particles",
                "vfx_fire_golem_LShoulder_fire.particles", "vfx_fire_golem_back_fire.particles"]),
        ] {
            let unit = super::super::load_preview_actor(&root, dir, None, None, &limits).unwrap();
            let effects = unit.effects.as_ref().unwrap();
            let actual: Vec<_> = effects.names().collect();
            for name in required {
                assert_eq!(actual.iter().filter(|path| path.ends_with(name)).count(), 1, "{dir}/{name}");
            }
            let clip = if unit.clouds.contains_key("neutral") { "neutral" } else { &unit.set.clips()[0].0 };
            let duration = unit.set.duration(clip).unwrap();
            let mut live_mounts = 0;
            let mut live_contexts = 0;
            for source in &effects.sources {
                let mut instance = source.instance(effects.color_variant).unwrap();
                let mut mount_state = None;
                let mut live = false;
                for tick in 1..=60 {
                    let pose = unit.set.pose_matrices(clip, (tick as f32 / 60.) % duration).unwrap();
                    if let Some(mount) = &source.mount {
                        advance_mounted(&mut instance, mount.in_actor_space(&pose), &world, &world, tick, &mut mount_state).unwrap();
                    } else {
                        advance(&mut instance, &world, &world, tick).unwrap();
                    }
                    let frames = source.posed_frames(&instance, |part| {
                        let mut vertices = Vec::new();
                        effects.parts[part].posed(&pose.skin, &world, &mut vertices);
                        Ok(vertices)
                    }).unwrap();
                    live |= frames.iter().any(enabled);
                }
                live_mounts += usize::from(live && source.mount.is_some());
                live_contexts += usize::from(live && source.context_parts.iter().any(Option::is_some));
            }
            assert!(live_mounts > 0, "{dir}: no live attached draw");
            if dir == "wraith1" {
                assert!(live_contexts > 0, "{dir}: no live posed ObjectFX draw");
                assert!(!actual.iter().any(|path| path.ends_with("_left_objectFX.particles") || path.ends_with("_right_objectFX.particles")));
            }
            println!("906 authored effect CPU {dir}: sources={actual:?}, live_mounts={live_mounts}, live_contexts={live_contexts}");
        }
        let ordinary = super::super::load_preview_actor(&root, "fallen1", None, None, &limits).unwrap();
        assert!(ordinary.effects.is_none());
    }

    #[test]
    #[ignore = "loads installed Hadriel and ObjectFX controls with their native presentation programs"]
    fn bestiary_hadriel_wings() {
        let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let _ = d2r_assets::gamefiles::require();
        let legacy = root.join(".local/extracted");
        // Only the angel wing programs name their own General.Mesh on the animated-model renderer.
        for (program, own) in [
            ("data/hd/vfx/particles/character/npc/malachai/vfx_malachai_wing_objFX.particles", true),
            ("data/hd/vfx/particles/character/npc/malachai/vfx_malachai_wingShell_objFX.particles", true),
            ("data/hd/vfx/particles/character/npc/tyrael1/vfx_tyrael_wings.particles", true),
            ("data/hd/vfx/particles/character/npc/izualghost/vfx_izualghost_topWings_objFX.particles", false),
            ("data/hd/vfx/particles/character/enemy/wraith1/vfx_wraith1_objectFX.particles", false),
            ("data/hd/vfx/particles/character/enemy/ancientbarb1/vfx_ancientbarb1_objfx.particles", false),
        ] {
            assert_eq!(names_own_object_mesh(&legacy, program).unwrap(), own, "{program}");
        }
        let world = Mat4::from_scale_rotation_translation(
            Vec3::splat(1.25), glam::Quat::from_rotation_y(0.91), Vec3::new(610., 0., 170.),
        ).to_cols_array();
        let view = Mat4::IDENTITY.to_cols_array();
        let unit = super::super::load_preview_actor(&root, "malachai", None, None, &wgpu::Limits::default()).unwrap();
        assert!(unit.set.mesh_count() > 0 && !unit.clouds.is_empty(), "missing posed Hadriel body");
        let clip = ["neutral", "idle"].into_iter().find(|name| unit.clouds.contains_key(*name))
            .unwrap_or_else(|| unit.set.clips()[0].0.as_str());
        let pose = unit.set.pose_matrices(clip, 0.2).unwrap();
        let fx = unit.effects.as_ref().unwrap();
        let mut wings: Vec<_> = fx.sources.iter().map(|source| {
            assert!(source.authored && !source.position_only && source.mount.is_none(), "{}", source.entity);
            assert!(!names_own_object_mesh_in(&source.source.program), "{}: default mesh still bound", source.entity);
            let parts: Vec<_> = source.context_parts.iter().flatten().map(|&part| fx.parts[part].mesh.clone()).collect();
            assert!(!parts.is_empty(), "{}: no posed owning-model draw", source.entity);
            let (emitter, context) = effect_world(false, &world);
            assert_eq!(emitter, world);
            let mut inst = instance(&source.source, true).unwrap();
            let mut peak = 0;
            for age in 1..=60 {
                advance(&mut inst, &emitter, &view, age).unwrap();
                let frames = source.posed_frames(&inst, |part| {
                    let mut posed = Vec::new();
                    fx.parts[part].posed(&pose.skin, &context, &mut posed);
                    Ok(posed)
                }).unwrap();
                peak = peak.max(frames.iter().filter(|frame| frame.side.contains_key(OBJFX_SIDE)).count());
            }
            assert!(peak > 0, "{}: no drawable posed wing packet", source.source.effect.key);
            println!("HADRIEL_WINGS {} {}: meshes {parts:?}, peak {peak}", source.entity, source.source.effect.key);
            source.entity.clone()
        }).collect();
        wings.sort();
        assert_eq!(wings, ["entity_wings", "entity_wings_vfxshell"]);
    }

    #[test]
    #[ignore = "loads installed Tyrael actors and their native presentation programs"]
    fn bestiary_tyrael_preview() {
        let root = std::path::PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").unwrap());
        let game = d2r_assets::gamefiles::require();
        let catalogue = d2r_ui::bestiary::load_catalogue(&|path| game.read(path).map_err(|e| e.to_string()), None).unwrap();
        let world = Mat4::from_scale_rotation_translation(
            Vec3::splat(1.25), glam::Quat::from_rotation_y(0.91), Vec3::new(610., 0., 170.),
        ).to_cols_array();
        let view = Mat4::IDENTITY.to_cols_array();
        for (id, position_only, has_light) in [("tyrael1", true, true), ("tyrael2", false, false), ("tyrael3", false, false)] {
            let rig = &catalogue.tables.hd_dirs[id];
            assert_eq!(rig, id);
            let unit = super::super::load_preview_actor(&root, rig, None, None, &wgpu::Limits::default())
                .unwrap_or_else(|error| panic!("{id}: {error}"));
            assert!(unit.set.mesh_count() > 0 && !unit.clouds.is_empty(), "{id}: missing posed body");
            let clip = ["neutral", "idle"].into_iter().find(|name| unit.clouds.contains_key(*name))
                .unwrap_or_else(|| unit.set.clips()[0].0.as_str());
            let pose = unit.set.pose_matrices(clip, 0.2).unwrap();
            let fx = unit.effects.as_ref().unwrap();
            assert_eq!(fx.sources.len(), 2, "{id}");
            assert_eq!(fx.light.is_some(), has_light, "{id}");
            let mut active = Vec::new();
            for source in &fx.sources {
                assert_eq!(source.position_only, position_only, "{id}");
                let (emitter, context) = effect_world(source.position_only, &world);
                if position_only {
                    assert_eq!(&emitter[..12], &view[..12], "{id}: emitter inherited orientation");
                } else {
                    assert_eq!(emitter, world, "{id}: emitter lost source parent basis");
                }
                let mut inst = instance(&source.source, true).unwrap();
                let mut peak = 0;
                for age in 1..=60 {
                    advance(&mut inst, &emitter, &view, age).unwrap();
                    let frames = source.posed_frames(&inst, |part| {
                        let mut posed = Vec::new();
                        let mut expected = Vec::new();
                        fx.parts[part].posed(&pose.skin, &context, &mut posed);
                        fx.parts[part].posed(&pose.skin, &world, &mut expected);
                        assert!(posed.iter().zip(expected).all(|((p, _), (want, _))| {
                            Mat4::from_cols_array(&emitter).transform_point3(Vec3::from_array(*p))
                                .distance(Vec3::from_array(want)) < 0.001
                        }), "{id}: wing mesh detached from the posed actor");
                        Ok(posed)
                    }).unwrap();
                    peak = peak.max(frames.iter().filter(|frame| frame.side.contains_key(OBJFX_SIDE)).count());
                }
                assert!(peak > 0, "{id}: {} has no drawable posed wing packet", source.source.effect.key);
                active.push((source.source.effect.key.as_str(), peak));
            }
            let light_records = if let Some(light) = &fx.light {
                let mut inst = light.instance().unwrap();
                let mount = mat(&pose.world[light.bone], &world);
                let expected = Mat4::from_cols_array(&mount).transform_point3(Vec3::new(2., 15., -5.));
                let mut admitted = 0;
                for age in 1..=60 {
                    let points = light.points(&mut inst, &pose, &world, &view, age).unwrap();
                    let samples = light_samples(&inst, &light.plans, &light.renderers, &mount);
                    for sample in samples.iter().filter(|s| s.record().is_some()) {
                        assert!(Vec3::from_array(sample.position).distance(expected) < 0.001, "{id}: wrong bone transform");
                        assert_eq!(sample.power, 23000.);
                        assert_eq!(sample.range, 22.);
                    }
                    admitted += points.len();
                }
                assert!(admitted > 0, "{id}: authored geometry light never reached the grid");
                admitted
            } else { 0 };
            println!("TYRAEL_PREVIEW {id} {clip}: body meshes {}, wings {active:?}, position-only {position_only}, light records {light_records}",
                unit.set.mesh_count());
        }
        let ordinary = super::super::load_preview_actor(&root, "charsi", None, None, &wgpu::Limits::default()).unwrap();
        assert!(ordinary.set.mesh_count() > 0 && ordinary.effects.is_none());
    }
}

#[cfg(test)]
mod shape_frame_tests {
    use super::Package;
    use d2r_render::prepared::shape_frame;

    /// shape_frame: Bestiary object effects (context-free packages; every generation one above v0.0.126) keep an
    /// own key per frame. Candidates whose package cannot be prepared at all (unported particle functions) are listed
    /// and skipped; every preparable one is audited and its frame dependence printed.
    #[test]
    #[ignore = "installed game files (D2R_GAME_FILES): prepares the package under both Shape frames in a scratch cache; run alone with --test-threads=1"]
    fn shape_frame_object_effect_identity() {
        use d2r_assets::prepared::{Cache, Mode, Preparer};
        let source = shape_frame::installed();
        let mut audited = 0;
        for program in [
            super::WILLOWISP_CAST,
            "data/hd/vfx/particles/character/enemy/firegolem/vfx_fire_golem_head_fire.particles",
            "data/hd/vfx/particles/character/enemy/wraith1/vfx_wraith1_objectFX.particles",
            "data/hd/vfx/particles/character/enemy/flyingscimitar/vfx_flyingscimitar.particles",
            "data/hd/vfx/particles/character/enemy/lightningspire/fx_lightningspire_ambient_ball.particles",
        ] {
            let package = Package { program, context: None, context_override: false, authored: false, timed: false };
            let name = program.rsplit('/').next().unwrap().trim_end_matches(".particles");
            let probe = shape_frame::scratch(&format!("bestiary-object-probe-{name}"));
            let _ = std::fs::remove_dir_all(&probe);
            if let Err(e) = Cache::open(&probe, Mode::On).and_then(|c| c.ensure(&package, &*source)) {
                println!("shapeframe skip {name}: not preparable in the default frame: {}", e.0.lines().next().unwrap_or(""));
                continue;
            }
            let version = package.version();
            let audit = shape_frame::audit(&package, Some(version - 1), &*source, &shape_frame::scratch(&format!("bestiary-object-{name}"))).unwrap();
            println!("shapeframe object effect {name}: frame_dependent={}", audit.frame_dependent());
            audited += 1;
        }
        assert!(audited > 0, "no preparable Bestiary object effect candidate");
    }
}
