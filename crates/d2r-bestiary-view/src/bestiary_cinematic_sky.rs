//! Runtime-only continuation of the original Act IV sky's open upper and lateral rims.
use super::{ModelRoots, Mat4, Vec3, packets, standard};
use d2r_assets::{gr2::{Reader, half}, model};
use d2r_render::standard_rock_component::AuthoredFrame;

const SOURCE: &str = "data/hd/env/model/ui/ui_skybox/act4_sky_lod0.model";
const SECTION: &str = "act4_skyShape";
// Remain inside the original position exponent, keeping X, Z and the exact
// shared join rows byte-identical. This height covers the test's 6° pitch
// and 42° vertical lens through +60 HD wherever the source arc reaches.
const UPPER_MODEL_Y: f32 = 145.;
const SIDE_MODEL_Z: f32 = 210.;
const INWARD_UV: f32 = 8. / 1024.;

pub(super) struct SkyRim {
    geometry: standard::StandardExtraGeometry,
    top: Vec<[Vec3; 2]>,
    sides: [[Vec3; 2]; 2],
    pub active: bool,
}

impl SkyRim {
    pub fn bind(device: &wgpu::Device, roots: &ModelRoots, draws: &[packets::packet::DrawReceipt],
        standard: &standard::StandardWindow, pipeline: &standard::StandardPipeline) -> Result<Self, String>
    {
        let (index, draw) = draws.iter().enumerate().find(|(_, draw)| {
            draw.source == SOURCE && draw.part == SECTION && draw.technique == "StandardMaterial"
        }).ok_or("Act IV original sky draw missing")?;
        let mesh = source_mesh(&roots.read(SOURCE).map_err(|e| e.to_string())?)?;
        let world = Mat4::from_cols_array_2d(&draw.world.map(|v| v.map(|n| n as f32)));
        let (vertices, indices, top, sides) = strip(&mesh, world)?;
        let geometry = standard.extra_geometry(device, pipeline, (index, mesh.raw_vertices.bytes(), &mesh.indices),
            &vertices, &indices).map_err(|e| e.to_string())?;
        println!("906 Act IV sky rim bound original packet draw {index}, {} vertices / {} indices, 16 upper, two lateral and two corner quads",
            mesh.vertices.len(), mesh.indices.len());
        Ok(Self { geometry, top, sides, active: false })
    }

    pub fn record(&self, standard: &standard::StandardWindow, pass: &mut wgpu::RenderPass<'_>,
        offsets: &[u32])
    {
        if self.active {
            standard.record_extra_geometry(pass, offsets, &self.geometry);
        }
    }

    pub fn exposed_ndc(&self, frame: &AuthoredFrame) -> f32 {
        exposed_ndc(&self.top, &frame.view, &frame.projection)
    }

    pub fn lateral_ndc(&self, frame: &AuthoredFrame) -> [f32; 2] {
        lateral_ndc(self.sides, &frame.view, &frame.projection)
    }
}

fn lateral_ndc(sides: [[Vec3; 2]; 2], view: &[f32; 16], projection: &[f32; 16]) -> [f32; 2] {
    let clip = Mat4::from_cols_array(projection) * Mat4::from_cols_array(view);
    [0, 1].map(|index| {
        let sign = if index == 0 { 1. } else { -1. };
        sides[index].into_iter().map(|point| clip * point.extend(1.)).filter(|p| p.w > 0.)
            .map(|p| (1. - sign * p.x / p.w).max(0.)).fold(0., f32::max)
    })
}

fn exposed_ndc(edges: &[[Vec3; 2]], view: &[f32; 16], projection: &[f32; 16]) -> f32 {
    let clip = Mat4::from_cols_array(projection) * Mat4::from_cols_array(view);
    let mut exposure = 0_f32;
    for edge in edges {
        let [a, b] = edge.map(|p| clip * p.extend(1.));
        if a.w <= 0. || b.w <= 0. { continue; }
        let a = a.truncate() / a.w;
        let b = b.truncate() / b.w;
        if a.x.max(b.x) < -1. || a.x.min(b.x) > 1. { continue; }
        let at = |p: Vec3| {
            let x = p.x.clamp(-1., 1.);
            if x == p.x { p.y } else { a.y + (x - a.x) * (b.y - a.y) / (b.x - a.x) }
        };
        exposure = exposure.max(1. - at(a).min(at(b)));
    }
    exposure
}

