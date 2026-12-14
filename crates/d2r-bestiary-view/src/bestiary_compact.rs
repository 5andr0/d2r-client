//! The original Sanctuary heart's central platform, with a stationary Stone surround.
use std::{path::Path, sync::Arc};

use d2r_assets::{gamefiles, gr2::Reader, model, source::{AssetBytes, AssetSource}};
use d2r_map::generation::{
    stream_source::WindowKey,
    window_packets::water_materials::ForwardPlace,
    window_producer::{EngineConfig, ProducerInputs, TerrainCompute, WindowEngine},
};
use d2r_map::placement::{MapPlan, PiecePlacement};
use serde_json::Value;

use crate::bestiary_stage::{PENTAGRAM_LOD, pentagram_centre};

const HEART: &str = "data/hd/env/preset/act4/diab/heart.json";
const HEART_DS1: &str = "data/global/tiles/act4/diab/heart.ds1";
const HEART_TERRAIN: &str = "data/hd/env/preset/act4/diab/heart/terrain_lod0.model";
const STAR_DEFINITION: &str = "data/hd/env/model/act4/diab/act4_diab_cathedral/pentagram01.model";
const LAVA_DEFINITION: &str = "data/hd/env/model/act4/lava/act4_lava_river_flow/diab_heart_center.model";
const LAVA_LOD: &str = "data/hd/env/model/act4/lava/act4_lava_river_flow/diab_heart_center_lod0.model";
const DONOR: WindowKey = WindowKey { x: 0, z: 0 };

pub(super) struct CompactSource {
    pub engine: WindowEngine,
    pub key: WindowKey,
    pub star: [f32; 3],
    pub platform_radius: f32,
    pub walkable: Vec<[[f32; 3]; 3]>,
    pub lava: [ForwardPlace; 1],
    pub pavement: Vec<u8>,
    pub pavement_offset: [f32; 3],
}

impl CompactSource {
    pub fn load(root: &Path) -> Result<Self, String> {
        Self::load_with_compute(root, crate::generated::terrain_compute()?)
    }

    pub(super) fn load_with_compute(root: &Path, compute: Arc<dyn TerrainCompute>) -> Result<Self, String> {
        let read = |path| gamefiles::read_under(&root.join(".local/extracted"), path)
            .map_err(|error| format!("{path}: {error}"));
        let ds1 = read(HEART_DS1)?;
        let span = |at| ds1.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        if span(4) != Some(24) || span(8) != Some(24) {
            return Err("Sanctuary heart no longer spans 24 by 24 tiles".into());
        }
        let heart = scoped_heart(&read(HEART)?)?;
        let star_model = parse_model(&read(PENTAGRAM_LOD)?)?;
        let (centre, platform_radius) = pentagram_centre(&star_model, heart.star.visible)
            .ok_or("compact Sanctuary: missing source star pavement")?;
        let pavement = read(HEART_TERRAIN)?;
        let err = |error: d2r_map::generation::window_producer::ProducerError| error.to_string();
        let mut inputs = ProducerInputs::from_window_sources(root, Default::default(), compute).map_err(err)?;
        let source = inputs.source.clone();
        let scoped = heart.preset;
        inputs.source = Arc::new(move || {
            Ok(Box::new(HeartSource { source: source()?, scoped: scoped.clone() }))
        });
        let engine = WindowEngine::new(inputs.with_plan(heart_plan()).map_err(err)?, EngineConfig::default());
        // The original Standard packet applies the host's preset anchor.
        // Draw the lava and pavement in that same coordinate system.
        let (owner, entity, visible, world) = crate::generated::model_place_in(&engine, PENTAGRAM_LOD)
            .map_err(|error| error.to_string())?;
        if owner != [0, 0] || entity != heart.star.name || visible != heart.star.visible
            || world[..3] != heart.star.world()[..3] {
            return Err(format!("compact star packet changed placement: {owner:?} {entity} {world:?}"));
        }
        let placement = [world[3][0], world[3][1], world[3][2]];
        let offset: [f64; 3] = std::array::from_fn(|axis| placement[axis] - heart.star.translation[axis]);
        let pavement_offset = offset.map(|v| v as f32);
        let star = std::array::from_fn(|axis| centre[axis] + placement[axis] as f32);
        let apron = crate::bestiary_stone::compact_walkable(&pavement)?;
        let apron_y = apron.first().ok_or("empty Sanctuary paving")?[0][1] + pavement_offset[1];
        let mut walkable = walkable_star(&star_model, visible, placement, star[1], apron_y);
        walkable.extend(apron.into_iter().map(|face| {
            face.map(|point| std::array::from_fn(|axis| point[axis] + pavement_offset[axis]))
        }));
        let mut lava_world = heart.lava.world();
        for (axis, value) in offset.into_iter().enumerate() {
            lava_world[3][axis] += value;
        }
        let lava = [ForwardPlace {
            model: LAVA_LOD.to_string(), world: lava_world, visible: heart.lava.visible,
            entity: heart.lava.name, window: [0, 0],
        }];
        println!("906 bestiary compact Chaos source preset=862 donor=1 standard_placements=1 lava_placements=1 star={star:?} walkable_triangles={}", walkable.len());
        Ok(Self { engine, key: DONOR, star, platform_radius, walkable, lava, pavement, pavement_offset })
    }
}

