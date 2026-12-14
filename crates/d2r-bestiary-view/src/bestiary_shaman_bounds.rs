//! Selection-time bounds for the original Shaman preview draws.

use std::f32::consts::{FRAC_1_SQRT_2, TAU};

use glam::{Mat4, Quat, Vec3};
use d2r_particles::pvm::runtime::ViewInput;
use d2r_render::map_actor::ActorSet;
use d2r_render::map_particles::diablo::heading_quat;
use d2r_render::map_particles::live_skull::enabled;
use d2r_render::map_particles::{ParticleFrame, M4, mat};

use super::super::super::skull::SkullPlayback;
use super::{CAPTURE_FRAMES, DT, Program, ShamanCast};

#[derive(Clone, Copy)]
struct Bounds {
    min: Vec3,
    max: Vec3,
}

impl Default for Bounds {
    fn default() -> Self {
        Self { min: Vec3::splat(f32::INFINITY), max: Vec3::splat(f32::NEG_INFINITY) }
    }
}

impl Bounds {
    fn include(&mut self, point: Vec3) {
        self.min = self.min.min(point);
        self.max = self.max.max(point);
    }

    fn around(&mut self, center: Vec3, radius: f32) {
        self.include(center - Vec3::splat(radius));
        self.include(center + Vec3::splat(radius));
    }

    fn corners(self) -> impl Iterator<Item = Vec3> {
        (0..8).filter(move |_| self.min.is_finite() && self.max.is_finite()).map(move |i| Vec3::new(
            if i & 1 == 0 { self.min.x } else { self.max.x },
            if i & 2 == 0 { self.min.y } else { self.max.y },
            if i & 4 == 0 { self.min.z } else { self.max.z },
        ))
    }
}

fn float(bytes: &[u8], i: usize) -> f32 {
    f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
}

fn xyz(bytes: &[u8], i: usize) -> Vec3 {
    Vec3::new(float(bytes, i), float(bytes, i + 1), float(bytes, i + 2))
}

fn include(bounds: &mut Bounds, program: &Program, record: usize, sample: &ParticleFrame, advance: f32) {
    if !enabled(sample) { return; }
    let center = xyz(&sample.sample, 0) - Vec3::Z * advance;
    let scale = xyz(&sample.sample, 4);
    let vertices = program.effect.effect.geometry[record].0.chunks_exact(76);
    let config = &program.effect.configs[record];
    if let Some(axis) = sample.side.get("axis-camera.d12") {
        let half_axis = xyz(axis, 0).length() * 0.5;
        let half_width = scale.x.abs() * if config.mode == 4 { FRAC_1_SQRT_2 } else { 0.5 };
        bounds.around(center, half_axis + half_width);
    } else if sample.side.contains_key("source-plane5.d12") {
        // The source plane export uses Size.x on both orthogonal axes.
        bounds.around(center, scale.x.abs() * FRAC_1_SQRT_2);
    } else if sample.side.contains_key("screen-aligned.d12") || !config.mesh {
        let radius = vertices.map(|v| (xyz(v, 0) * scale).length()).fold(0., f32::max);
        bounds.around(center, radius);
    } else {
        let rotation = Quat::from_array(std::array::from_fn(|i| float(&sample.sample, 8 + i)));
        let displacement = sample.side.get("vertex-displacement.d12").map_or(0., |d| float(d, 4).abs());
        for vertex in vertices {
            let local = xyz(vertex, 0);
            // The mesh VS adds normal * (2 * displacement_map.r - 1) * distance
            // before the per-particle transform. Endpoints cover any normalized texel.
            // In particular, the long trail mesh's normals are transverse to its axis.
            let delta = xyz(vertex, 4) * displacement;
            bounds.include(center + rotation * ((local - delta) * scale));
            bounds.include(center + rotation * ((local + delta) * scale));
        }
    }
}

fn capture(program: &Program, mut write: impl FnMut(usize, usize, &ParticleFrame)) -> Result<(), String> {
    for (index, record) in program.effect.effect.records.iter().enumerate() {
        for frame in 0..record.frames {
            let sample = record.store.frame(frame).map_err(|e| e.to_string())?;
            write(index, frame, &sample);
        }
    }
    Ok(())
}

