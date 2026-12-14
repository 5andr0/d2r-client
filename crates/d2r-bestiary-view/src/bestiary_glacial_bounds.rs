//! Visible source bounds of the Glacial Spike centre on the Stone receiver.

use glam::{Quat, Vec3};
use d2r_render::map_particles::{diablo::heading_quat, live_skull::enabled};

use super::Program;

pub(super) struct CentreBounds {
    samples: Vec<(Vec3, f32)>,
}

impl CentreBounds {
    pub(super) fn load(program: &Program) -> Result<Self, String> {
        let mut samples = Vec::new();
        for (index, record) in program.effect.effect.records.iter().enumerate() {
            if program.effect.ribbons[index].is_some() || record.files.contains_key("vertex-displacement.d12") {
                return Err("Glacial centre fit requires undeformed, non-ribbon geometry".into());
            }
            let vertices: Vec<_> = program.effect.effect.geometry[index].0.chunks_exact(76)
                .map(|vertex| vector(vertex, 0)).collect();
            for frame in 0..record.frames {
                let sample = record.store.frame(frame).map_err(|error| error.to_string())?;
                if !enabled(&sample) { continue; }
                let scale = vector(&sample.sample, 4);
                let mut radius = vertices.iter().map(|vertex| (*vertex * scale).length()).fold(0., f32::max);
                if let Some(axis) = sample.side.get("axis-camera.d12") {
                    let half_width = if program.effect.configs[index].mode == 4 {
                        std::f32::consts::FRAC_1_SQRT_2
                    } else {
                        0.5
                    };
                    radius = radius.max(vector(axis, 0).length() * 0.5 + scale.x.abs() * half_width);
                } else if sample.side.contains_key("source-plane5.d12") {
                    radius = radius.max(scale.x.abs() * std::f32::consts::FRAC_1_SQRT_2);
                }
                samples.push((vector(&sample.sample, 0), radius));
            }
        }
        Ok(Self { samples })
    }

    pub(super) fn points(&self, contact: [f32; 3], heading: [f32; 3], floor: f32) -> Result<Vec<[f32; 3]>, String> {
        let rotation = Quat::from_array(heading_quat(heading));
        let anchor = Vec3::from_array(contact);
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for &(local, radius) in &self.samples {
            let center = anchor + rotation * local;
            // Stone writes opaque depth. Below-floor particles cannot require view space.
            if center.y + radius < floor { continue; }
            let mut bottom = center - Vec3::splat(radius);
            bottom.y = bottom.y.max(floor);
            min = min.min(bottom);
            max = max.max(center + Vec3::splat(radius));
        }
        if !min.is_finite() || !max.is_finite() {
            return Err("Glacial centre has no finite visible source bounds".into());
        }
        Ok((0..8).map(|i| [
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        ]).collect())
    }
}

fn vector(bytes: &[u8], at: usize) -> Vec3 {
    Vec3::from_array(std::array::from_fn(|i| {
        let from = (at + i) * 4;
        f32::from_le_bytes(bytes[from..from + 4].try_into().unwrap())
    }))
}
