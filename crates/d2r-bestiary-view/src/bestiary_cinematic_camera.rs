use super::{Viewpoint, host_camera, presentation_camera};
use glam::{Mat4, Vec3};
use d2r_ui::bestiary::{CINEMATIC_DOLLY_STEP_HD, CinematicAct, CinematicCameraMode, CinematicLensSettings, CinematicZoomSettings};
use serde::{Deserialize, Serialize};

const NARROW_TANGENT_RATIO: f32 = 0.85;

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode", content = "amount")]
pub(crate) enum Experiment {
    Shipped,
    #[default]
    Baseline,
    Deeper(f32),
    Centered(f32),
    Dolly(f32),
    Narrow(f32),
    Hybrid(f32),
    AuthoredDistance(f32),
    Auto,
    RimOriginal([f32; 2]),
    RimExtended([f32; 2]),
    Act2Light(PadLightFixture),
}

impl Experiment {
    pub fn extend_sky(self) -> bool { !matches!(self, Self::RimOriginal(_)) }
    pub fn auto_placement(self) -> bool { matches!(self, Self::Auto | Self::Act2Light(PadLightFixture::Fixed)) }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PadLightFixture { Fixed, MuteFaux, MuteWarm, MuteFill, MuteRig }

#[derive(Clone, Copy)]
pub(crate) struct Camera {
    pub matrices: ([f32; 16], [f32; 16]),
    pub eye: Vec3,
    pub forward: Vec3,
    pub vertical_fov: f32,
    pub aspect: f32,
}

#[derive(Serialize)]
pub(crate) struct CameraMetrics {
    eye: [f32; 3],
    distance_hd: f32,
    depth_hd: f32,
    horizontal_fov_deg: f32,
    vertical_fov_deg: f32,
    pitch_deg: f32,
    centered_authored_width_hd: f32,
    authored_width_hd: f32,
    frame_width_at_actor_hd: f32,
    exceeds_authored_width_hd: f32,
}

impl Camera {
    pub fn metrics(self, source: &Viewpoint, anchor: Vec3) -> CameraMetrics {
        let depth = (anchor - self.eye).dot(self.forward);
        let horizontal_tangent = self.matrices.1[0].recip();
        let width = 2. * depth * horizontal_tangent;
        let (source_width, centered_width) = authored_width(source);
        CameraMetrics {
            eye: self.eye.to_array(),
            distance_hd: self.eye.distance(anchor),
            depth_hd: depth,
            horizontal_fov_deg: (2. * horizontal_tangent.atan()).to_degrees(),
            vertical_fov_deg: self.vertical_fov.to_degrees(),
            pitch_deg: self.forward.y.asin().to_degrees(),
            centered_authored_width_hd: centered_width,
            authored_width_hd: source_width,
            frame_width_at_actor_hd: width,
            exceeds_authored_width_hd: (width - centered_width).max(0.),
        }
    }
}

/// The installed widget defines a finite scene box. Measure its lateral span
/// in the authored camera basis. The centered span is limited by the nearer
/// edge, because this experiment keeps the optical axis fixed.
fn authored_width(source: &Viewpoint) -> (f32, f32) {
    let right = source.forward().cross(Vec3::Y).normalize();
    let eye = Vec3::from_array(source.eye);
    let [lo, hi] = source.scene_bounds;
    let center = ((lo + hi) * 0.5 - eye).dot(right);
    let half = ((hi - lo) * 0.5).dot(right.abs());
    (2. * half, 2. * (half - center.abs()).max(0.))
}

pub(super) fn horizontal_forward(source: &Viewpoint) -> Vec3 {
    (source.forward() * Vec3::new(1., 0., 1.)).normalize()
}

pub(super) fn deeper_site(source: &Viewpoint, fraction: f32) -> Vec3 {
    let start = Vec3::from_array(source.player);
    let direction = horizontal_forward(source);
    let [lo, hi] = source.player_bounds;
    let limit = (0..3).filter(|&axis| direction[axis].abs() > 1e-5).map(|axis| {
        let edge = if direction[axis] < 0. { lo[axis] } else { hi[axis] };
        (edge - start[axis]) / direction[axis]
    }).fold(f32::INFINITY, f32::min);
    start + direction * limit * fraction
}

fn source_actor_depth(source: &Viewpoint) -> f32 {
    (Vec3::from_array(source.player) - Vec3::from_array(source.eye)).dot(source.forward())
}

fn settings(act: u8) -> CinematicZoomSettings {
    [CinematicAct::I, CinematicAct::II, CinematicAct::III, CinematicAct::IV, CinematicAct::V][usize::from(act - 1)].zoom_settings()
}

pub(super) fn zoom_min(act: u8, source: &Viewpoint, (width, height): (u32, u32)) -> f32 {
    let depth = source_actor_depth(source);
    depth / (depth + settings(act).limit([width, height]) as f32 * CINEMATIC_DOLLY_STEP_HD)
}
fn width_limited_tangent(source: &Viewpoint, anchor: Vec3, eye: Vec3, aspect: f32, tangent: f32) -> f32 {
    let depth = (anchor - eye).dot(source.forward());
    let limit = authored_width(source).1 / (2. * depth * aspect);
    if limit > 0. { tangent.min(limit) } else { tangent }
}

/// This optical zoom keeps the original eye. Constrain the re-aimed view's
/// corner rays to the original view, which keeps the authored sky in frame.
fn aim_inside_original_view(original: Vec3, target: Vec3, original_tangent: f32,
    tangent: f32, aspect: f32, requested: f32) -> Vec3
{
    aim_inside_lens(original, target, [original_tangent * aspect, original_tangent],
        [tangent * aspect, tangent], requested)
}

fn aim_inside_lens(original: Vec3, target: Vec3, original_tangents: [f32; 2],
    tangents: [f32; 2], requested: f32) -> Vec3
{
    let original_right = original.cross(Vec3::Y).normalize();
    let original_up = original_right.cross(original);
    let direction = |weight| original.lerp(target, weight).normalize_or_zero();
    let contained = |forward: Vec3| {
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward);
        [-1., 1.].iter().all(|&x| [-1., 1.].iter().all(|&y| {
            let ray = forward + right * (x * tangents[0]) + up * (y * tangents[1]);
            let depth = ray.dot(original);
            depth > 0. && ray.dot(original_right).abs() <= depth * original_tangents[0]
                && ray.dot(original_up).abs() <= depth * original_tangents[1]
        }))
    };
    if contained(direction(requested)) { return direction(requested); }
    let (mut low, mut high) = (0., requested);
    for _ in 0..14 {
        let mid = (low + high) * 0.5;
        if contained(direction(mid)) { low = mid; } else { high = mid; }
    }
    direction(low)
}

