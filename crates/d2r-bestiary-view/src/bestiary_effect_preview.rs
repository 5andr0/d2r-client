//! Prepared original particle programs and 60 Hz Bestiary instances.

use std::{collections::{BTreeMap, BTreeSet}, path::Path, sync::Arc};

use glam::{Mat4, Vec3};
use d2r_assets::prepared::{self, Inputs, Outputs, Preparer};
use d2r_particles::pvm::{EffectInstance, EffectProgram, InstanceConfig, SeedPolicy, runtime::{RuntimeError, ViewInput}, set::root_word_policy};
use d2r_render::map_particles::{ParticleDraw, ParticleEffect, ParticleInstance, M4, ParticleStreamer, mat, translate};
use d2r_render::map_particles::cast::{AFTER_RANGE_CAP_S, MissilePlan, VARIANT_SEEDS, missile_instance_config};
use d2r_render::map_particles::diablo::{CLASSIC_HZ, heading_quat};
use d2r_render::map_particles::live_skull::enabled;
use d2r_render::map_particles::native_particles::NativeEffect;
use d2r_render::prepared::packaging::{self, SimulationHost, PackOptions, EffectSimulation, EffectSpec};

use super::skull::SkullFlight;

pub(super) const HZ: f64 = 60.0;
pub(super) const DT: f32 = 1.0 / HZ as f32;
// Capture horizon used to size the original render records. Live particle age follows the programs.
pub(super) const CAPTURE_FRAMES: usize = 180;
const FORWARD: [f32; 3] = [0.0, 0.0, 1.0];

#[derive(Clone, Debug)]
pub(super) enum Sim {
    Flash { active_s: f32 },
    Impact { active_s: f32, offset: [f32; 3] },
    NativeMissileFlight { speed: f32, range_frames: f32, offset: [f32; 3], root_word: u32 },
    SourceViewMissile { speed: f32, range_frames: f32, offset: [f32; 3], root_word: u32 },
    CurseMissileFlight { speed: f32, range_frames: f32, offset: [f32; 3] },
    CurseArea { range_frames: f32, offset: [f32; 3] },
    CurseMounted { active_s: f64, offset: [f32; 3], field_limit: usize },
    MissileImpact { range_frames: f32, offset: [f32; 3] },
    NativeFlash { active_s: f32, root_word: u32 },
    AndarielFlash { active_s: f32, root_word: u32 },
    NativeRing { range_frames: f32, offset: [f32; 3], distances: Arc<[f32]>, root_word: u32 },
}

impl Sim {
    pub(super) fn native_missile(plan: &MissilePlan) -> Self {
        Self::NativeMissileFlight {
            speed: plan.speed_world_per_s,
            range_frames: plan.range_frames,
            offset: plan.offset,
            root_word: root_word_policy(&plan.program, 0),
        }
    }

    pub(super) fn source_view_missile(plan: &MissilePlan) -> Self {
        Self::SourceViewMissile { speed: plan.speed_world_per_s, range_frames: plan.range_frames, offset: plan.offset, root_word: root_word_policy(&plan.program,0) }
    }

    pub(super) fn flight_timing(&self) -> Option<(f32, f32)> {
        match *self {
            Self::NativeMissileFlight { speed, range_frames, .. } | Self::SourceViewMissile { speed, range_frames, .. } => Some((speed, range_frames / CLASSIC_HZ)),
            _ => None,
        }
    }

    pub(super) fn source_view(&self) -> bool { matches!(self, Self::Impact { .. } | Self::SourceViewMissile { .. }) }

    fn reserves_ribbon_storage(&self) -> bool { matches!(self, Self::CurseMissileFlight { .. } | Self::SourceViewMissile { .. }) }

