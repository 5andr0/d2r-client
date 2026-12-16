//! Vector overlay geometry and wgpu renderer for custom automap primitives supplied by Tier 2
//! Wasm mods (`draw_cross`, `draw_arrow`, `draw_polyline`, `draw_marker`).
//!
//! Geometry generation is pure CPU so unit tests can verify exact screen projections, clip-rect
//! arrow clamping, and primitive vertex emission across Full Screen, Mini Map Left, and Mini Map
//! Right layouts without requiring a GPU device.

use serde::{Deserialize, Serialize};

/// Shape kind for [`OverlayMarker`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerShape {
    #[default]
    Dot,
    Diamond,
    Square,
    Ring,
    Star,
    Cross,
}

/// Color-coded cross primitive rendered at `(world_x, world_y)` in plan-local HD coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OverlayCross {
    pub world_x: f32,
    pub world_y: f32,
    #[serde(default = "default_cross_size")]
    pub size_px: f32,
    pub rgba: [u8; 4],
}

fn default_cross_size() -> f32 {
    8.0
}

/// Directional arrow indicator pointing from `(from_x, from_y)` toward `(to_x, to_y)` in
/// plan-local HD coordinates, with an optional screen label.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OverlayArrow {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub rgba: [u8; 4],
    #[serde(default)]
    pub label: Option<String>,
}

/// Walkable pathing polyline in plan-local HD coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OverlayPolyline {
    pub points: Vec<[f32; 2]>,
    pub rgba: [u8; 4],
    #[serde(default = "default_line_width")]
    pub width_px: f32,
}

fn default_line_width() -> f32 {
    2.5
}

/// Labeled icon/shape marker at `(world_x, world_y)` in plan-local HD coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OverlayMarker {
    pub world_x: f32,
    pub world_y: f32,
    #[serde(default)]
    pub shape: MarkerShape,
    pub rgba: [u8; 4],
    #[serde(default)]
    pub label: Option<String>,
}

/// Complete set of custom overlay primitives for one automap frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AutomapOverlayCommands {
    #[serde(default)]
    pub reveal_map: bool,
    #[serde(default)]
    pub crosses: Vec<OverlayCross>,
    #[serde(default)]
    pub arrows: Vec<OverlayArrow>,
    #[serde(default)]
    pub polylines: Vec<OverlayPolyline>,
    #[serde(default)]
    pub markers: Vec<OverlayMarker>,
}

impl AutomapOverlayCommands {
    pub fn is_empty(&self) -> bool {
        self.crosses.is_empty()
            && self.arrows.is_empty()
            && self.polylines.is_empty()
            && self.markers.is_empty()
    }
}

/// Screen-space transform parameters matching the automap WGSL shader exactly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutomapTransform {
    /// Clip rectangle `[x, y, w, h]` in output pixels.
    pub clip: [f32; 4],
    /// Output render target `[width, height]` in pixels.
    pub target: [f32; 2],
    /// Player focus `[x, z]` in plan-local HD units.
    pub focus: [f32; 2],
    /// Automap scale (`h / 2160` in Full Screen, `0.5 * h / 2160` in Mini Map Left/Right).
    pub scale: f32,
    /// Pan shift in output pixels (`shift_units * 4 * scale`).
    pub shift_px: [f32; 2],
    /// Whether this layout is a compact corner minimap (`Left` or `Right`).
    pub minimap: bool,
    /// Overall automap opacity multiplier (`0.0..=1.0`).
    pub opacity: f32,
}

impl AutomapTransform {
    /// Projects a plan-local HD point `[x, z]` into output pixel coordinates `[px, py]`.
    pub fn project(&self, world: [f32; 2]) -> Option<[f32; 2]> {
        if !world[0].is_finite() || !world[1].is_finite() || !self.focus[0].is_finite() || !self.focus[1].is_finite() {
            return None;
        }
        let dx = world[0] - self.focus[0];
        let dy = world[1] - self.focus[1];
        let px = self.clip[0] + self.clip[2] * 0.5 - self.shift_px[0] + (dx - dy) * (3.2 * self.scale);
        let py = self.clip[1] + self.clip[3] * 0.5 - self.shift_px[1] + (0.5 * dx + 0.5 * dy) * (3.2 * self.scale);
        Some([px, py])
    }