pub(super) const FIT_EDGE: f32 = 0.94;

/// Bound a full actor turn about its planted/hover origin. Each horizontal
/// circle lies inside the circumscribed polygon at its original height.
pub(super) fn turn_envelope(points: &[[f32; 3]], authored_to_world: Mat4) -> Vec<[f32; 3]> {
    turn_envelope_about(points, authored_to_world, Vec3::ZERO)
}

/// [`turn_envelope`] about a vertical axis through `axis` (same space as the transformed
/// points). The Bestiary turns a Cinematic actor about its neutral body centre, which
/// can sit well away from the planted origin of a large monster.
pub(super) fn turn_envelope_about(points: &[[f32; 3]], authored_to_world: Mat4, axis: Vec3) -> Vec<[f32; 3]> {
    const SIDES: usize = 16;
    let scale = (std::f32::consts::PI / SIDES as f32).cos().recip();
    let directions: [(f32, f32); SIDES] = std::array::from_fn(|side| {
        (std::f32::consts::TAU * side as f32 / SIDES as f32).sin_cos()
    });
    points.iter().flat_map(|&point| {
        let p = authored_to_world.transform_point3(Vec3::from_array(point));
        let radius = (p.x - axis.x).hypot(p.z - axis.z) * scale;
        directions.map(|(sin, cos)| [axis.x + radius * cos, p.y, axis.z + radius * sin])
    }).collect()
}

/// The near plane of the stage projection ([`super::presentation_camera`]): the Act II host
/// value, else the viewpoint's (the source value, or the Act V host value of [`floor_clear_near`]).
fn near_plane(act: u8, source: &Viewpoint) -> f32 { if act == 2 { 8. } else { source.near } }