    pub(super) fn pose(&self, inst: &mut EffectInstance, age: f32) {
        let (offset, speed, limit) = match *self {
            Self::Flash { active_s } | Self::NativeFlash { active_s, .. } | Self::AndarielFlash { active_s, .. } => return inst.set_effect_running(age < active_s),
            Self::Impact { active_s, offset } => (offset, 0.0, active_s),
            Self::NativeMissileFlight { speed, range_frames, offset, .. } | Self::SourceViewMissile { speed, range_frames, offset, .. } | Self::CurseMissileFlight { speed, range_frames, offset } =>
                (offset, speed, range_frames / CLASSIC_HZ),
            Self::CurseArea { .. } | Self::CurseMounted { .. } => unreachable!("curse effect uses its source-owned caller"),
            Self::MissileImpact { range_frames, offset } => (offset, 0.0, range_frames / 25.0),
            Self::NativeRing { offset, ref distances, .. } => return ring_pose(inst, distances, offset, FORWARD, f64::from(age)),
        };
        let mut translation = offset;
        translation[2] += age.min(limit) * speed;
        inst.set_owner_pose(translation, heading_quat(FORWARD));
        if matches!(self, Self::NativeMissileFlight { .. } | Self::SourceViewMissile { .. } | Self::CurseMissileFlight { .. }) {
            inst.set_owner_velocity(if age < limit { [0.0, 0.0, speed] } else { [0.0; 3] });
        }
        if age >= limit && !inst.is_stopped() { inst.stop_effect(); }
    }

    pub(super) fn start(&self, program: Arc<EffectProgram>) -> Result<EffectInstance, RuntimeError> {
        self.start_sequence(program, 0)
    }

    fn start_sequence(&self, program: Arc<EffectProgram>, sequence: u64) -> Result<EffectInstance, RuntimeError> {
        if matches!(self, Self::CurseArea { .. } | Self::CurseMounted { .. }) {
            return Err(RuntimeError("source-owned curse effect cannot use ordinary instance construction".into()));
        }
        if let Self::SourceViewMissile { range_frames, root_word, .. } = *self {
            return EffectInstance::new_with_source_scene_view(program, missile_instance_config(root_word, sequence, range_frames));
        }
        if let Self::NativeMissileFlight { range_frames, root_word, .. } = *self {
            return EffectInstance::new(program, missile_instance_config(root_word, sequence, range_frames));
        }
        let missile_frames = match *self {
            Self::CurseMissileFlight { range_frames, .. } | Self::MissileImpact { range_frames, .. }
            | Self::NativeRing { range_frames, .. } => Some((range_frames, 25.0)),
            _ => None,
        };
        let mut cfg = InstanceConfig { missile_frames, ..Default::default() };
        if let Self::NativeFlash { root_word, .. } | Self::NativeRing { root_word, .. } = *self {
            cfg.seed = SeedPolicy::Native { root_word };
            cfg.native_axes = true;
        }
        if let Self::AndarielFlash { root_word, .. } = *self {
            // The original cast queries the inverse owner transform. Use the same
            // pose-history host as live gameplay, for this single verified function.
            if !program.reference_stubs.is_empty() || program.probe_host_functions != ["xform_w2l_f_masked_float3_int_pCtxS"] {
                return Err(RuntimeError("unexpected Andariel cast host input".into()));
            }
            cfg.seed = SeedPolicy::Native { root_word };
            cfg.native_axes = true;
            return d2r_render::map_particles::cast::new_instance(program, cfg);
        }
        if self.source_view() {
            EffectInstance::new_with_source_scene_view(program, cfg)
        } else {
            EffectInstance::new(program, cfg)
        }
    }

    fn with_root_word(&self, root_word: u32) -> Option<Self> {
        match *self {
            Self::NativeMissileFlight { speed, range_frames, offset, .. } =>
                Some(Self::NativeMissileFlight { speed, range_frames, offset, root_word }),
            Self::SourceViewMissile { speed, range_frames, offset, .. } => Some(Self::SourceViewMissile { speed, range_frames, offset, root_word }),
            Self::NativeFlash { active_s, .. } => Some(Self::NativeFlash { active_s, root_word }),
            Self::AndarielFlash { active_s, .. } => Some(Self::AndarielFlash { active_s, root_word }),
            Self::NativeRing { range_frames, offset, ref distances, .. } => Some(Self::NativeRing { range_frames, offset, distances: distances.clone(), root_word }),
            _ => None,
        }
    }
}

/// Interpolate the original 25 Hz accelerated missile distances on the 60 Hz VFX clock.
pub(super) fn ring_motion(distances: &[f32], age: f64) -> (f32, f32) {
    let tick = age.max(0.0) * 25.0;
    let last = distances.len() - 1;
    if tick >= last as f64 {
        (distances[last], 0.0)
    } else {
        let index = tick.floor() as usize;
        let step = distances[index + 1] - distances[index];
        (distances[index] + step * tick.fract() as f32, step * 25.0)
    }
}