    /// True if screen pixel `p` lies inside `self.clip` (expanded by `pad`).
    pub fn in_clip(&self, p: [f32; 2], pad: f32) -> bool {
        p[0] >= self.clip[0] - pad
            && p[0] <= self.clip[0] + self.clip[2] + pad
            && p[1] >= self.clip[1] - pad
            && p[1] <= self.clip[1] + self.clip[3] + pad
    }
}

/// Colored 2D triangle vertex in NDC coordinates.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct OverlayVertex {
    pub ndc: [f32; 2],
    pub color: [f32; 4],
}

/// Projected text label anchor emitted by arrows or markers.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayLabelAnchor {
    pub text: String,
    pub rgba: [f32; 4],
    pub at: [f32; 2],
    pub scale: f32,
}

/// Built CPU geometry for one frame of custom automap overlays.
#[derive(Clone, Debug, Default)]
pub struct BuiltOverlayGeometry {
    pub vertices: Vec<OverlayVertex>,
    pub labels: Vec<OverlayLabelAnchor>,
}

const MAX_OVERLAY_VERTICES: usize = 24_576;

fn rgba_to_linear_alpha(rgba: [u8; 4], opacity_scale: f32) -> [f32; 4] {
    let alpha = (f32::from(rgba[3]) / 255.0) * opacity_scale.clamp(0.0, 1.0);
    [
        f32::from(rgba[0]) / 255.0,
        f32::from(rgba[1]) / 255.0,
        f32::from(rgba[2]) / 255.0,
        alpha.clamp(0.0, 1.0),
    ]
}

fn px_to_ndc(p: [f32; 2], target: [f32; 2]) -> [f32; 2] {
    [
        p[0] / target[0] * 2.0 - 1.0,
        1.0 - p[1] / target[1] * 2.0,
    ]
}

fn push_tri(verts: &mut Vec<OverlayVertex>, target: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2], color: [f32; 4]) {
    if verts.len() + 3 > MAX_OVERLAY_VERTICES {
        return;
    }
    verts.push(OverlayVertex { ndc: px_to_ndc(a, target), color });
    verts.push(OverlayVertex { ndc: px_to_ndc(b, target), color });
    verts.push(OverlayVertex { ndc: px_to_ndc(c, target), color });
}

fn push_quad(verts: &mut Vec<OverlayVertex>, target: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2], color: [f32; 4]) {
    push_tri(verts, target, a, b, c, color);
    push_tri(verts, target, a, c, d, color);
}

fn push_segment(verts: &mut Vec<OverlayVertex>, target: [f32; 2], a: [f32; 2], b: [f32; 2], width: f32, color: [f32; 4]) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy);
    if len <= 1e-3 || width <= 0.0 {
        return;
    }
    let hw = width * 0.5;
    let nx = -dy / len * hw;
    let ny = dx / len * hw;
    push_quad(
        verts,
        target,
        [a[0] + nx, a[1] + ny],
        [b[0] + nx, b[1] + ny],
        [b[0] - nx, b[1] - ny],
        [a[0] - nx, a[1] - ny],
        color,
    );
}

fn push_polygon(verts: &mut Vec<OverlayVertex>, target: [f32; 2], center: [f32; 2], radius: f32, sides: usize, rot_rad: f32, color: [f32; 4]) {
    if sides < 3 || radius <= 0.0 {
        return;
    }
    let step = std::f32::consts::TAU / sides as f32;
    for i in 0..sides {
        let a0 = rot_rad + step * i as f32;
        let a1 = rot_rad + step * (i + 1) as f32;
        let p0 = [center[0] + radius * a0.cos(), center[1] + radius * a0.sin()];
        let p1 = [center[0] + radius * a1.cos(), center[1] + radius * a1.sin()];
        push_tri(verts, target, center, p0, p1, color);
    }
}

