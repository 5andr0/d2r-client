//! Installed hair materials and normal preview admission, including source layer masks.

use std::{collections::{BTreeMap, BTreeSet}, fs::File, io::{BufWriter, Write}, path::PathBuf};

use d2r_assets::{actor::diagnostic_lod_path, gamefiles::GameFiles, gr2::{Node, Reader}, model::read_model};
use d2r_render::map_hair::HAIR_TECHNIQUE;
use serde_json::{Value, json};

use super::{equipped_weapon, load_preview_actor, source};

struct Group {
    mesh: String,
    layer: u32,
    first: u32,
    count: u32,
    technique: Option<String>,
    maps: d2r_assets::model::TextureMaps,
}

fn source_technique(r: &mut Reader, mesh: Node, material: u32) -> d2r_assets::Result<Option<String>> {
    let field = r.find(mesh, "MaterialBindings")?;
    let bindings = r.array(field)?;
    let node = *bindings.get(material as usize).ok_or_else(|| d2r_assets::Error("original material index is absent".into()))?;
    let field = r.find(node, "Material")?;
    let material = r.object(field)?;
    if !material.data.valid() || !material.type_ref.valid() || !r.has(material, "ExtendedData")? {
        return Ok(None);
    }
    let field = r.find(material, "ExtendedData")?;
    let extension = r.object(field)?;
    if !extension.data.valid() || !extension.type_ref.valid() || !r.has(extension, "technique")? {
        return Ok(None);
    }
    let field = r.find(extension, "technique")?;
    if field.member.kind == 8 { r.string(field).map(Some) } else { Ok(None) }
}

fn hair_named(mesh: &str) -> bool {
    mesh.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).any(|word| {
        ["hair", "beard", "brow", "lash", "fur", "mane", "moustache", "mustache"].into_iter()
            .any(|name| word.starts_with(name) || word.ends_with(name) && !word.ends_with("chair"))
    })
}

fn groups(game: &GameFiles, path: &str) -> d2r_assets::Result<Vec<Group>> {
    let bytes = game.read(path)?;
    let mut r = Reader::new(&bytes)?;
    let model = read_model(&mut r)?;
    let field = r.find(r.root(), "Meshes")?;
    let nodes = r.array(field)?;
    assert_eq!(nodes.len(), model.meshes.len(), "{path}");
    let mut result = Vec::new();
    for (mesh, node) in model.meshes.into_iter().zip(nodes) {
        let named = hair_named(&mesh.name);
        for group in mesh.groups {
            let technique = source_technique(&mut r, node, group.material)?;
            if !named && technique.as_deref() != Some(HAIR_TECHNIQUE) { continue; }
            result.push(Group { mesh: mesh.name.clone(), layer: mesh.render_layer, first: group.first_index,
                count: group.index_count, technique, maps: group.texture_maps });
        }
    }
    Ok(result)
}

fn declared_models(entity: &[u8]) -> BTreeSet<(String, u32)> {
    let def: Value = serde_json::from_slice(entity).expect("resolved source entity");
    def["entities"].as_array().into_iter().flatten()
        .flat_map(|e| e["components"].as_array().into_iter().flatten())
        .filter(|c| c["type"] == "ModelDefinitionComponent")
        .filter_map(|c| {
            let path = diagnostic_lod_path(c["filename"].as_str()?, 0).ok()?;
            let visible = c["visibleLayers"].as_f64()? as u32;
            Some((path, visible))
        })
        .collect()
}