pub(super) fn ring_pose(inst: &mut EffectInstance, distances: &[f32], offset: [f32; 3], dir: [f32; 3], age: f64) {
    let (distance, speed) = ring_motion(distances, age);
    if age * 25.0 >= (distances.len() - 1) as f64 && !inst.is_stopped() { inst.stop_effect(); }
    inst.set_owner_pose(std::array::from_fn(|axis| offset[axis] + dir[axis] * distance), heading_quat(dir));
    inst.set_owner_velocity(dir.map(|axis| axis * speed));
}

impl EffectSimulation for Sim {
    fn instance(&self, program: Arc<EffectProgram>) -> Result<EffectInstance, String> {
        self.start(program).map_err(|e| e.0)
    }

    fn before_frame(&self, inst: &mut EffectInstance, frame: usize) {
        self.pose(inst, frame as f32 * DT);
    }

    fn tick_frame(&self, inst: &mut EffectInstance, frame: usize) -> Result<(), RuntimeError> {
        if matches!(self, Self::CurseMissileFlight { .. }) {
            // Alternate the two explicit views used by the full playback control.
            // Stations are relative to its caster anchor. The live renderer has its own View.
            let eye = if frame % 2 == 0 { Vec3::new(9.0, 18.0, -21.0) } else { Vec3::new(-15.0, 11.0, -9.0) };
            let view = Mat4::look_at_rh(eye, Vec3::new(-1.0, 0.0, 6.0), Vec3::Y).to_cols_array();
            inst.set_view(ViewInput { view });
        }
        if !self.source_view() { return inst.tick_frame(DT); }
        // Explicit capture camera for packet sizing only. Live instances receive the active frame View.
        let view = Mat4::look_at_rh(Vec3::new(10.0, 20.0, -35.0), Vec3::ZERO, Vec3::Y).to_cols_array();
        inst.tick_with_source_scene_view(DT, ViewInput { view })
    }

    fn label(&self) -> String { format!("{self:?}") }

    fn reseeded(&self, root_word: u32) -> Option<SimulationHost> {
        self.with_root_word(root_word).map(|sim| SimulationHost(Arc::new(sim)))
    }
}

enum GameplayPack<'a> {
    Missile(&'a MissilePlan),
    Overlay(&'a d2r_render::map_particles::cast::CasterPlan),
}

struct Package<'a> {
    scope: &'a str,
    label: &'a str,
    phase: &'a str,
    program: &'a str,
    sim: Sim,
    frames: usize,
    gameplay: Option<GameplayPack<'a>>,
}

impl Package<'_> {
    fn lightning_target(&self) -> bool {
        self.scope == "bestiary-mephisto" && d2r_render::map_particles::castapi::units::is_hit_program(self.program)
    }

    fn glacial_impact_atlas_is_screen_aligned(&self) -> bool {
        self.scope == "bestiary-glacial" && self.phase == "impact"
            && d2r_render::map_particles::castapi::state::atlas_screen_aligned(self.program)
    }
}

impl Preparer for Package<'_> {
    fn kind(&self) -> String { self.scope.into() }
    // 3 / 2: shape_frame Shape samples in the graph's Y-up frame (Mephisto missile explosion, poison smoke puff).
    fn version(&self) -> u32 { if self.lightning_target() { 3 } else { 2 } }
    fn label(&self) -> String { format!("{} {}", self.label, self.phase) }
    fn params(&self) -> Vec<u8> {
        let mut params = self.params_before_shape_frame();
        params.extend_from_slice(d2r_particles::pvm::bind::shape_frame_tag().as_bytes()); // shape_frame: own key under D2R_SHAPE_FRAME=0
        params.extend_from_slice(packaging::pack_params().as_bytes()); // The pack-time switches the cast entry names (empty by default)
        params
    }
    fn prepare(&self, input: &Inputs, out: &mut Outputs) -> d2r_assets::Result<()> {
        self.prepare_package(input, out)
    }
}