fn captured(program: &Program) -> Result<Bounds, String> {
    let mut bounds = Bounds::default();
    capture(program, |index, _, sample| include(&mut bounds, program, index, sample, 0.))?;
    Ok(bounds)
}

fn flight_bounds(program: &Program) -> Result<Vec<Bounds>, String> {
    let (speed, end_s) = program.sim.flight_timing().ok_or("missing source Shaman flight speed")?;
    let mut frames = vec![Bounds::default(); CAPTURE_FRAMES];
    capture(program, |index, frame, sample| {
        // Recapture a local shape from the unimpeded +Z recording. The fit
        // later replays these shapes along the actual, shorter Q16 wall path.
        let advance = speed * (frame as f32 * DT).min(end_s);
        include(&mut frames[frame], program, index, sample, advance);
    })?;
    Ok(frames)
}

fn impact_bounds(program: &Program) -> Result<Bounds, String> {
    let mut bounds = captured(program)?;
    // The native callback reads the camera side vector. The camera stays upright,
    // so the side remains horizontal during pitch as well.
    for i in 0..16 {
        let (s, c) = (i as f32 * TAU / 16.).sin_cos();
        let view = Mat4::look_at_rh(Vec3::new(s * 35., 20., c * 35.), Vec3::ZERO, Vec3::Y).to_cols_array();
        let mut inst = program.sim.start(program.effect.program.clone()).map_err(|e| e.0)?;
        for frame in 0..CAPTURE_FRAMES {
            program.sim.pose(&mut inst, frame as f32 * DT);
            inst.tick_with_source_scene_view(DT, ViewInput { view }).map_err(|e| e.0)?;
            for (i, sample) in program.effect.frames(&inst).map_err(|e| e.to_string())?.iter().enumerate() {
                include(&mut bounds, program, i, sample, 0.);
            }
        }
    }
    Ok(bounds)
}

pub(super) struct SourceBounds {
    flash: Bounds,
    flight: Vec<Bounds>,
    impact: Bounds,
    mounts: Vec<M4>,
}

impl SourceBounds {
    pub(super) fn load(cast: &ShamanCast, actor: &ActorSet, flash: &Program, flight: &Program, impact: &Program) -> Result<Self, String> {
        let mounts = (0..=(cast.duration / DT).ceil() as u32).map(|frame| {
            let pose = actor.pose_matrices(cast.clip(), (frame as f32 * DT).min(cast.duration))
                .map_err(|e| e.to_string())?;
            pose.world.get(cast.flash_joint).copied().ok_or("missing source Shaman flash mount".to_owned())
        }).collect::<Result<_, _>>()?;
        Ok(Self { flash: captured(flash)?, flight: flight_bounds(flight)?, impact: impact_bounds(impact)?, mounts })
    }

    pub(super) fn points(&self, cast: &ShamanCast, world: &M4, center: [f32; 2], target: [f32; 2]) -> Result<Vec<[f32; 3]>, String> {
        let origin = [world[12], world[13], world[14]];
        let flight = SkullPlayback::new(0, center, target, &cast.row)?.trace(&cast.row, origin)?;
        let rotation = Quat::from_array(heading_quat(flight.heading()));
        let mut points = Vec::new();
        let place = |bounds: Bounds, anchor: Vec3| {
            bounds.corners().map(move |point| (anchor + rotation * point).to_array())
        };
        let mut mounts = Bounds::default();
        for bone in &self.mounts {
            let socket = mat(bone, world);
            mounts.include(Vec3::new(socket[12], socket[13], socket[14]));
        }
        for mount in mounts.corners() {
            points.extend(place(self.flash, mount));
        }
        for (i, &bounds) in self.flight.iter().enumerate() {
            let age = i as f64 * f64::from(DT);
            let Some(at) = flight.position(age) else { break };
            points.extend(place(bounds, Vec3::from_array(at)));
            // Hold the earlier shape for the rest of its source tick.
            let next = flight.position(age + f64::from(DT)).unwrap_or(flight.impact);
            points.extend(place(bounds, Vec3::from_array(next)));
        }
        points.extend(place(self.impact, Vec3::from_array(flight.impact)));
        if points.is_empty() { return Err("no drawable source Shaman bounds".to_owned()); }
        Ok(points)
    }
}