/// HOST POLICY margin of [`floor_clear_near`]: the near plane stays at this fraction of the
/// nearest sampled floor hit, so floor between the sampled rays also stays beyond it.
pub(super) const FLOOR_NEAR_MARGIN: f32 = 0.9;
/// HOST POLICY floor of [`floor_clear_near`] (HD): a stage never moves the near plane closer.
pub(super) const FLOOR_NEAR_MIN_HD: f32 = 1.;
/// Bottom-band rows sampled by [`floor_clear_near`], in NDC. The near plane meets a floor
/// below the eye first along the bottom frame edge.
const FLOOR_NEAR_ROWS: [f32; 6] = [-1., -0.96, -0.92, -0.88, -0.84, -0.8];
const FLOOR_NEAR_COLUMNS: usize = 33;

/// HOST POLICY near plane for a stage whose floor reaches the source near plane inside the frame
/// (A5.floor-clip-at-one-zoom). The installed 10 HD near plane cuts the Act V floor in a straight
/// line across the bottom rows: the floor below it vanishes and the surface under the stage shows.
///
/// Cast the bottom-band rays of the authored lens at every dolly tick of the act's wheel range
/// (16:9, the only aspect with a range; zoom only narrows the original frustum) against `floor`.
/// `None` when no ray meets the floor closer than the current near plane; else the new near
/// plane ([`FLOOR_NEAR_MARGIN`] times the nearest hit, at least [`FLOOR_NEAR_MIN_HD`]) and that
/// nearest hit depth. The screen
/// framing, orientation and actor placement are unchanged; only the depth clip moves closer.
pub(super) fn floor_clear_near(act: u8, source: &Viewpoint, floor: &[[Vec3; 3]]) -> Option<(f32, f32)> {
    let extent = (1920, 1080);
    let near = near_plane(act, source);
    let limit = settings(act).limit([extent.0, extent.1]);
    let lenses: Vec<_> = (0..=limit)
        .map(|tick| authored_lens(act, source, extent, tick as f32 * CINEMATIC_DOLLY_STEP_HD, 1., None)).collect();
    // Only floor inside the near slab of some lens can be cut: keep the triangles that touch the
    // bounding box of every lens's frustum between the eye and the current near plane.
    let initial = [Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)];
    let [lo, hi] = lenses.iter().flat_map(|lens| {
        let (right, up) = lens_axes(lens);
        let tan_v = (lens.vertical_fov * 0.5).tan();
        let tan_h = tan_v * lens.aspect;
        [(0., 0., 0.), (-1., -1., 1.), (1., -1., 1.), (-1., 1., 1.), (1., 1., 1.)]
            .map(|(x, y, depth)| lens.eye + (lens.forward + right * (x * tan_h) + up * (y * tan_v)) * depth * near)
    }).fold(initial, |[lo, hi], p| [lo.min(p), hi.max(p)]);
    let candidates: Vec<_> = floor.iter().copied().filter(|&[a, b, c]| {
        a.min(b).min(c).cmple(hi).all() && a.max(b).max(c).cmpge(lo).all()
    }).collect();
    let nearest = lenses.iter().flat_map(|lens| {
        let (right, up) = lens_axes(lens);
        let tan_v = (lens.vertical_fov * 0.5).tan();
        let tan_h = tan_v * lens.aspect;
        let candidates = &candidates;
        FLOOR_NEAR_ROWS.iter().flat_map(move |&y| (0..FLOOR_NEAR_COLUMNS).map(move |column| {
            let x = column as f32 / (FLOOR_NEAR_COLUMNS - 1) as f32 * 2. - 1.;
            // Unit depth along the lens axis: the ray parameter of a hit is its view depth.
            let ray = lens.forward + right * (x * tan_h) + up * (y * tan_v);
            candidates.iter().filter_map(|&triangle| ray_depth(lens.eye, ray, triangle)).fold(f32::INFINITY, f32::min)
        }))
    }).fold(f32::INFINITY, f32::min);
    (nearest < near).then(|| ((nearest * FLOOR_NEAR_MARGIN).max(FLOOR_NEAR_MIN_HD), nearest))
}