impl Package<'_> {
    fn params_before_shape_frame(&self) -> Vec<u8> {
        if let Some(GameplayPack::Overlay(plan)) = self.gameplay {
            return serde_json::to_vec(&("gameplay caster pack", self.phase, plan)).unwrap();
        }
        if let Some(GameplayPack::Missile(plan)) = self.gameplay {
            let mut params = serde_json::to_vec(&("gameplay missile pack", self.phase, plan)).unwrap();
            params.extend_from_slice(d2r_render::map_particles::cast::missile_pack_params(&plan.program).as_bytes()); // Switch token, empty for unaffected programs
            return params;
        }
        let ribbon = if self.sim.reserves_ribbon_storage() { " / alternating explicit curse Views and whole ribbon storage" } else { "" };
        let atlas = if self.glacial_impact_atlas_is_screen_aligned() { " / gameplay ice impact screen-aligned atlas" } else { "" };
        format!("{} {} {:?} {} frames / original lit soft variants / explicit sizing View (10,20,-35) / strict{ribbon}{atlas}", self.phase, self.program, self.sim, self.frames).into_bytes()
    }
    fn spec_and_options(&self) -> (EffectSpec, PackOptions) {
        if let Some(GameplayPack::Overlay(plan)) = self.gameplay {
            use d2r_render::map_particles::cast::{caster_spec, EffectOverlay};
            let mut spec = caster_spec(plan);
            spec.key = self.phase.into();
            let options = PackOptions {
                host: Some(SimulationHost(Arc::new(EffectOverlay { sim: spec.sim.clone() }))),
                soft_all_records: true, painted_meshes: true, axial_quads: true,
                default_mesh_adapter: true, variant_seeds: VARIANT_SEEDS, ..Default::default()
            };
            return (spec, options);
        }
        if let Some(GameplayPack::Missile(plan)) = self.gameplay {
            use d2r_render::map_particles::cast::{missile_pack_spec, missile_pack_options};
            let mut spec = missile_pack_spec(plan);
            spec.key = self.phase.into();
            let options = missile_pack_options(&spec, plan, PackOptions {
                axial_quads: true, painted_meshes: true, soft_all_records: true,
                default_mesh_adapter: true, variant_seeds: VARIANT_SEEDS, ..Default::default()
            });
            return (spec, options);
        }
        let spec = EffectSpec { key: self.phase.into(), source: self.program.into(), frames: self.frames,
            sim: InstanceConfig::default(), soft_ps: true, atlas_screen_aligned: self.glacial_impact_atlas_is_screen_aligned(),
            lit: true, withhold_capsule_quads: false };
        let variant_seeds = match self.sim {
            _ if self.lightning_target() => VARIANT_SEEDS,
            Sim::NativeMissileFlight { .. } | Sim::SourceViewMissile { .. } => VARIANT_SEEDS,
            Sim::NativeFlash { .. } | Sim::NativeRing { .. } => d2r_render::map_particles::diablo::RING_X.len() as u32,
            _ => 0,
        };
        let host = match self.sim {
            _ if self.lightning_target() =>
                d2r_render::map_particles::castapi::units::impact_pack_host(),
            Sim::CurseArea { range_frames, offset } => SimulationHost(Arc::new(
                d2r_render::map_particles::castapi::curse_area::AreaCapture::new(self.program, offset, range_frames),
            )),
            Sim::CurseMounted { active_s, offset, field_limit } => SimulationHost(Arc::new(
                d2r_render::map_particles::castapi::curse_area::AreaCapture::new_mounted(self.program, offset, active_s)
                    .with_vector_fields(0.0, 1, field_limit),
            )),
            _ => SimulationHost(Arc::new(self.sim.clone())),
        };
        let options = PackOptions { host: Some(host), axial_quads: true, variant_seeds,
            ribbon_slots_power_of_two: self.sim.reserves_ribbon_storage() || self.lightning_target(),
            painted_meshes: true, soft_all_records: true, default_mesh_adapter: true, ..Default::default() };
        (spec, options)
    }

    fn prepare_package(&self, input: &Inputs, out: &mut Outputs) -> d2r_assets::Result<()> {
        let session = packaging::Session::new(input, self.scope)?;
        let (spec, mut options) = self.spec_and_options();
        // The wrist emits from a moving socket. Use its cast track when sizing the packaged render records.
        use crate::bestiary_view::fx::vampire_cast;
        if self.program.eq_ignore_ascii_case(vampire_cast::PROGRAM) {
            let config = InstanceConfig { native_axes: true, seed: SeedPolicy::Native {
                root_word: root_word_policy(self.program, 0),
            }, ..Default::default() };
            options.host = Some(vampire_cast::host(&session, config)?);
        }
        packaging::pack_with(&session, &spec, &options, out)?;
        session.write_textures(out)
    }
}

pub(super) struct Program {
    pub(super) effect: Arc<NativeEffect>,
    pub(super) sim: Sim,
    slots: BTreeMap<(usize, u64, bool), usize>,
    capture_frames: usize,
    extent_host: Option<SimulationHost>,
}