type Strip = (Vec<u8>, Vec<u32>, Vec<[Vec3; 2]>, [[Vec3; 2]; 2]);

fn source_mesh(bytes: &[u8]) -> Result<model::Mesh, String> {
    let mut reader = Reader::new(bytes).map_err(|e| e.to_string())?;
    let model = model::read_model(&mut reader).map_err(|e| e.to_string())?;
    model.meshes.into_iter().find(|m| m.name == SECTION).ok_or_else(|| "Act IV sky section missing".into())
}

fn strip(mesh: &model::Mesh, world: Mat4) -> Result<Strip, String> {
    let raw = &mesh.raw_vertices;
    if raw.stride() != 20 || mesh.skinned || mesh.groups.len() != 1 {
        return Err("Act IV sky section has an unexpected vertex or material layout".into());
    }
    let rim = mesh.vertices.iter().map(|v| v.position[1]).fold(f32::NEG_INFINITY, f32::max);
    let (negative, positive) = mesh.vertices.iter().map(|v| v.position[2]).fold((0_f32, 0_f32),
        |(negative, positive), z| (negative.min(z), positive.max(z)));
    let sign_side = |index: usize| -> Option<usize> {
        let z = mesh.vertices[index].position[2];
        if z == negative { Some(0) } else if z == positive { Some(1) } else { None }
    };
    let source = |index: usize| -> [u8; 20] {
        raw.bytes()[index * 20..(index + 1) * 20].try_into().unwrap()
    };
    let world_pt = |index: usize| world.transform_point3(Vec3::from_array(mesh.vertices[index].position));
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut top = Vec::new();
    let mut sides = [[Vec3::ZERO; 2]; 2];
    let mut side_count = 0;
    let mut quad = |rows: [[u8; 20]; 4]| {
        let first = (vertices.len() / 20) as u32;
        vertices.extend(rows.into_iter().flatten());
        // Inherit the source face orientation across the shared edge.
        indices.extend([1, 0, 2, 1, 2, 3].map(|i| first + i));
    };
    for triangle in mesh.indices.chunks_exact(3) {
        for (&a, &b) in triangle.iter().zip(triangle.iter().cycle().skip(1)).take(3) {
            let [a, b] = [a as usize, b as usize];
            let [pa, pb] = [a, b].map(|i| Vec3::from_array(mesh.vertices[i].position));
            if pa.y == rim && pb.y == rim {
                quad([source(a), source(b), grow(source(a), pa, true, false), grow(source(b), pb, true, false)]);
                top.push([world_pt(a), world_pt(b)]);
            }
            if let Some(side) = sign_side(a).filter(|&side| sign_side(b) == Some(side)) {
                quad([source(a), source(b), grow(source(a), pa, false, true), grow(source(b), pb, false, true)]);
                side_count += 1;
                sides[side] = [world_pt(a), world_pt(b)];
                let (index, p) = if pa.y == rim { (a, pa) } else { (b, pb) };
                let origin = source(index);
                let corner = [origin, grow(origin, p, pa.y == rim, pa.y != rim),
                    grow(origin, p, pa.y != rim, pa.y == rim), grow(origin, p, true, true)];
                quad(corner);
            }
        }
    }
    if top.len() != 16 || side_count != 2 {
        return Err(format!("Unexpected Act IV sky rim segments: {} top, {side_count} sides", top.len()));
    }
    Ok((vertices, indices, top, sides))
}

