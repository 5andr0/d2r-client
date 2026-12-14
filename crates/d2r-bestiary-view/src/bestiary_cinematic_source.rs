//! Installed character-select camera and preset scene data used by the Bestiary.
use glam::{Mat4, Vec3};
use d2r_assets::gamefiles;
use d2r_map::generation::{assembled::AssembledPiece, stream_source::WindowKey};
use serde_json::{Value, json};
use std::path::Path;

const LAYOUT: &str = "data/global/ui/layouts/mainmenupanelhd.json";
const PRESET: &str = "data/hd/env/preset/ui/frontendact2.json";
const ACT2_PAVING: &str = "data/hd/env/model/ui/ui_act2_vignette/ui_act2_vignette_terrain";
const ACT2_ENTRANCE: &str = "data/hd/env/model/ui/ui_act2_vignette/architecture/ui_entrance01";

/// The installed Camera3DWidget near plane in HD (see [`Viewpoint::camera`]).
pub(super) const SOURCE_NEAR_HD: f32 = 10.;

#[derive(Clone, Debug)]
pub(super) struct Viewpoint {
    /// Near plane of [`Viewpoint::camera`]: [`SOURCE_NEAR_HD`] unless a stage sets its host value
    /// (Act V, `camera::floor_clear_near`).
    pub near: f32,
    pub eye: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub fov: f32,
    pub scene_bounds: [Vec3; 2],
    pub player_bounds: [Vec3; 2],
    pub player: [f32; 3],
    pub player_yaw: f32,
    pub profile: String,
    pub ibl: String,
}

impl Viewpoint {
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, -sp, cy * cp)
    }

    pub fn camera(&self, (w, h): (u32, u32)) -> ([f32; 16], [f32; 16]) {
        let view = Mat4::look_to_rh(Vec3::from_array(self.eye), self.forward(), Vec3::Y);
        // Use infinite reverse-Z with a 10 HD near plane and the viewport aspect ratio.
        let projection = Mat4::perspective_infinite_reverse_rh(self.fov, w as f32 / h as f32, self.near);
        (view.to_cols_array(), projection.to_cols_array())
    }

}

pub(super) fn read(root: &Path, path: &str) -> Result<Vec<u8>, String> {
    gamefiles::read_under(&root.join(".local/extracted"), path).map_err(|e| format!("{path}: {e}"))
}

fn definition(root: &Path, path: &str) -> Result<Value, String> {
    let bytes = read(root, path)?;
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .map_err(|error| format!("{path}: {error}"))
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value[key].as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("Missing character-select {key}"))
}

fn number(value: &Value) -> Result<f32, String> {
    value.as_f64().map(|n| n as f32).filter(|n| n.is_finite())
        .ok_or_else(|| "Invalid character-select number".into())
}

fn vec3(value: &Value) -> Result<[f32; 3], String> {
    if value.is_array() {
        Ok([number(&value[0])?, number(&value[1])?, number(&value[2])?])
    } else {
        Ok([number(&value["x"])?, number(&value["y"])?, number(&value["z"])?])
    }
}

fn viewpoints(root: &Path) -> Result<Vec<Viewpoint>, String> {
    let bytes = read(root, LAYOUT)?;
    let text = std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .map_err(|e| format!("{LAYOUT}: {e}"))?;
    let layout = d2r_ui::jsonc::parse(text)?;
    let children = layout["children"].as_array().ok_or("Character-select layout has no widgets")?;
    (1..=5).map(|act| {
        let message = format!("CharacterSelect:SelectAct:Act{act}");
        let find = |kind: &str| children.iter().find(|w| w["type"] == kind && w["fields"]["activateOnMessage"] == message)
            .map(|w| &w["fields"]).ok_or_else(|| format!("Character-select Act {act} lacks its {kind}"));
        let camera = find("Camera3DWidget")?;
        let player = find("PlayerMoverWidget")?;
        let angle = |fields: &Value, key: &str| number(&fields[key]).map(f32::to_radians);
        Ok(Viewpoint {
            near: SOURCE_NEAR_HD,
            eye: vec3(&camera["position"])?, yaw: angle(camera, "yawDegrees")?, pitch: angle(camera, "pitchDegrees")?,
            fov: angle(camera, "fovDegrees")?, player: vec3(&player["position"])?, player_yaw: angle(player, "yawDegrees")?,
            scene_bounds: bounds(camera, "frustumBoundsMin", "frustumBoundsMax")?,
            player_bounds: bounds(camera, "playerBoundsMin", "playerBoundsMax")?,
            profile: string(camera, "visDataPath")?.into(), ibl: string(camera, "iblDataPath")?.into(),
        })
    }).collect()
}