impl Program {
    pub(super) fn load(repo: &Path, phase: &str, key: &str, sim: Sim) -> Result<Self, String> {
        Self::load_in(repo, "bestiary-shaman", "Shaman", phase, key, sim)
    }

    pub(super) fn load_in(repo: &Path, scope: &str, label: &str, phase: &str, key: &str, sim: Sim) -> Result<Self, String> {
        Self::load_with_capture_frames(repo, scope, label, phase, key, sim, CAPTURE_FRAMES)
    }

    pub(super) fn load_with_capture_frames(repo: &Path, scope: &str, label: &str, phase: &str, key: &str,
        sim: Sim, frames: usize) -> Result<Self, String>
    {
        Self::load_package(repo, Package { scope, label, phase, program: key, sim, frames, gameplay: None })
    }

    pub(super) fn load_gameplay_missile(repo: &Path, scope: &str, phase: &str, plan: &MissilePlan) -> Result<Self, String> {
        Self::load_package(repo, Package {
            scope, label: &plan.skill_name, phase, program: &plan.program,
            sim: Sim::native_missile(plan), frames: CAPTURE_FRAMES, gameplay: Some(GameplayPack::Missile(plan)),
        })
    }

    pub(super) fn load_gameplay_overlay(repo: &Path, scope: &str, plan: &d2r_render::map_particles::cast::CasterPlan, life: f32) -> Result<Self, String> {
        Self::load_package(repo, Package {
            scope, label: &plan.overlay, phase: "caster-overlay", program: &plan.program,
            sim: Sim::Flash { active_s: life }, frames: CAPTURE_FRAMES, gameplay: Some(GameplayPack::Overlay(plan)),
        })
    }

    fn load_package(repo: &Path, package: Package<'_>) -> Result<Self, String> {
        let phase = package.phase;
        let key = package.program;
        let capture_frames = package.frames;
        let root = repo.join(".local/extracted");
        let (effect, extent_host) = if packaging::direct::bestiary_direct_pvm_on() {
            let session = packaging::direct::DirectSession::shared(&root).map_err(|e| e.0)?;
            let (spec, options) = package.spec_and_options();
            let host = options.host.clone();
            let effect = packaging::direct::bind_direct_effect_in(
                &session,
                &spec,
                &options,
                None,
                package.scope,
            )
            .map_err(|e| format!("{phase} {key}: {}", e.0))?;
            (effect, host)
        } else {
            let cache = prepared::Cache::open(&prepared::default_dir(), prepared::mode()).map_err(|e| e.to_string())?;
            let input = prepared::source_or(vec![root.clone()]);
            let entry = cache.ensure(&package, input.as_ref())
                .map_err(|e| format!("{phase} {key}: {e}"))?;
            let effect = ParticleEffect::load(key, &entry.dir.join(format!("bundles/fx-{phase}")), &entry.dir).map_err(|e| e.to_string())?;
            (effect, None)
        };
        let effect = NativeEffect::load(&root, effect).map_err(|e| e.to_string())?;
        if effect.configs.is_empty() || effect.ribbons.iter().flatten().any(|mode| *mode > 2) {
            return Err(format!("{phase}: no original draw records or unsupported ribbon mode"));
        }
        let mut slots = BTreeMap::<_, usize>::new();
        for (cfg, ribbon) in effect.configs.iter().zip(&effect.ribbons) {
            let count = slots.entry((cfg.layer, cfg.renderer, ribbon.is_some())).or_default();
            *count = (*count).max(cfg.particle + 1);
        }
        Ok(Self { effect: Arc::new(effect), sim: package.sim, slots, capture_frames, extent_host })
    }

    pub(super) fn verify_capacity(&self, inst: &EffectInstance) -> Result<(), String> {
        if self.effect.direct_pvm {
            // Direct PVM emits one draw per live particle/segment dynamically with no pre-baked slot cap.
            return Ok(());
        }
        for (&(layer, renderer, ribbon), &capacity) in &self.slots {
            let alive = inst.alive(layer);
            // NativeEffect joins each parent chain in self-ID order. Each
            // distinct live parent leaves one endpoint without a following segment.
            let upper_limit = if ribbon {
                let parents: BTreeSet<_> = inst.pools[layer].particles.iter()
                    .filter(|particle| !particle.is_dead()).map(|particle| particle.parent_self_id).collect();
                alive.saturating_sub(parents.len())
            } else { alive };
            if upper_limit > capacity {
                return Err(format!("{} layer {layer}/{renderer} needs up to {upper_limit} records for {alive} particles, has {capacity}", self.effect.effect.key));
            }
        }
        Ok(())
    }
}