fn lens_axes(lens: &Camera) -> (Vec3, Vec3) {
    let right = lens.forward.cross(Vec3::Y).normalize();
    (right, right.cross(lens.forward))
}

/// The parameter of `eye + ray * t` (t > 0) on the triangle, either winding.
fn ray_depth(eye: Vec3, ray: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
    let (ab, ac) = (b - a, c - a);
    let normal = ray.cross(ac);
    let det = ab.dot(normal);
    if det.abs() < 1e-9 { return None; }
    let offset = eye - a;
    let u = offset.dot(normal) / det;
    let across = offset.cross(ab);
    let v = ray.dot(across) / det;
    let t = ac.dot(across) / det;
    (u >= 0. && v >= 0. && u + v <= 1. && t > 0.).then_some(t)
}

pub(super) fn framing_score(lens: Camera, points: impl IntoIterator<Item = Vec3>, [width, height]: [f32; 2]) -> f32 {
    let (view, projection) = lens.matrices;
    let m = Mat4::from_cols_array(&projection) * Mat4::from_cols_array(&view);
    points.into_iter().map(|point| {
        let p = m * point.extend(1.);
        (p.x.abs() / width).max(p.y.abs() / height).max(projection[14]) / p.w.max(0.01)
    }).fold(0., f32::max)
}

pub(super) fn initial_fit(act: u8, source: &Viewpoint, extent: (u32, u32), clear_x: f32,
    points: impl IntoIterator<Item = Vec3>) -> i32
{
    fit_ticks(act, source, extent, clear_x, points).unwrap_or_else(|_| settings(act).limit([extent.0, extent.1]))
}

/// The smallest dolly tick of the act's range whose authored lens frames `points`
/// ([`initial_fit`]), or the framing score at the last tick when none does.
pub(super) fn fit_ticks(act: u8, source: &Viewpoint, extent: (u32, u32), clear_x: f32,
    points: impl IntoIterator<Item = Vec3>) -> Result<i32, f32>
{
    let points: Vec<_> = points.into_iter().collect();
    let lens = |tick| authored_lens(act, source, extent, tick as f32 * CINEMATIC_DOLLY_STEP_HD, 1., None);
    let margins = [clear_x.clamp(0.1, 1.) * FIT_EDGE, FIT_EDGE];
    let limit = settings(act).limit([extent.0, extent.1]);
    (0..=limit).find(|&tick| framing_score(lens(tick), points.iter().copied(), margins) <= 1.)
        .ok_or_else(|| framing_score(lens(limit), points.iter().copied(), margins))
}

/// Optical zooms checked by [`near_clear_ticks`]: the whole wheel range, denser near 1x.
const NEAR_CHECK_ZOOMS: [f32; 8] = [1., 1.25, 1.6, 2., 2.5, 4., 8., 16.];

/// The smallest dolly that keeps every visible point of a full actor turn beyond the
/// authored near plane, at any optical zoom aimed at `head`. Points are the turn circles
/// in world space. Without them, or for an actor clear of the plane, this is 0 (the
/// authored eye). HOST rule: the original stage shows player-sized characters only.
pub(super) fn near_clear_ticks(act: u8, source: &Viewpoint, extent: (u32, u32), points: &[Vec3], head: Option<Vec3>) -> i32 {
    if points.is_empty() { return 0; }
    // Envelope points are sampled extremes; keep a small depth margin past the plane.
    let near = near_plane(act, source) * 1.02;
    let limit = settings(act).limit([extent.0, extent.1]);
    let clear = |lens: Camera| {
        let right = lens.forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(lens.forward);
        let tan_v = (lens.vertical_fov * 0.5).tan();
        let tan_h = tan_v * lens.aspect;
        points.iter().all(|&point| {
            let offset = point - lens.eye;
            let depth = offset.dot(lens.forward);
            let reach = depth.max(0.);
            depth >= near || offset.dot(right).abs() > reach * tan_h || offset.dot(up).abs() > reach * tan_v
        })
    };
    (0..=limit).find(|&tick| NEAR_CHECK_ZOOMS.iter().all(|&zoom| {
        clear(authored_lens(act, source, extent, tick as f32 * CINEMATIC_DOLLY_STEP_HD, zoom, head))
    })).unwrap_or(limit)
}