fn parse_model(data: &[u8]) -> Result<model::Model, String> {
    let mut reader = Reader::new(data).map_err(|error| error.to_string())?;
    model::read_model(&mut reader).map_err(|error| error.to_string())
}

fn heart_plan() -> MapPlan {
    MapPlan {
        // Installed levels.txt Chaos Sanctuary, and LvlPrest Def 862 File1.
        act: 3, level: 108, level_type: Some(28), seed: crate::rof::DEFAULT_SEED,
        map_seed: None, difficulty: None, origin_tiles: [0, 0], size_cells: [3, 3], vis: [0; 8],
        pieces: vec![PiecePlacement {
            def: 862, file: 0, flags: 0, cell: [0, 0], room_seeds: vec![0; 9],
            room_flags: 0, size_tiles: None, origin_tiles: None, single_room: false,
            level_id: None, level_type: None,
        }],
        wild: Default::default(), preset_units: Vec::new(), level_points: Vec::new(),
    }
}

struct HeartSource {
    source: Box<dyn AssetSource + Send>,
    scoped: AssetBytes,
}

impl AssetSource for HeartSource {
    fn read(&mut self, path: &str) -> d2r_assets::Result<AssetBytes> {
        if path.eq_ignore_ascii_case(HEART) { return Ok(self.scoped.clone()); }
        self.source.read(path)
    }

    fn game_files_session(&self) -> Option<&'static gamefiles::GameFiles> {
        self.source.game_files_session()
    }
}

struct Heart {
    preset: AssetBytes,
    star: Placement,
    lava: Placement,
}

struct Placement {
    name: String,
    translation: [f64; 3],
    visible: u32,
}

impl Placement {
    fn world(&self) -> [[f64; 4]; 4] {
        let [x, y, z] = self.translation;
        [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [x, y, z, 1.]]
    }
}

fn scoped_heart(bytes: &[u8]) -> Result<Heart, String> {
    let mut json: Value = serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
        .map_err(|error| format!("{HEART}: {error}"))?;
    let entities = json["entities"].as_array_mut().ok_or("heart has no source placements")?;
    let find = |filename| -> Result<(Placement, Value), String> {
        let mut matching = entities.iter().filter(|entity| model_component(entity)["filename"] == filename);
        let entity = matching.next().ok_or_else(|| format!("heart lacks {filename}"))?;
        if matching.next().is_some() { return Err(format!("heart has several {filename} placements")); }
        Ok((identity_placement(entity)?, entity.clone()))
    };
    let (star, entity) = find(STAR_DEFINITION)?;
    let (lava, _) = find(LAVA_DEFINITION)?;
    *entities = vec![entity];
    // The runtime resolves these selected entities' original model/material closure.
    // The preset's optional dependency inventory also lists removed props and effects.
    if let Some(preset) = json.as_object_mut() { preset.remove("dependencies"); }
    let retained = serde_json::to_vec(&json).map_err(|error| error.to_string())?;
    Ok(Heart { preset: AssetBytes::new(HEART, retained), star, lava })
}

fn model_component(entity: &Value) -> &Value {
    entity["components"].as_array().into_iter().flatten()
        .find(|component| component["type"] == "ModelDefinitionComponent").unwrap_or(&Value::Null)
}