pub(super) fn captured_extent(program: &Program) -> Result<[f32; 3], String> {
    let f32_at = |bytes: &[u8], field: usize| f32::from_le_bytes(bytes[field * 4..field * 4 + 4].try_into().unwrap());
    let vec3_at = |bytes: &[u8], field: usize| Vec3::from_array(std::array::from_fn(|i| f32_at(bytes, field + i)));
    let mut extent = [0.0f32, f32::INFINITY, f32::NEG_INFINITY];
    let mut include = |point: Vec3, margin: f32| {
        extent[0] = extent[0].max(point.x.hypot(point.z) + margin);
        extent[1] = extent[1].min(point.y - margin);
        extent[2] = extent[2].max(point.y + margin);
    };
    let effect = &program.effect.effect;
    let vertices_per_record: Vec<Vec<Vec3>> = effect
        .geometry
        .iter()
        .map(|g| g.0.chunks_exact(76).map(|v| vec3_at(v, 0)).collect())
        .collect();
    let mut include_packet = |index: usize, packet: &d2r_render::map_particles::ParticleFrame| -> Result<(), String> {
        if !enabled(packet) {
            return Ok(());
        }
        let vertices = &vertices_per_record[index];
        let center = vec3_at(&packet.sample, 0);
        let size = vec3_at(&packet.sample, 4);
        if let Some(a) = packet.side.get("source-plane5.d12") {
            let axis1 = vec3_at(a, 3);
            let right = vec3_at(a, 0)
                .cross(axis1)
                .try_normalize()
                .ok_or("captured particle plane has no source basis")?;
            let up = axis1.cross(right);
            let normal = right.cross(up).normalize();
            let (sin, cos) = f32_at(a, 6).sin_cos();
            for v in vertices {
                let xy = right * (v.x * cos + v.y * sin) + up * (v.y * cos - v.x * sin);
                include(center + xy * size.x + normal * v.z, 0.0);
            }
        } else if let Some(axis) = packet.side.get("axis-camera.d12") {
            // The two mode-3 caps (or the mode-4 capsule side) fit within this radius.
            let half_axis = vec3_at(axis, 0).length() * 0.5;
            let half_size = size.x.abs() * 0.5;
            let margin = if program.effect.configs[index].mode == 2 {
                half_axis.hypot(half_size)
            } else {
                half_axis + std::f32::consts::SQRT_2 * half_size
            };
            include(center, margin);
        } else {
            // Camera-facing quads may rotate in any direction about their captured centre.
            let radius = vertices.iter().map(|v| (*v * size).length()).fold(0.0, f32::max);
            include(center, radius);
        }
        Ok(())
    };
    if program.effect.direct_pvm {
        let host = program.extent_host.as_ref().ok_or("direct preview missing extent host")?;
        let mut inst = host.0.instance(program.effect.program.clone())?;
        for frame in 0..program.capture_frames {
            host.0.before_frame(&mut inst, frame);
            host.0.tick_frame(&mut inst, frame).map_err(|e| e.0)?;
            for (index, packet) in program.effect.frames_indexed(&inst).map_err(|e| e.to_string())? {
                include_packet(index, &packet)?;
            }
        }
    } else {
        for (index, record) in effect.records.iter().enumerate() {
            for frame in 0..record.frames {
                let packet = record.store.frame(frame).map_err(|error| error.to_string())?;
                include_packet(index, &packet)?;
            }
        }
    }
    if !extent.iter().all(|v| v.is_finite()) || extent[0] <= 0.0 {
        return Err(format!("{} has no finite original draw extent", effect.key));
    }
    Ok(extent)
}

pub(super) struct Live { pub(super) inst: EffectInstance, pub(super) born: f64, drew: bool }

impl Live {
    pub(super) fn from_source_instance(inst: EffectInstance, born: f64) -> Self { Self { inst, born, drew: false } }

    pub(super) fn new(program: &Program, born: f64) -> Result<Self, String> {
        let inst = program.sim.start(program.effect.program.clone()).map_err(|e| e.0)?;
        Ok(Self { inst, born, drew: false })
    }