/// Builds screen-space triangle vertices and label anchors for all custom overlay primitives.
pub fn build_overlay_geometry(cmds: &AutomapOverlayCommands, xf: &AutomapTransform) -> BuiltOverlayGeometry {
    let mut out = BuiltOverlayGeometry::default();
    if cmds.is_empty() || xf.target[0] <= 0.0 || xf.target[1] <= 0.0 || xf.opacity <= 0.0 {
        return out;
    }
    // Keep custom overlays crisp across opacity levels while honouring full transparency at 0%.
    let alpha_scale = (xf.opacity / 0.85).clamp(0.25, 1.0).min(xf.opacity * 4.0);
    let mode_scale = if xf.minimap { 0.65 } else { 1.0 };
    let px_scale = (xf.target[1] / 1080.0).clamp(0.5, 2.5) * mode_scale;

    // 1. Polylines (drawn beneath crosses, arrows, and markers so icons stay legible).
    for poly in &cmds.polylines {
        if poly.points.len() < 2 {
            continue;
        }
        let color = rgba_to_linear_alpha(poly.rgba, alpha_scale);
        if color[3] <= 0.0 {
            continue;
        }
        let w = (poly.width_px.clamp(1.0, 12.0) * px_scale).max(1.25);
        for seg in poly.points.windows(2) {
            let (Some(a), Some(b)) = (xf.project(seg[0]), xf.project(seg[1])) else {
                continue;
            };
            let min_x = a[0].min(b[0]);
            let max_x = a[0].max(b[0]);
            let min_y = a[1].min(b[1]);
            let max_y = a[1].max(b[1]);
            if max_x < xf.clip[0] - w
                || min_x > xf.clip[0] + xf.clip[2] + w
                || max_y < xf.clip[1] - w
                || min_y > xf.clip[1] + xf.clip[3] + w
            {
                continue;
            }
            push_segment(&mut out.vertices, xf.target, a, b, w, color);
        }
    }

    // 2. Monster / unit crosses (`X` with subtle dark outline for high contrast on dark or bright ground).
    let outline = [0.0, 0.0, 0.0, (0.75 * alpha_scale).clamp(0.0, 1.0)];
    for cross in &cmds.crosses {
        let Some(p) = xf.project([cross.world_x, cross.world_y]) else { continue };
        let half = (cross.size_px.clamp(3.0, 28.0) * 0.5 * px_scale).max(2.5);
        if !xf.in_clip(p, half + 4.0) {
            continue;
        }
        let color = rgba_to_linear_alpha(cross.rgba, alpha_scale);
        if color[3] <= 0.0 {
            continue;
        }
        let stroke = (half * 0.34).clamp(1.6, 4.5);
        let a = [p[0] - half, p[1] - half];
        let b = [p[0] + half, p[1] + half];
        let c = [p[0] - half, p[1] + half];
        let d = [p[0] + half, p[1] - half];
        push_segment(&mut out.vertices, xf.target, a, b, stroke + 1.6, outline);
        push_segment(&mut out.vertices, xf.target, c, d, stroke + 1.6, outline);
        push_segment(&mut out.vertices, xf.target, a, b, stroke, color);
        push_segment(&mut out.vertices, xf.target, c, d, stroke, color);
    }

    // 3. Directional arrows pointing from `from` (e.g. hero) toward `to` (quest goal / exit / waypoint).
    for arrow in &cmds.arrows {
        let (Some(from_px), Some(to_px)) = (
            xf.project([arrow.from_x, arrow.from_y]),
            xf.project([arrow.to_x, arrow.to_y]),
        ) else {
            continue;
        };
        let dx = to_px[0] - from_px[0];
        let dy = to_px[1] - from_px[1];
        let dist = dx.hypot(dy);
        if dist < 8.0 {
            continue;
        }
        let dir = [dx / dist, dy / dist];
        let perp = [-dir[1], dir[0]];
        let color = rgba_to_linear_alpha(arrow.rgba, alpha_scale);
        if color[3] <= 0.0 {
            continue;
        }

        // Place a directional pointer along the ray from `from_px` toward `to_px` at a readable
        // indicator ring around the player, clamped cleanly inside the automap clip rect.
        let min_r = 26.0 * px_scale;
        let max_r = (if xf.minimap { 68.0 } else { 115.0 }) * px_scale;
        let ring_r = (dist * 0.55).clamp(min_r, max_r).min(dist - 4.0);
        let margin = 16.0 * px_scale;
        let mut tip = [from_px[0] + dir[0] * ring_r, from_px[1] + dir[1] * ring_r];
        tip[0] = tip[0].clamp(xf.clip[0] + margin, (xf.clip[0] + xf.clip[2] - margin).max(xf.clip[0] + margin));
        tip[1] = tip[1].clamp(xf.clip[1] + margin, (xf.clip[1] + xf.clip[3] - margin).max(xf.clip[1] + margin));

        let head_len = 13.0 * px_scale;
        let head_w = 7.0 * px_scale;
        let shaft_len = 22.0 * px_scale;
        let shaft_w = (3.0 * px_scale).max(1.6);

        let base = [tip[0] - dir[0] * head_len, tip[1] - dir[1] * head_len];
        let tail = [tip[0] - dir[0] * (head_len + shaft_len), tip[1] - dir[1] * (head_len + shaft_len)];
        let left = [base[0] + perp[0] * head_w, base[1] + perp[1] * head_w];
        let right = [base[0] - perp[0] * head_w, base[1] - perp[1] * head_w];

        push_segment(&mut out.vertices, xf.target, tail, base, shaft_w + 1.8, outline);
        push_segment(&mut out.vertices, xf.target, tail, base, shaft_w, color);
        push_tri(&mut out.vertices, xf.target, tip, left, right, color);

        // Skip the arrow's label when the destination marker itself is already inside the player's
        // indicator ring so the same objective name is not duplicated right next to the marker.
        if dist > max_r + 24.0 * px_scale {
            if let Some(label) = arrow.label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let label_at = [
                    (tip[0] + dir[0] * (10.0 * px_scale)).clamp(xf.clip[0] + 24.0, (xf.clip[0] + xf.clip[2] - 24.0).max(xf.clip[0] + 24.0)),
                    (tip[1] + dir[1] * (10.0 * px_scale)).clamp(xf.clip[1] + 20.0, (xf.clip[1] + xf.clip[3] - 20.0).max(xf.clip[1] + 20.0)),
                ];
                out.labels.push(OverlayLabelAnchor {
                    text: label.to_owned(),
                    rgba: color,
                    at: label_at,
                    scale: xf.scale * 0.85,
                });
            }
        }
    }

    // 4. Labeled destination markers.
    for marker in &cmds.markers {
        let Some(p) = xf.project([marker.world_x, marker.world_y]) else { continue };
        let radius = (7.0 * px_scale).max(3.5);
        if !xf.in_clip(p, radius + 6.0) {
            continue;
        }
        let color = rgba_to_linear_alpha(marker.rgba, alpha_scale);
        if color[3] <= 0.0 {
            continue;
        }
        match marker.shape {
            MarkerShape::Dot => {
                push_polygon(&mut out.vertices, xf.target, p, radius + 1.4, 10, 0.0, outline);
                push_polygon(&mut out.vertices, xf.target, p, radius, 10, 0.0, color);
            }
            MarkerShape::Diamond => {
                push_polygon(&mut out.vertices, xf.target, p, radius + 1.6, 4, 0.0, outline);
                push_polygon(&mut out.vertices, xf.target, p, radius, 4, 0.0, color);
            }
            MarkerShape::Square => {
                let r = radius * 0.85;
                push_polygon(&mut out.vertices, xf.target, p, r + 1.6, 4, std::f32::consts::FRAC_PI_4, outline);
                push_polygon(&mut out.vertices, xf.target, p, r, 4, std::f32::consts::FRAC_PI_4, color);
            }
            MarkerShape::Ring => {
                let segs = 12usize;
                let step = std::f32::consts::TAU / segs as f32;
                let stroke = (2.4 * px_scale).max(1.4);
                for i in 0..segs {
                    let a0 = step * i as f32;
                    let a1 = step * (i + 1) as f32;
                    let p0 = [p[0] + radius * a0.cos(), p[1] + radius * a0.sin()];
                    let p1 = [p[0] + radius * a1.cos(), p[1] + radius * a1.sin()];
                    push_segment(&mut out.vertices, xf.target, p0, p1, stroke, color);
                }
            }
            MarkerShape::Star => {
                let r_outer = radius * 1.25;
                let r_inner = radius * 0.55;
                for i in 0..8 {
                    let a0 = std::f32::consts::TAU * (i as f32 / 8.0);
                    let a1 = std::f32::consts::TAU * ((i as f32 + 0.5) / 8.0);
                    let a2 = std::f32::consts::TAU * ((i as f32 + 1.0) / 8.0);
                    let p0 = [p[0] + r_outer * a0.cos(), p[1] + r_outer * a0.sin()];
                    let pm = [p[0] + r_inner * a1.cos(), p[1] + r_inner * a1.sin()];
                    let p2 = [p[0] + r_outer * a2.cos(), p[1] + r_outer * a2.sin()];
                    push_tri(&mut out.vertices, xf.target, p, p0, pm, color);
                    push_tri(&mut out.vertices, xf.target, p, pm, p2, color);
                }
            }
            MarkerShape::Cross => {
                let stroke = (2.6 * px_scale).max(1.5);
                push_segment(&mut out.vertices, xf.target, [p[0] - radius, p[1]], [p[0] + radius, p[1]], stroke + 1.4, outline);
                push_segment(&mut out.vertices, xf.target, [p[0], p[1] - radius], [p[0], p[1] + radius], stroke + 1.4, outline);
                push_segment(&mut out.vertices, xf.target, [p[0] - radius, p[1]], [p[0] + radius, p[1]], stroke, color);
                push_segment(&mut out.vertices, xf.target, [p[0], p[1] - radius], [p[0], p[1] + radius], stroke, color);
            }
        }
        if let Some(label) = marker.label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.labels.push(OverlayLabelAnchor {
                text: label.to_owned(),
                rgba: color,
                at: p,
                scale: xf.scale * 0.9,
            });
        }
    }

    deoverlap_labels(&mut out.labels, xf.clip);

    out
}