fn grow(mut row: [u8; 20], mut position: Vec3, upper: bool, outside: bool) -> [u8; 20] {
    if upper {
        position.y = UPPER_MODEL_Y;
        nudge_uv(&mut row, 18, INWARD_UV);
    }
    if outside {
        position.z = SIDE_MODEL_Z.copysign(position.z);
        // The shape's endpoint at negative Z has U near 1, and the other near 0.
        nudge_uv(&mut row, 16, INWARD_UV.copysign(position.z));
        let exponent = (position.abs().max_element().log2() / 13. * 32767.).ceil() as i16;
        row[6..8].copy_from_slice(&exponent.to_le_bytes());
        let scale = (13. * f32::from(exponent) / 32767.).exp2();
        for (at, coordinate) in position.to_array().into_iter().enumerate() {
            let packed = (coordinate / scale * 32767.).round() as i16;
            row[at * 2..at * 2 + 2].copy_from_slice(&packed.to_le_bytes());
        }
    } else if upper {
        let exponent = i16::from_le_bytes(row[6..8].try_into().unwrap()) as f32 / 32767.;
        let scale = (13. * exponent).exp2();
        let y = (position.y / scale * 32767.).round() as i16;
        row[2..4].copy_from_slice(&y.to_le_bytes());
    }
    row
}

fn nudge_uv(row: &mut [u8; 20], at: usize, shift: f32) {
    let old = u16::from_le_bytes(row[at..at+2].try_into().unwrap());
    let target = (half(old) + shift).clamp(0., 1.);
    let mut bounds = (0, 0x3c00);
    while bounds.0 < bounds.1 {
        let mid = (bounds.0 + bounds.1) / 2;
        if half(mid) < target { bounds.0 = mid + 1; } else { bounds.1 = mid; }
    }
    row[at..at+2].copy_from_slice(&bounds.0.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{SceneSource, camera::{self, Experiment}, source};
    use std::path::PathBuf;

    #[test]
    #[ignore = "uses the installed Act IV sky mesh and camera"]
    fn cinematic_followup_source_rim_and_pitched_coverage() {
        d2r_assets::gamefiles::require();
        let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let scene = SceneSource::load(&root, 4).unwrap();
        let placement = scene.scene.placements.iter().find(|p| &*p.row.resolved_model == SOURCE).unwrap();
        let transform = placement.row.chain.last().unwrap()["transform"].clone();
        let rows = d2r_map::generation::stamps::transform_matrix(&transform).unwrap();
        let world = Mat4::from_cols_array_2d(&rows);
        let mesh = source_mesh(&source::read(&root, SOURCE).unwrap()).unwrap();
        let (vertices, indices, rim, sides) = strip(&mesh, world).unwrap();
        assert_eq!((vertices.len(), indices.len()), (20 * 4 * 20, 20 * 6));
        for quad in vertices.chunks_exact(80).filter(|quad| quad[0..2] == quad[40..42] && quad[4..8] == quad[44..48]) {
            let uv = |at: usize| half(u16::from_le_bytes(quad[at..at+2].try_into().unwrap()));
            assert_eq!(uv(16), uv(56));
            assert_eq!(uv(36), uv(76));
            assert!((uv(58) - uv(18) - INWARD_UV).abs() < 0.00001);
            assert!((uv(78) - uv(38) - INWARD_UV).abs() < 0.00001);
        }
        for (distance, pitch, range) in [
            (0., 0., 0. ..0.001), (11.5, 0., 8. ..11.), (38.75, 0., 39. ..45.),
            (11.5, 6., 169. ..173.), (38.75, 6., 197. ..203.),
        ] {
            let lens = camera::camera(4, &scene.viewpoint, (1920, 1080), Vec3::ZERO, 1., None,
                Experiment::RimExtended([distance, pitch]), 0);
            let pixels = exposed_ndc(&rim, &lens.matrices.0, &lens.matrices.1) * 540.;
            println!("Act IV original rim at +{distance} HD, +{pitch}°: {pixels:.2} px");
            assert!(range.contains(&pixels), "{distance} HD / {pitch}°: {pixels}");
            let upper_rim: Vec<_> = rim.iter().map(|edge| edge.map(|p| {
                Vec3::new(p.x, world.transform_point3(Vec3::Y * UPPER_MODEL_Y).y, p.z)
            })).collect();
            assert_eq!(exposed_ndc(&upper_rim, &lens.matrices.0, &lens.matrices.1), 0.);
            if distance <= 16.25 {
                let extended = sides.map(|edge| edge.map(|p| Vec3::new(p.x, p.y,
                    world.transform_point3(Vec3::new(0., 0., SIDE_MODEL_Z.copysign(p.z - world.w_axis.z))).z)));
                assert_eq!(lateral_ndc(extended, &lens.matrices.0, &lens.matrices.1), [0.; 2]);
            }
        }
    }
}