    pub(super) fn new_native(program: &Program, born: f64, sequence: u64) -> Result<Self, String> {
        let root_word = root_word_policy(&program.effect.effect.key, sequence);
        let sim = program.sim.with_root_word(root_word).ok_or("preview program has no native seed policy")?;
        let inst = sim.start_sequence(program.effect.program.clone(), sequence).map_err(|e| e.0)?;
        Ok(Self { inst, born, drew: false })
    }

    pub(super) fn tick(&mut self, program: &Program, elapsed: f64, anchor: [f32; 3], view: &M4,
        before: impl FnMut(&mut EffectInstance, f64)) -> Result<(), String>
    {
        let due = ((elapsed - self.born).max(0.0) * HZ).floor() as u64 + 1;
        self.tick_until(program, due, anchor, view, before)
    }

    /// Advance to an absolute update count supplied by the owning preview clock.
    pub(super) fn tick_until(&mut self, program: &Program, due: u64, anchor: [f32; 3], view: &M4,
        mut before: impl FnMut(&mut EffectInstance, f64)) -> Result<(), String>
    {
        let view = ViewInput { view: mat(&translate(anchor), view) };
        while self.inst.frame < due {
            let age = self.inst.frame as f64 / HZ;
            before(&mut self.inst, age);
            if program.sim.source_view() {
                self.inst.tick_with_source_scene_view(DT, view).map_err(|e| e.0)?;
            } else {
                self.inst.set_view(view);
                self.inst.tick_frame(DT).map_err(|e| e.0)?;
            }
        }
        program.verify_capacity(&self.inst)
    }

    pub(super) fn unoccupied(&self) -> bool { (0..self.inst.pools.len()).all(|n| self.inst.alive(n) == 0) }

    pub(super) fn draw(&mut self, program: &Program, instance: u64, anchor: [f32; 3], stream: &mut ParticleStreamer, draws: &mut Vec<ParticleDraw>) -> Result<Option<usize>, String> {
        self.draw_world(program, instance, translate(anchor), stream, draws)
    }

    /// `draw` with a full instance frame (an actor-space mount such as the Vampire cast wrist).
    pub(super) fn draw_world(&mut self, program: &Program, instance: u64, world: M4, stream: &mut ParticleStreamer, draws: &mut Vec<ParticleDraw>) -> Result<Option<usize>, String> {
        let key = &program.effect.effect.key;
        stream.instances.insert(instance, ParticleInstance { serial: instance, window: (0, 0), key: key.clone(), world,
            spawned: self.born, entity_id: instance, source: key.clone(), owner: None, world_bounds: [0.0; 6] });
        let first = draws.len();
        draws.extend(program.effect.frames_indexed(&self.inst).map_err(|e| e.to_string())?.into_iter()
            .filter(|(_, data)| enabled(data)).map(|(record, data)| ParticleDraw { instance, record,
                frame: self.inst.frame as usize, data: Some(data) }));
        let count = draws.len() - first;
        let first_packet = count > 0 && !self.drew;
        self.drew |= count > 0;
        Ok(first_packet.then_some(count))
    }
}

pub(super) trait FlightPath {
    fn start(&self) -> [f32; 3];
    fn duration(&self) -> f64;
    fn position(&self, plan: &MissilePlan, age: f64) -> [f32; 3];
    fn movement(&self, plan: &MissilePlan, age: f64) -> ([f32; 3], [f32; 3]);
}
impl FlightPath for SkullFlight {
    fn start(&self) -> [f32; 3] { self.start() }
    fn duration(&self) -> f64 { self.contact.time_s() }
    fn position(&self, plan: &MissilePlan, age: f64) -> [f32; 3] { self.tracked_position(plan.offset, None, age) }
    fn movement(&self, plan: &MissilePlan, age: f64) -> ([f32; 3], [f32; 3]) {
        let dir = self.heading_at(age);
        (dir, dir.map(|axis| axis * plan.speed_world_per_s))
    }
}

pub(super) struct MissileFlight<P = SkullFlight> {
    pub(super) live: Live,
    pub(super) path: P,
    pub(super) cycle: u64,
    pub(super) contacted: bool,
}

impl<P: FlightPath> MissileFlight<P> {
    pub(super) fn position(&self, plan: &MissilePlan, age: f64) -> [f32; 3] {
        self.path.position(plan, age)
    }

    pub(super) fn contact_time(&self) -> f64 { self.live.born + self.path.duration() }

