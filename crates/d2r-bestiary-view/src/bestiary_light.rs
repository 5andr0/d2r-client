//! Private original point-light bindings for Bestiary draws.

use d2r_render::map_lights::{self, LightOwner, PointLightDefinition, WorldPointLight};
use d2r_render::map_standard::LIGHT_BUFFER_BYTES;

const HEAD_LIGHT: PointLightDefinition = PointLightDefinition {
    color: [1., 1., 1.],
    power: 12_000.,
    radius: 42.,
    attenuation: 2.,
    diffuse_contribution: 1.,
    specular_contribution: 0.30,
};

pub(crate) struct PointGrid {
    pub(crate) buffers: [wgpu::Buffer; 3],
    pub(super) head: Option<WorldPointLight>,
    count: usize,
    indexed: usize,
}

impl PointGrid {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let buffers = LIGHT_BUFFER_BYTES.map(|size| device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Bestiary original point light grid"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        // Zero-initialized t5 entries address the only point record, at t8 entry zero.
        Self { buffers, head: None, count: 0, indexed: 1 }
    }

    pub(super) fn stage_head(&mut self, queue: &wgpu::Queue, view: &[f32; 16], head: [f32; 3], brightness_pct: i32, distance_hd: i32) -> Result<Option<[f32; 3]>, String> {
        let at = self.set_head(view, head, brightness_pct, distance_hd)?;
        self.with_cast_points(queue, view, &[])?;
        Ok(at)
    }

    pub(super) fn set_head(&mut self, view: &[f32; 16], head: [f32; 3], brightness_pct: i32, distance_hd: i32) -> Result<Option<[f32; 3]>, String> {
        let point = head_light(view, head, brightness_pct, distance_hd)?;
        self.set_point(point)?;
        Ok(point.map(|(at, _)| at))
    }

    pub(crate) fn stage(&mut self, queue: &wgpu::Queue, view: &[f32; 16], point: Option<([f32; 3], PointLightDefinition)>) -> Result<(), String> {
        self.set_point(point)?;
        self.with_cast_points(queue, view, &[])
    }

    pub(crate) fn set_point(&mut self, point: Option<([f32; 3], PointLightDefinition)>) -> Result<(), String> {
        self.head = point.map(|(at, definition)| {
            map_lights::point_light_record(at, &definition)
                .map(|record| WorldPointLight { owner: LightOwner::Object, label: "Bestiary point light".into(), record })
        }).transpose().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) fn pack_with_cast_points(&mut self, queue: &wgpu::Queue, view: &[f32; 16], cast: &[WorldPointLight]) -> Result<map_lights::LightGrid, String> {
        // This private grid contains point records only. The scene's reserved unit
        // record leaves room for the independent preview head light at full cast capacity.
        let capacity = ((LIGHT_BUFFER_BYTES[2] as usize) / map_lights::POINT_RECORD).min(map_lights::GRID_BYTES / 4);
        let points: Vec<_> = self.head.iter().chain(cast).take(capacity).cloned().collect();
        let grid = map_lights::pack(&points, None, view).map_err(|e| e.to_string())?;
        if self.head.is_none() && cast.is_empty() && self.count == 0 {
            return Ok(grid);
        }
        if self.count != points.len() {
            queue.write_buffer(&self.buffers[0], 0, &grid.count.repeat(map_lights::TILE_COUNT));
            self.count = points.len();
        }
        // Point-only indices are fixed offsets into t8, identical for every screen tile.
        if self.indexed < points.len() {
            queue.write_buffer(&self.buffers[1], 0, &grid.grid.repeat(map_lights::TILE_COUNT));
            self.indexed = points.len();
        }
        if !points.is_empty() {
            queue.write_buffer(&self.buffers[2], 0, &grid.data);
        }
        Ok(grid)
    }

    pub(crate) fn with_cast_points(&mut self, queue: &wgpu::Queue, view: &[f32; 16], cast: &[WorldPointLight]) -> Result<(), String> {
        if self.head.is_none() && cast.is_empty() && self.count == 0 { return Ok(()); }
        self.pack_with_cast_points(queue, view, cast).map(|_| ())
    }
}

fn head_light(view: &[f32; 16], head: [f32; 3], brightness_pct: i32, distance_hd: i32) -> Result<Option<([f32; 3], PointLightDefinition)>, String> {
    if brightness_pct <= 0 { return Ok(None); }
    // The third rotation column points into the scene. Its opposite is the
    // camera-side direction, independent of lens, crop and eye translation.
    let forward = [view[2], view[6], view[10]];
    let length = forward[0].hypot(forward[1]).hypot(forward[2]);
    if !length.is_finite() || length < 1e-6 || !head.into_iter().all(f32::is_finite) {
        return Err("invalid posed head or orbit basis for the Bestiary light".into());
    }
    let distance = distance_hd.clamp(4, 48) as f32;
    let position = std::array::from_fn(|i| head[i] - distance * forward[i] / length);
    let definition = PointLightDefinition {
        power: HEAD_LIGHT.power * brightness_pct.min(300) as f32 / 100.,
        // Keep the source in range of the body at the far slider endpoint.
        radius: HEAD_LIGHT.radius + distance - 16.,
        ..HEAD_LIGHT
    };
    Ok(Some((position, definition)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_light_stays_at_fixed_distance_during_orbit_pan_and_zoom() {
        use d2r_render::map_viewer::look_to_original;
        for pitch in [7f32, 12., 45., 84.] {
            let (s, c) = pitch.to_radians().sin_cos();
            for yaw in [0f32, 1., 3., 5.] {
                let (sy, cy) = yaw.sin_cos();
                let forward = [c * sy, -s, c * cy];
                for (head, distance) in [([666., 5.5, 242.6], 4), ([668., 20., 245.], 16), ([665., 11., 244.], 48)] {
                    let view = look_to_original([600., 40., 300.], forward);
                    let (position, definition) = head_light(&view, head, 100, distance).unwrap().unwrap();
                    let shifted = look_to_original([665., 8., 240.], forward);
                    assert_eq!((position, definition), head_light(&shifted, head, 100, distance).unwrap().unwrap());
                    let delta = std::array::from_fn::<_, 3, _>(|i| head[i] - position[i]);
                    assert!((delta[0].hypot(delta[1]).hypot(delta[2]) - distance as f32).abs() < 0.0001);
                    let along: f32 = delta.into_iter().zip(forward).map(|(a, b)| a * b).sum();
                    assert!((along - distance as f32).abs() < 0.0001);
                    assert!(definition.radius > distance as f32);
                }
            }
        }
    }

    #[test]
    fn preview_monster_brightness_changes_power_only_and_zero_removes_the_point() {
        let view = d2r_animation::identity();
        let head = [10., 6., 5.];
        let default = head_light(&view, head, 100, 16).unwrap().unwrap();
        let bright = head_light(&view, head, 300, 16).unwrap().unwrap();
        let dim = head_light(&view, head, 50, 16).unwrap().unwrap();
        assert_eq!(default.1, HEAD_LIGHT);
        assert_eq!(default.0, bright.0);
        assert_eq!(default.0, dim.0);
        assert_eq!(bright.1.power, HEAD_LIGHT.power * 3.);
        assert_eq!(dim.1.power, HEAD_LIGHT.power * 0.5);
        assert!(head_light(&view, head, 0, 16).unwrap().is_none());
    }
}