fn bounds(value: &Value, a: &str, b: &str) -> Result<[Vec3; 2], String> {
    let a = Vec3::from_array(vec3(&value[a])?);
    let b = Vec3::from_array(vec3(&value[b])?);
    Ok([a.min(b), a.max(b)])
}

#[derive(Clone)]
pub(super) struct Light {
    pub entity: String,
    pub placement: Mat4,
    pub fields: Value,
}

pub(super) struct SceneSource {
    pub act: u8,
    pub viewpoint: Viewpoint,
    pub biome: String,
    pub key: WindowKey,
    pub scene: AssembledPiece,
    pub points: Vec<Light>,
    pub spots: Vec<Light>,
    pub effects: Vec<Light>,
}

impl SceneSource {
    pub fn load(root: &Path, act: u8) -> Result<Self, String> {
        let cameras = viewpoints(root)?;
        let viewpoint = cameras.get(usize::from(act).wrapping_sub(1)).ok_or("Invalid character-select act")?.clone();
        let preset = definition(root, PRESET)?;
        let biome = string(&preset, "biomeFilename")?.to_owned();
        // Actor coordinates are independent of the streaming owner. The
        // preset's shared TerrainMaterial base is around the origin. Act V
        // also has a visible source TerrainMaterial surface on the near slope.
        let key = if act == 5 { WindowKey { x: -16, z: -128 } } else { WindowKey { x: 0, z: 0 } };
        let offset = [key.x * 10, 0, key.z * 10];
        let owner = json!({"entity": "character-select window origin", "transform": {
            "position": {"x": -offset[0], "y": 0, "z": -offset[2]},
            "orientation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}
        }});
        let mut scene = Collection { root, act, offset, placements: vec![], points: vec![], spots: vec![], effects: vec![] };
        for entity in preset["entities"].as_array().ok_or("Character-select preset has no entities")? {
            let transform = component(entity, "TransformDefinitionComponent").ok_or("Preset entity has no transform")?;
            let z = number(&transform["position"]["z"])?;
            let name = string(entity, "name")?;
            // The only origin-centered models have positions baked into their
            // vertices. The TerrainMaterial mesh spans the shared preset.
            let group = if component(entity, "TerrainDefinitionComponent").is_some() { act }
                else if name == "terrain_act1_path01_01" { 1 }
                else if name == "act5_frontend_terrain_02" { 5 }
                else { 1 + cameras.iter().enumerate().min_by(|(_, a), (_, b)| {
                    (a.eye[2] - z).abs().total_cmp(&(b.eye[2] - z).abs())
                }).unwrap().0 as u8 };
            if group == act {
                scene.visit(entity, Mat4::IDENTITY, &mut vec![owner.clone()], 0)?;
            }
        }
        let placements = scene.placements.len();
        let payload = AssembledPiece::from_json(&json!({"placements": scene.placements}))?;
        println!("906 Cinematic Act {act}: {placements} source model placements, {} points, {} spots, {} authored VFX; {:?}",
            scene.points.len(), scene.spots.len(), scene.effects.len(), viewpoint.player);
        Ok(Self { act, viewpoint, biome, key, scene: payload, points: scene.points, spots: scene.spots, effects: scene.effects })
    }
}

fn component<'a>(entity: &'a Value, name: &str) -> Option<&'a Value> {
    entity["components"].as_array()?.iter().find(|c| c["type"] == name)
}

struct Collection<'a> {
    root: &'a Path,
    act: u8,
    offset: [i64; 3],
    placements: Vec<Value>,
    points: Vec<Light>,
    spots: Vec<Light>,
    effects: Vec<Light>,
}