/// `near_ticks`: the minimum dolly from [`near_clear_ticks`] for the selected actor.
pub(super) fn controlled_camera(act: u8, source: &Viewpoint, extent: (u32, u32),
    mode: CinematicCameraMode, automatic_ticks: i32, zoom: f32, head: Option<Vec3>, near_ticks: i32,
) -> (Camera, CinematicLensSettings) {
    let scene = settings(act);
    let maximum_ticks = scene.limit([extent.0, extent.1]);
    let dolly_ticks = mode.distance(automatic_ticks, maximum_ticks).max(near_ticks.min(maximum_ticks));
    let hd = dolly_ticks as f32 * CINEMATIC_DOLLY_STEP_HD;
    let lens = authored_lens(act, source, extent, hd, zoom.max(1.), head);
    (lens, CinematicLensSettings { dolly_ticks, maximum_ticks, added_pitch_deg: scene.added_pitch_deg(dolly_ticks) })
}

pub(super) fn authored_lens(act: u8, source: &Viewpoint, extent: (u32, u32), hd: f32,
    zoom: f32, head: Option<Vec3>) -> Camera
{
    let view = settings(act);
    let limit = view.limit([extent.0, extent.1]);
    let ticks = ((hd / CINEMATIC_DOLLY_STEP_HD).round() as i32).clamp(0, limit);
    let hd = ticks as f32 * CINEMATIC_DOLLY_STEP_HD;
    build_lens(act, source, extent, hd, view.added_pitch_deg(ticks), source.fov, zoom, head)
}
fn pitched(forward: Vec3, extra_degrees: f32) -> Vec3 {
    if extra_degrees == 0. { return forward; }
    let (sin, cos) = extra_degrees.to_radians().sin_cos();
    let up = forward.cross(Vec3::Y).normalize().cross(forward);
    forward * cos + up * sin
}

fn build_lens(act: u8, source: &Viewpoint, extent: (u32, u32), dolly: f32,
    pitch: f32, fov: f32, zoom: f32, head: Option<Vec3>) -> Camera
{
    let aspect = extent.0 as f32 / extent.1 as f32;
    let eye = Vec3::from_array(source.eye) - source.forward() * dolly;
    let mut forward = pitched(source.forward(), pitch);
    let mut vertical_fov = fov;
    let head = head.filter(|_| zoom > 1.);
    if let Some(head) = head {
        let tangent = (fov * 0.5).tan();
        let weight = (zoom.ln() / 2.5_f32.ln()).clamp(0., 1.);
        forward = aim_inside_original_view(forward, (head - eye).normalize_or_zero(), tangent,
            tangent / zoom, aspect, weight);
        vertical_fov = 2. * (tangent / zoom).atan();
    }
    let view = Mat4::look_to_rh(eye, forward, Vec3::Y).to_cols_array();
    let (_, authored_projection) = presentation_camera(act, source, extent);
    let projection = if vertical_fov == source.fov { authored_projection } else {
        Mat4::perspective_infinite_reverse_rh(vertical_fov, aspect, near_plane(act, source)).to_cols_array()
    };
    Camera { matrices: host_camera(&view, &projection), eye, forward, vertical_fov, aspect }
}