    pub(super) fn retire_at(&self) -> f64 { self.contact_time() + f64::from(AFTER_RANGE_CAP_S) }

    pub(super) fn retired(&self, elapsed: f64) -> bool {
        self.finished(elapsed) && (self.live.unoccupied() || elapsed >= self.retire_at())
    }

    pub(super) fn finished(&self, elapsed: f64) -> bool {
        elapsed >= self.contact_time() && self.live.inst.stopped_and_drained()
    }

    pub(super) fn tick(&mut self, plan: &MissilePlan, program: &Program, elapsed: f64, view: &M4) -> Result<(), String> {
        let anchor = self.path.start();
        let path = &self.path;
        self.live.tick(program, elapsed, anchor, view, |inst, age| {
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

pub(super) struct MissileImpact {
    pub(super) live: Live,
    pub(super) at: [f32; 3],
    pub(super) dir: [f32; 3],
    pub(super) cycle: u64,
}

impl MissileImpact {
    pub(super) fn retire_at(&self, plan: &MissilePlan) -> f64 {
        self.live.born + f64::from(plan.range_s() + AFTER_RANGE_CAP_S)
    }

    pub(super) fn retired(&self, plan: &MissilePlan, elapsed: f64) -> bool {
        self.finished(plan, elapsed) && (self.live.unoccupied() || elapsed >= self.retire_at(plan))
    }

    pub(super) fn finished(&self, plan: &MissilePlan, elapsed: f64) -> bool {
        elapsed >= self.live.born + f64::from(plan.range_s()) && self.live.inst.stopped_and_drained()
    }

    pub(super) fn tick(&mut self, plan: &MissilePlan, program: &Program, elapsed: f64, view: &M4) -> Result<(), String> {
        self.tick_drifting(plan, program, elapsed, view, 0.0)
    }

    pub(super) fn tick_drifting(&mut self, plan: &MissilePlan, program: &Program, elapsed: f64, view: &M4, speed: f32) -> Result<(), String> {
        let dir = self.dir;
        self.live.tick(program, elapsed, self.at, view, |inst, age| {
            let range = f64::from(plan.range_s());
            let travel = if speed > 0.0 { age.min(range) as f32 * speed } else { 0.0 };
            let offset = [
                plan.offset[0] + dir[0] * travel,
                plan.offset[1],
                plan.offset[2] + dir[2] * travel,
            ];
            inst.set_owner_pose(offset, heading_quat(dir));
            if speed > 0.0 {
                let velocity = if age < range { [dir[0] * speed, 0.0, dir[2] * speed] } else { [0.0; 3] };
                inst.set_owner_velocity(velocity);
            }
            if age >= range && !inst.is_stopped() { inst.stop_effect(); }
        })
    }
}

#[cfg(test)]
mod shape_frame_tests {
    use super::{CAPTURE_FRAMES, Package, Sim};
    use d2r_render::prepared::shape_frame;

    /// shape_frame: the Fallen Shaman impact preview exactly as the viewer prepares it (installed fallenshaman1
    /// cast, skill 160: impact plan program, Sim::Impact over the plan's range) at generation 2 (was 1) with an own
    /// off-switch key; its frame dependence is printed.
    #[test]
    #[ignore = "installed game files (D2R_GAME_FILES): prepares the package under both Shape frames in a scratch cache; run alone with --test-threads=1"]
    fn shape_frame_shaman_explosion_preview_identity() {
        let source = shape_frame::installed();
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        let actor = crate::bestiary_view::load_preview_actor(std::path::Path::new(&repo), "fallenshaman1", None, None, &wgpu::Limits::default()).unwrap();
        let cast = super::super::shaman::ShamanCast::load(&read, "fallenshaman1", 160, &actor.entity_path, &actor.set).unwrap();
        let plan = cast.impact_plan();
        let package = Package {
            scope: "bestiary-shaman",
            label: "Shaman",
            phase: "impact",
            program: &plan.program,
            sim: Sim::Impact { active_s: plan.range_frames / 25.0, offset: plan.offset },
            frames: CAPTURE_FRAMES,
            gameplay: None,
        };
        let audit = shape_frame::audit(&package, Some(1), &*source, &shape_frame::scratch("bestiary-shaman")).unwrap();
        println!("shapeframe Shaman impact {}: frame_dependent={}", plan.program, audit.frame_dependent());
    }
}