fn estimate_label_box(label: &OverlayLabelAnchor, at_y: f32) -> [f32; 4] {
    let s = label.scale.max(0.1);
    let w = (label.text.chars().count().max(2) as f32 * 22.0 + 16.0) * s;
    let h = 46.0 * s;
    let pad_x = 6.0 * s;
    let pad_y = 4.0 * s;
    let cx = label.at[0];
    let cy = at_y - 100.0 * s;
    [
        cx - w * 0.5 - pad_x,
        cy - h * 0.5 - pad_y,
        cx + w * 0.5 + pad_x,
        cy + h * 0.5 + pad_y,
    ]
}

fn boxes_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

fn box_overlap_area(a: [f32; 4], b: [f32; 4]) -> f32 {
    let ox = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let oy = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    ox * oy
}

/// Vertically staggers colliding overlay text labels in screen space while keeping every anchor
/// inside `clip` and preserving deterministic frame-to-frame ordering.
fn deoverlap_labels(labels: &mut [OverlayLabelAnchor], clip: [f32; 4]) {
    if labels.len() <= 1 {
        return;
    }
    let min_y = clip[1] + 4.0;
    let max_y = (clip[1] + clip[3] - 4.0).max(min_y);

    let mut order: Vec<usize> = (0..labels.len()).collect();
    order.sort_by(|&a, &b| {
        labels[a].at[1]
            .total_cmp(&labels[b].at[1])
            .then_with(|| labels[a].at[0].total_cmp(&labels[b].at[0]))
            .then_with(|| labels[a].text.cmp(&labels[b].text))
    });

    let mut placed: Vec<[f32; 4]> = Vec::with_capacity(labels.len());
    for idx in order {
        let base_y = labels[idx].at[1].clamp(min_y, max_y);
        let s = labels[idx].scale.max(0.1);
        let step = 52.0 * s;
        let offsets = [
            0.0,
            -step,
            step,
            -2.0 * step,
            2.0 * step,
            -3.0 * step,
            3.0 * step,
            -4.0 * step,
            4.0 * step,
            -5.0 * step,
            5.0 * step,
        ];

        let mut best_y = base_y;
        let mut best_box = estimate_label_box(&labels[idx], base_y);
        let mut best_cost = f32::INFINITY;

        for dy in offsets {
            let cand_y = (base_y + dy).clamp(min_y, max_y);
            let cand_box = estimate_label_box(&labels[idx], cand_y);
            let mut total_overlap = 0.0f32;
            let mut collided = false;
            for other in &placed {
                if boxes_overlap(cand_box, *other) {
                    collided = true;
                    total_overlap += box_overlap_area(cand_box, *other);
                }
            }
            if !collided {
                best_y = cand_y;
                best_box = cand_box;
                break;
            }
            let cost = total_overlap + (cand_y - base_y).abs() * 0.01;
            if cost < best_cost {
                best_cost = cost;
                best_y = cand_y;
                best_box = cand_box;
            }
        }

        labels[idx].at[1] = best_y;
        placed.push(best_box);
    }
}