fn identity_placement(entity: &Value) -> Result<Placement, String> {
    let name = entity["name"].as_str().ok_or("heart placement has no source name")?;
    let transform = entity["components"].as_array().into_iter().flatten()
        .find(|component| component["type"] == "TransformDefinitionComponent")
        .ok_or_else(|| format!("{name} lacks its source transform"))?;
    let position = &transform["position"];
    let orientation = &transform["orientation"];
    let scale = &transform["scale"];
    if ["x", "y", "z"].iter().any(|axis| scale[*axis].as_f64() != Some(1.) || orientation[*axis].as_f64() != Some(0.))
        || orientation["w"].as_f64() != Some(1.)
    {
        return Err(format!("{name} no longer has unit scale and identity orientation"));
    }
    let translation = ["x", "y", "z"].map(|axis| position[axis].as_f64().unwrap_or(f64::NAN));
    let visible = model_component(entity)["visibleLayers"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    if !translation.iter().all(|v| v.is_finite()) || visible != 1 {
        return Err(format!("{name} has an invalid translation or changed source layer"));
    }
    Ok(Placement { name: name.to_string(), translation, visible })
}

fn walkable_star(model: &model::Model, visible: u32, placement: [f64; 3], star_y: f32, apron_y: f32) -> Vec<[[f32; 3]; 3]> {
    let mut floor = Vec::new();
    for mesh in model.meshes.iter().filter(|mesh| mesh.render_layer & visible != 0) {
        for face in mesh.indices.chunks_exact(3) {
            let tri: [[f32; 3]; 3] = std::array::from_fn(|i| {
                let p = mesh.vertices[face[i] as usize].position;
                std::array::from_fn(|axis| (f64::from(p[axis]) + placement[axis]) as f32)
            });
            let [a, b, c] = tri.map(glam::Vec3::from_array);
            let normal = (b - a).cross(c - a).normalize_or_zero();
            // Keep the star top and the exposed tops of steps leading down to
            // the surrounding paving. Exclude the undersides above the lava.
            let top = tri.iter().all(|v| (v[1] - star_y).abs() <= 0.5);
            let step = tri.iter().all(|v| v[1] >= apron_y && v[1] <= star_y + 0.5)
                && face.iter().all(|&i| mesh.vertices[i as usize].normal[1] > 0.);
            if normal.y.abs() >= 0.95 && (top || step) {
                floor.push(tri);
            }
        }
    }
    floor
}

#[cfg(test)]
mod tests {
    use super::*;

    fn height(faces: &[[[f32; 3]; 3]], p: [f32; 2]) -> Option<f32> {
        use glam::Vec2;
        let p = Vec2::from_array(p);
        faces.iter().filter_map(|&[a, b, c]| {
            let xz = |pt: [f32; 3]| Vec2::new(pt[0], pt[2]);
            let u = xz(b) - xz(a);
            let v = xz(c) - xz(a);
            let q = p - xz(a);
            let det = u.perp_dot(v);
            if det.abs() < 1e-6 { return None; }
            let t = q.perp_dot(v) / det;
            let w = u.perp_dot(q) / det;
            (t >= -1e-5 && w >= -1e-5 && t + w <= 1.00001)
                .then(|| a[1] + t * (b[1] - a[1]) + w * (c[1] - a[1]))
        }).max_by(f32::total_cmp)
    }

    #[test]
    fn bestiary_compact_original_heart_joins_stone_and_has_local_lava_below_the_openings() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).unwrap_or_else(|e| panic!("{path}: {}", e.0));
        let source = read(HEART);
        let filtered = scoped_heart(&source).unwrap();
        let json: Value = serde_json::from_slice(filtered.preset.bytes()).unwrap();
        assert_eq!(json["entities"].as_array().unwrap().len(), 1);
        assert_eq!(model_component(&json["entities"][0])["filename"], STAR_DEFINITION);
        assert_eq!(heart_plan().pieces.len(), 1);

        let stone = crate::bestiary_stone::compact_walkable(&read(HEART_TERRAIN)).unwrap();
        let lava = parse_model(&read(LAVA_LOD)).unwrap();
        let lava: Vec<_> = lava.meshes.iter().flat_map(|mesh| {
            mesh.indices.chunks_exact(3)
                .map(|face| std::array::from_fn(|i| mesh.vertices[face[i] as usize].position))
        }).collect();
        assert_eq!(lava.len(), 72);
        let mut openings = 0;
        for x in 60..=180 {
            for z in 60..=180 {
                let p = [x as f32, z as f32];
                let stone_y = height(&stone, p);
                let lava_y = height(&lava, p);
                if x == 60 || x == 180 || z == 60 || z == 180 {
                    assert!((stone_y.unwrap() - 7.4986405).abs() < 0.0001);
                }
                if let Some(y) = lava_y { assert!(y < 7.4986405); }
                if stone_y.is_none() {
                    assert!(lava_y.is_some(), "hole beneath the original lava at {p:?}");
                    openings += 1;
                }
            }
        }
        assert!(openings > 5000, "expected the original central openings, found {openings}");
        let star = parse_model(&read(PENTAGRAM_LOD)).unwrap();
        let (local, _) = pentagram_centre(&star, filtered.star.visible).unwrap();
        let [x, y, z] = std::array::from_fn(|i| local[i] + filtered.star.translation[i] as f32);
        let support = walkable_star(&star, filtered.star.visible, filtered.star.translation, y, stone[0][0][1]);
        assert!((height(&support, [x, z]).unwrap() - y).abs() < 0.1);
        let floor = super::super::WalkableFloor::new(support.into_iter().chain(stone).collect());
        let exposed = [80., 109.];
        assert!(height(&lava, exposed).is_some());
        assert!(floor.support([exposed[0], y, exposed[1]], &[]).is_none());
        assert!(floor.support([x, y, z], &[[exposed[0] - x, exposed[1] - z]]).is_none());
        println!("Sanctuary exposed lava rejects actor contact at {exposed:?}");
    }
}