#[test]
#[ignore = "reads installed model/material data and loads the normal hair previews"]
fn bestiary_installed_hair_catalogue() {
    let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").expect("repository root"));
    let output = PathBuf::from(std::env::var_os("D2R_BESTIARY_HAIR_CENSUS_OUT").expect("audit JSONL output"));
    let game = d2r_assets::gamefiles::require();
    let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
    let catalogue = d2r_ui::bestiary::load_catalogue(&read, None).expect("load selectable catalogue");
    let tables = &catalogue.tables;
    let mut batches: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for entry in &catalogue.entries {
        let id = tables.monstats.get(entry.row, "Id");
        let ex = tables.monstats.get(entry.row, "MonStatsEx");
        let row = tables.monstats2.find("Id", if ex.is_empty() { id } else { ex });
        let weapon = tables.components(row).into_iter().filter(|c| matches!(c.slot, "RH" | "LH" | "SH"))
            .find_map(|c| c.choices.into_iter().next().map(|(code, _)| (c.slot.to_owned(), code)));
        let dir = tables.hd_dirs.get(&id.to_ascii_lowercase()).cloned();
        batches.entry((dir, equipped_weapon(weapon))).or_default()
            .push(json!({"id": entry.id, "monstats": id, "name": entry.label(), "npc_table_flag": entry.npc}));
    }
    let mut writer = BufWriter::new(File::create(output).expect("create hair catalogue JSONL"));
    let mut write = |row: Value| {
        serde_json::to_writer(&mut writer, &row).unwrap();
        writeln!(writer).unwrap();
        writer.flush().unwrap();
    };
    write(json!({"record": "manifest", "game_build": catalogue.build, "entries": catalogue.entries.len(),
        "scope": "default preview source, declared body alternatives at LOD0, CPU admission of hair candidates",
        "program_profile": "hair CPU fixture, 1024 compute invocations"}));
    let mut cache = BTreeMap::new();
    let mut expected_controls = BTreeSet::from(["andariel", "rogue1", "zealot1", "zombie1"]);
    let limits = wgpu::Limits {
        max_compute_workgroup_storage_size: 32768,
        max_compute_invocations_per_workgroup: 1024,
        max_compute_workgroup_size_x: 1024,
        max_compute_workgroup_size_y: 1024,
        max_compute_workgroup_size_z: 64,
        ..wgpu::Limits::default()
    };
    for ((dir, weapon), aliases) in batches {
        let Some(dir) = dir else {
            write(json!({"aliases": aliases, "status": "no_hd_mapping"}));
            continue;
        };
        let source = match source(&dir, weapon.as_ref(), &read) {
            Ok(source) => source,
            Err(error) => {
                write(json!({"hd_dir": dir, "aliases": aliases, "status": "source_unavailable", "detail": error.to_string()}));
                continue;
            }
        };
        let selected: BTreeSet<_> = source.definition.models.iter().filter_map(|m| {
            Some((diagnostic_lod_path(&m.logical_filename, 0).ok()?, m.visible_layers))
        }).collect();
        let mut found = Vec::new();
        let mut unavailable = Vec::new();
        let mut selected_candidate = false;
        let mut selected_hair = false;
        for (path, layers) in selected.union(&declared_models(&source.entity)) {
            let chosen = selected.contains(&(path.clone(), *layers));
            let model = cache.entry(path.clone()).or_insert_with(|| groups(game, path).map_err(|error| error.to_string()));
            match model {
                Ok(groups) => for g in groups {
                    let visible = layers & g.layer != 0;
                    selected_candidate |= chosen && visible;
                    selected_hair |= chosen && visible && g.technique.as_deref() == Some(HAIR_TECHNIQUE);
                    found.push(json!({"model": path, "mesh": g.mesh, "first": g.first, "indices": g.count,
                        "technique": g.technique, "maps": g.maps, "selected": chosen, "visible": visible,
                        "mesh_layer": g.layer, "visible_layers": layers}));
                },
                Err(error) => unavailable.push(json!({"model": path, "selected": chosen, "detail": error})),
            }
        }
        if selected_hair { expected_controls.remove(dir.as_str()); }
        let preview = selected_candidate.then(|| match load_preview_actor(&root, &dir, weapon.clone(), None, &limits) {
            Ok(unit) => json!({"status": "loaded", "programs_ready": unit.hair_programs.is_some(),
                "groups": unit.set.hair.iter().flat_map(|mesh| mesh.groups.iter().map(|g| {
                    json!({"mesh": mesh.name, "first": g.first_index, "indices": g.index_count, "maps": g.maps,
                        "reflectance": g.material.reflectance, "material_values": g.material.values})
                })).collect::<Vec<_>>(), "withheld": unit.set.withheld}),
            Err(error) => json!({"status": "load_failure", "detail": error}),
        });
        if dir == "zombie1" {
            assert_eq!(source.variant, "lit,special3=bld");
            assert!(preview.as_ref().is_some_and(|value| value["groups"].as_array().is_some_and(|groups| {
                groups.iter().any(|g| g["mesh"] == "short_hair1Shape")
            })), "{preview:?}");
        }
        write(json!({"hd_dir": dir, "entity": source.entity_path, "variant": source.variant, "aliases": aliases,
            "weapon": weapon, "source_groups": found, "unavailable_models": unavailable, "preview": preview}));
    }
    write(json!({"record": "complete", "models_inspected": cache.len()}));
    assert!(expected_controls.is_empty(), "missing baseline hair materials: {expected_controls:?}");
}