#[cfg(feature = "world")]
const OVERLAY_WGSL: &str = r#"
struct V {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};
@vertex fn vs(@location(0) ndc: vec2<f32>, @location(1) color: vec4<f32>) -> V {
    return V(vec4<f32>(ndc, 0.0, 1.0), color);
}
@fragment fn fs(v: V) -> @location(0) vec4<f32> {
    return v.color;
}
"#;

/// Lightweight wgpu renderer for custom automap vector overlays inside the automap render pass.
#[cfg(feature = "world")]
pub struct AutomapOverlayRenderer {
    pipeline: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    capacity: usize,
}

#[cfg(feature = "world")]
impl AutomapOverlayRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("automap overlay vector"),
            source: wgpu::ShaderSource::Wgsl(OVERLAY_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("automap overlay vector"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let stride = std::mem::size_of::<OverlayVertex>() as u64;
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("automap overlay vector"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: stride,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attrs,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let capacity = MAX_OVERLAY_VERTICES;
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("automap overlay vertices"),
            size: stride * capacity as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { pipeline, vertices, capacity }
    }

    pub fn draw_into_pass<'a>(
        &'a self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'a>,
        verts: &[OverlayVertex],
    ) {
        let count = verts.len().min(self.capacity);
        if count < 3 {
            return;
        }
        queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(&verts[..count]));
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.draw(0..count as u32, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_xf(clip: [f32; 4], minimap: bool, opacity: f32) -> AutomapTransform {
        AutomapTransform {
            clip,
            target: [1920.0, 1080.0],
            focus: [100.0, 100.0],
            scale: if minimap { 0.25 } else { 0.5 },
            shift_px: [0.0, 0.0],
            minimap,
            opacity,
        }
    }

    #[test]
    fn builds_vertices_and_labels_across_full_mini_left_and_mini_right() {
        let cmds = AutomapOverlayCommands {
            reveal_map: true,
            crosses: vec![OverlayCross {
                world_x: 105.0,
                world_y: 105.0,
                size_px: 10.0,
                rgba: [255, 215, 0, 255],
            }],
            arrows: vec![OverlayArrow {
                from_x: 100.0,
                from_y: 100.0,
                to_x: 240.0,
                to_y: 160.0,
                rgba: [60, 235, 245, 255],
                label: Some("Den of Evil".into()),
            }],
            polylines: vec![OverlayPolyline {
                points: vec![[100.0, 100.0], [140.0, 120.0], [200.0, 150.0]],
                rgba: [255, 210, 35, 220],
                width_px: 3.0,
            }],
            markers: vec![OverlayMarker {
                world_x: 112.0,
                world_y: 104.0,
                shape: MarkerShape::Star,
                rgba: [255, 60, 220, 255],
                label: Some("Andariel".into()),
            }],
        };

        let modes = [
            ("full", test_xf([0.0, 0.0, 1920.0, 1080.0], false, 0.85)),
            ("left", test_xf([0.0, 48.0, 640.0, 360.0], true, 0.85)),
            ("right", test_xf([1280.0, 39.0, 640.0, 360.0], true, 0.85)),
        ];
        for (name, xf) in modes {
            let geom = build_overlay_geometry(&cmds, &xf);
            assert!(geom.vertices.len() >= 30, "{name}: expected vertices for polyline+cross+arrow+star");
            assert_eq!(geom.vertices.len() % 3, 0, "{name}: triangle list multiple of 3");
            assert_eq!(geom.labels.len(), 2, "{name}: expected arrow and marker labels");
            for label in &geom.labels {
                assert!(
                    label.at[0] >= xf.clip[0] && label.at[0] <= xf.clip[0] + xf.clip[2],
                    "{name}: label x {:?} inside clip {:?}",
                    label.at,
                    xf.clip
                );
                assert!(
                    label.at[1] >= xf.clip[1] && label.at[1] <= xf.clip[1] + xf.clip[3],
                    "{name}: label y {:?} inside clip {:?}",
                    label.at,
                    xf.clip
                );
            }
        }

        // Zero opacity produces zero geometry (completely transparent).
        let zero = build_overlay_geometry(&cmds, &test_xf([0.0, 0.0, 1920.0, 1080.0], false, 0.0));
        assert!(zero.vertices.is_empty() && zero.labels.is_empty());
    }

    #[test]
    fn colliding_exit_labels_stagger_vertically_without_overlap() {
        let cmds = AutomapOverlayCommands {
            reveal_map: true,
            arrows: vec![
                OverlayArrow {
                    from_x: 100.0,
                    from_y: 100.0,
                    to_x: 260.0,
                    to_y: 40.0,
                    rgba: [60, 235, 245, 235],
                    label: Some("Rogue Encampment".into()),
                },
                OverlayArrow {
                    from_x: 100.0,
                    from_y: 100.0,
                    to_x: 264.0,
                    to_y: 38.0,
                    rgba: [60, 235, 245, 235],
                    label: Some("Cold Plains".into()),
                },
            ],
            ..Default::default()
        };
        let xf = test_xf([0.0, 0.0, 1920.0, 1080.0], false, 1.0);
        let geom = build_overlay_geometry(&cmds, &xf);
        assert_eq!(geom.labels.len(), 2);
        let b0 = estimate_label_box(&geom.labels[0], geom.labels[0].at[1]);
        let b1 = estimate_label_box(&geom.labels[1], geom.labels[1].at[1]);
        assert!(
            !boxes_overlap(b0, b1),
            "colliding exit labels should stagger apart: {:?} vs {:?}",
            geom.labels[0],
            geom.labels[1]
        );
        for l in &geom.labels {
            assert!(l.at[1] >= xf.clip[1] && l.at[1] <= xf.clip[1] + xf.clip[3]);
        }
    }
}