impl Collection<'_> {
    fn visit(&mut self, entity: &Value, parent: Mat4, chain: &mut Vec<Value>, depth: usize) -> Result<(), String> {
        if depth > 8 { return Err("Character-select prefab chain exceeds eight levels".into()); }
        let name = string(entity, "name")?;
        let t = component(entity, "TransformDefinitionComponent").ok_or_else(|| format!("{name}: no source transform"))?;
        let rows = d2r_map::generation::stamps::transform_matrix(t).map_err(|e| e.to_string())?;
        let world = parent * Mat4::from_cols_array_2d(&rows);
        chain.push(json!({"entity": name, "transform": t}));
        if let Some(model) = component(entity, "ModelDefinitionComponent") {
            let logical = string(model, "filename")?.to_ascii_lowercase();
            let stem = logical.strip_suffix(".model").ok_or_else(|| format!("Invalid character-select model: {logical}"))?;
            // Use LOD1 for the fixed Act II camera's paving and entrance, including both arch groups.
            let lod = u8::from(self.act == 2 && matches!(stem, ACT2_PAVING | ACT2_ENTRANCE));
            let selected = if lod == 0 && !logical.ends_with("/ui_skybox/act4_sky.model") { d2r_map::model_detail::selected(&logical) } else { None };
            let resolved = selected.unwrap_or_else(|| format!("{stem}_lod{lod}.model"));
            self.placements.push(json!({"resolvedModel": resolved, "model": model,
                "offsetWorld": self.offset, "transformChain": chain, "components": entity["components"]}));
        }
        for (component_type, output) in [
            ("PointLightDefinitionComponent", &mut self.points),
            ("SpotLightDefinitionComponent", &mut self.spots),
            ("VfxDefinitionComponent", &mut self.effects),
        ] {
            if let Some(fields) = component(entity, component_type) {
                output.push(Light { entity: name.into(), placement: world, fields: fields.clone() });
            }
        }
        if let Some(prefab) = component(entity, "PrefabPlacementDefinitionComponent") {
            let filename = string(prefab, "prefab")?;
            let source = definition(self.root, filename)?;
            if let Some(children) = source["entities"].as_array() {
                for child in children { self.visit(child, world, chain, depth + 1)?; }
            } else {
                self.visit(&source, world, chain, depth + 1)?;
            }
        }
        chain.pop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_map::generation::model_import::{import_model, MapBinding};

    #[test]
    #[ignore = "uses installed character-select meshes and materials"]
    fn cinematic_act2_uses_captured_paving_and_arch_lod() {
        let _ = gamefiles::init_from_env().unwrap().unwrap();
        let root = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let scene = SceneSource::load(&root, 2).unwrap();
        for placement in &scene.scene.placements {
            let logical = placement.row.model["filename"].as_str().unwrap().to_ascii_lowercase();
            let stem = logical.strip_suffix(".model").unwrap();
            let lod = if matches!(stem, ACT2_PAVING | ACT2_ENTRANCE) { 1 } else { 0 };
            assert_eq!(&*placement.row.resolved_model, format!("{stem}_lod{lod}.model"));
        }

        for (stem, sections) in [
            (ACT2_PAVING, &[("cobblestone_4k", 0, 22682)][..]),
            (ACT2_ENTRANCE, &[("entrance_arch01", 4445, 3617), ("entrance_arch02", 8062, 4374)][..]),
        ] {
            let original = format!("{stem}_lod0.model");
            let captured = format!("{stem}_lod1.model");
            let lod0 = import_model(&original, &read(&root, &original).unwrap()).unwrap();
            let lod1 = import_model(&captured, &read(&root, &captured).unwrap()).unwrap();
            assert!(scene.scene.placements.iter().any(|p| &*p.row.resolved_model == captured));
            for &(name, first_triangle, triangles) in sections {
                let part = lod1.parts.iter().find(|p| lod1.materials[p.material_row.unwrap()].material.as_deref() == Some(name)).unwrap();
                assert_eq!((part.group.1, part.group.2), (first_triangle, triangles));
                let material = &lod1.materials[part.material_row.unwrap()];
                let previous = lod0.materials.iter().find(|m| m.material.as_deref() == Some(name)).unwrap();
                assert_eq!(material.technique.as_deref(), Some("StandardMaterial"));
                assert_eq!(material.scalar_block, previous.scalar_block);
                assert_eq!(material.maps, previous.maps);
                for usage in ["AlbedoTexture", "NormalTexture", "ORMTexture"] {
                    let MapBinding::File(path) = material.map_binding(usage) else {
                        panic!("{name} has no installed {usage}");
                    };
                    assert!(!read(&root, path).unwrap().is_empty());
                }
            }
        }
    }
}