pub(super) fn camera(act: u8, source: &Viewpoint, extent: (u32, u32), anchor: Vec3,
    zoom: f32, head: Option<Vec3>, experiment: Experiment, near_ticks: i32) -> Camera
{
    let aspect = extent.0 as f32 / extent.1 as f32;
    if matches!(experiment, Experiment::Baseline) {
        let zoom = zoom.max(zoom_min(act, source, extent));
        let hd = (source_actor_depth(source) * (zoom.recip() - 1.)).max(near_ticks as f32 * CINEMATIC_DOLLY_STEP_HD);
        return authored_lens(act, source, extent, hd, zoom.max(1.), head);
    }
    if let Experiment::AuthoredDistance(hd) = experiment {
        return authored_lens(act, source, extent, hd, zoom, head);
    }
    let distance = match experiment {
        Experiment::Dolly(distance) | Experiment::Narrow(distance) | Experiment::Hybrid(distance) => distance,
        Experiment::RimOriginal([distance, _]) | Experiment::RimExtended([distance, _]) => distance,
        _ => 0.,
    };
    let pitch = match experiment {
        Experiment::RimOriginal([_, pitch]) | Experiment::RimExtended([_, pitch]) => pitch,
        _ => 0.,
    };
    let tangent = (source.fov * 0.5).tan();
    let fov = match experiment {
        Experiment::Narrow(_) => 2. * (tangent * NARROW_TANGENT_RATIO).atan(),
        Experiment::Hybrid(_) => {
            let eye = Vec3::from_array(source.eye) - source.forward() * distance;
            2. * width_limited_tangent(source, anchor, eye, aspect, tangent).atan()
        }
        _ => source.fov,
    };
    build_lens(act, source, extent, distance, pitch, fov, 1., None)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cinematic_turn_envelope_covers_between_sampled_headings() {
        let transform = Mat4::from_rotation_y(0.37);
        let point = Vec3::new(3., 2., -4.);
        let polygon = turn_envelope(&[point.to_array()], transform);
        assert!(polygon.iter().all(|p| p[1] == point.y));
        for angle in 0..360 {
            let (sin, cos) = (angle as f32).to_radians().sin_cos();
            let support = polygon.iter().map(|p| p[0] * cos + p[2] * sin).fold(0., f32::max);
            assert!(support + 1e-5 >= point.x.hypot(point.z));
        }
    }

    #[test]
    fn cinematic_turn_envelope_about_an_offset_body_axis_covers_every_heading() {
        let transform = Mat4::from_rotation_y(-0.6);
        let axis = Vec3::new(1.25, 0., -2.);
        let point = Vec3::new(3., 2., -4.);
        let polygon = turn_envelope_about(&[point.to_array()], transform, axis);
        let p = transform.transform_point3(point);
        let radius = (p.x - axis.x).hypot(p.z - axis.z);
        for angle in 0..360 {
            let (sin, cos) = (angle as f32).to_radians().sin_cos();
            let support = polygon.iter().map(|q| (q[0] - axis.x) * cos + (q[2] - axis.z) * sin).fold(0., f32::max);
            assert!(polygon.iter().all(|q| q[1] == p.y));
            assert!(support + 1e-5 >= radius, "heading {angle}");
        }
        // About the planted origin the same point understates the turn on the axis side.
        let outward = Vec3::new(axis.x, 0., axis.z).normalize();
        let origin = turn_envelope(&[point.to_array()], transform).iter()
            .map(|q| q[0] * outward.x + q[2] * outward.z).fold(f32::NEG_INFINITY, f32::max);
        assert!(origin + 0.5 < axis.dot(outward) + radius);
        assert_eq!(turn_envelope(&[point.to_array()], transform), turn_envelope_about(&[point.to_array()], transform, Vec3::ZERO));
    }

    #[test]
    fn original_dolly_and_head_composition() {
        let source = Viewpoint {
            near: super::super::source::SOURCE_NEAR_HD,
            eye: [80., 4., 110.], yaw: -std::f32::consts::FRAC_PI_2, pitch: -1_f32.to_radians(),
            fov: 42_f32.to_radians(), player: [66., 0.5, 110.], player_yaw: 75_f32.to_radians(),
            scene_bounds: [Vec3::new(-60., 0., 60.), Vec3::new(70., 10., 120.2)],
            player_bounds: [Vec3::new(60., 0., 105.), Vec3::new(75., 10., 115.)],
            profile: String::new(), ibl: String::new(),
        };
        let extent = (1920, 1080);
        let anchor = Vec3::from_array(source.player);
        let head = anchor + Vec3::new(0., 6., 0.8);
        let sample = |experiment, zoom| camera(2, &source, extent, anchor, zoom, Some(head), experiment, 0);
        let baseline = sample(Experiment::Baseline, 1.);
        assert_eq!(baseline.matrices, sample(Experiment::Shipped, 1.).matrices);
        assert_eq!(baseline.matrices, sample(Experiment::Deeper(1.), 1.).matrices);
        assert!((deeper_site(&source, 1.).x - 60.).abs() < 1e-4);

        let wide = sample(Experiment::Dolly(5.), 1.);
        assert_eq!(wide.vertical_fov, source.fov);
        assert!((wide.eye.distance(baseline.eye) - 5.).abs() < 1e-5);
        assert_eq!(wide.eye, sample(Experiment::Narrow(5.), 1.).eye);
        assert!(sample(Experiment::Narrow(5.), 1.).vertical_fov < source.fov);
        assert_eq!(sample(Experiment::Hybrid(0.5), 1.).vertical_fov, source.fov);
        let hybrid = sample(Experiment::Hybrid(5.), 1.).metrics(&source, anchor);
        assert!((hybrid.frame_width_at_actor_hd - hybrid.centered_authored_width_hd).abs() < 1e-4);

        let close = sample(Experiment::Baseline, 4.);
        assert_eq!(close.eye, baseline.eye);
        assert!((close.forward - (head - close.eye).normalize()).length() < 1e-6);
        assert!(close.vertical_fov < source.fov * 0.3);
        assert_eq!(close.matrices.1[14], baseline.matrices.1[14]);

        assert_eq!(zoom_min(2, &source, extent), 1.);
        assert_eq!(zoom_min(4, &source, (1920, 1200)), 1.);
        assert_eq!(sample(Experiment::Baseline, 0.3).matrices, baseline.matrices);

        let high_head = head + Vec3::Y * 7.;
        let high = camera(2, &source, extent, anchor, 2.5, Some(high_head), Experiment::Baseline, 0);
        let right = high.forward.cross(Vec3::Y).normalize();
        let up = right.cross(high.forward);
        let original_tangent = (source.fov * 0.5).tan();
        let original_up = baseline.forward.cross(Vec3::Y).normalize().cross(baseline.forward);
        let ray = high.forward + right * high.aspect * (high.vertical_fov * 0.5).tan() + up * (high.vertical_fov * 0.5).tan();
        assert!(ray.dot(original_up) <= ray.dot(baseline.forward) * original_tangent);
    }

    /// The installed Act V Camera3DWidget values (eye, yaw, pitch, FOV and character anchor).
    fn act5_viewpoint() -> Viewpoint {
        Viewpoint {
            near: super::super::source::SOURCE_NEAR_HD,
            eye: [34., 4., -1258.5], yaw: -std::f32::consts::FRAC_PI_2, pitch: -1_f32.to_radians(),
            fov: 42_f32.to_radians(), player: [20., 0.5, -1258.5], player_yaw: 0.,
            scene_bounds: [Vec3::new(-60., 0., -1320.), Vec3::new(60., 20., -1200.)],
            player_bounds: [Vec3::new(10., 0., -1266.), Vec3::new(22., 10., -1251.)],
            profile: String::new(), ibl: String::new(),
        }
    }

    fn level_floor(height: f32) -> Vec<[Vec3; 3]> {
        let corner = |x: f32, z: f32| Vec3::new(x, height, z);
        (0..16).flat_map(|i| {
            let (x0, x1) = (i as f32 * 4., i as f32 * 4. + 4.);
            [[corner(x0, -1300.), corner(x1, -1300.), corner(x1, -1220.)], [corner(x0, -1300.), corner(x1, -1220.), corner(x0, -1220.)]]
        }).collect()
    }

    /// A5.floor-clip-at-one-zoom, CPU test of the geometry: the authored Act V lens looks 1 degree up,
    /// so its bottom frame row drops tan(21) cos(1) - sin(1) = 0.3664 HD per HD of depth. A floor at
    /// the measured 0.53 HD support height meets that row at 9.47 HD from the authored eye, inside the
    /// 10 HD source near plane. The 16:9 wheel dolly (5 HD) also lowers the eye by 5 sin(1) HD, so the
    /// nearest hit is at the last tick. A level floor at 0 HD clears the source plane at every tick.
    #[test]
    fn act5_floor_clear_near_pulls_the_plane_in_front_of_the_floor() {
        let mut source = act5_viewpoint();
        let (sin, cos) = 1_f32.to_radians().sin_cos();
        let drop = 21_f32.to_radians().tan() * cos - sin;
        let dolly = settings(5).limit([1920, 1080]) as f32 * CINEMATIC_DOLLY_STEP_HD;
        assert!(((4. - 0.53) / drop - 9.47).abs() < 0.01);
        let (near, nearest) = floor_clear_near(5, &source, &level_floor(0.53)).expect("the source near plane cuts this floor");
        assert!((nearest - (4. - dolly * sin - 0.53) / drop).abs() < 0.01, "{nearest}");
        assert!((near - nearest * FLOOR_NEAR_MARGIN).abs() < 1e-5 && near < source.near);
        assert!(floor_clear_near(5, &source, &level_floor(0.)).is_none());
        // Only the depth clip moves: the frame keeps the authored view and screen scale.
        let before = super::super::presentation_camera(5, &source, (1920, 1080));
        source.near = near;
        let after = super::super::presentation_camera(5, &source, (1920, 1080));
        assert_eq!(before.0, after.0);
        assert_eq!([before.1[0], before.1[5]], [after.1[0], after.1[5]]);
        assert_eq!(after.1[14], near);
        for tick in [0, 10, 20] {
            let lens = authored_lens(5, &source, (1920, 1080), tick as f32 * CINEMATIC_DOLLY_STEP_HD, 1., None);
            assert_eq!(lens.matrices.1[14], near, "tick {tick}");
        }
        assert!(floor_clear_near(5, &source, &level_floor(0.53)).is_none(), "the new plane clears the floor at every tick");
    }

    #[test]
    fn fit_ticks_reports_the_limit_score_when_nothing_fits() {
        let source = act5_viewpoint();
        let extent = (1920, 1080);
        let anchor = Vec3::from_array(source.player);
        let column = |height: f32| [anchor, anchor + Vec3::Y * height];
        assert_eq!(fit_ticks(5, &source, extent, 0.45, column(4.)), Ok(0));
        let tall = fit_ticks(5, &source, extent, 0.45, column(12.));
        assert!(matches!(tall, Err(score) if score > 1.), "{tall:?}");
        assert_eq!(initial_fit(5, &source, extent, 0.45, column(12.)), settings(5).limit([1920, 1080]));
    }

    #[test]
    fn cinematic_test_authored_dolly_preserves_projection_and_exact_original() {
        let source = Viewpoint {
            near: super::super::source::SOURCE_NEAR_HD,
            eye: [30., 4., -789.], yaw: -std::f32::consts::FRAC_PI_2, pitch: -1_f32.to_radians(),
            fov: 42_f32.to_radians(), player: [16., 0.5, -789.], player_yaw: 75_f32.to_radians(),
            scene_bounds: [Vec3::new(-70., 0., -850.), Vec3::new(40., 10., -720.)],
            player_bounds: [Vec3::new(10., 0., -795.), Vec3::new(20., 10., -780.)],
            profile: String::new(), ibl: String::new(),
        };
        let extent = (1920, 1080);
        let anchor = Vec3::from_array(source.player);
        let head = Some(anchor + Vec3::Y * 4.);
        let original = camera(4, &source, extent, anchor, 1., head, Experiment::Baseline, 0);
        let sample = |mode, auto, zoom| controlled_camera(4, &source, extent, mode, auto, zoom, head, 0);
        let (reset, _) = sample(CinematicCameraMode::Original, 60, 1.);
        assert_eq!(reset.matrices, original.matrices);
        let stock_head = camera(4, &source, extent, anchor, 5., head, Experiment::Baseline, 0);
        let (head_zoom, _) = sample(CinematicCameraMode::Original, 60, 5.);
        assert!((head_zoom.matrices.1[5] - stock_head.matrices.1[5]).abs() < 2e-6);
        assert!((head_zoom.forward - stock_head.forward).length() < 2e-6);
        for (ticks, distance) in [(0, 0.), (20, 5.), (46, 11.50), (57, 14.25), (65, 16.25), (240, 16.25)] {
            let (dolly, settings) = sample(CinematicCameraMode::Manual(ticks), 0, 1.);
            let (auto, _) = sample(CinematicCameraMode::Auto, ticks, 1.);
            assert_eq!(dolly.matrices, auto.matrices);
            assert!((dolly.eye.distance(original.eye) - distance).abs() < 1e-4);
            assert_eq!(dolly.matrices.1, original.matrices.1);
            assert!((dolly.forward.y.asin().to_degrees() - (1. + settings.added_pitch_deg)).abs() < 1e-4);
        }
    }
}
