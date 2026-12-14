//! Installed-data audit of the Bestiary catalogue and its default preview requests.
use super::{BlockPreview, SourceIssue, compound_clips, equipped_weapon, load_preview_actor, npc_animation_class, source};
use serde_json::{Value, json};
use d2r_render::weaponcast::WeaponClass;
use std::{collections::BTreeMap, fs::File, io::{BufWriter, Write}, path::PathBuf};

#[test]
#[ignore = "poses the original shared animation rigs through the Bestiary loader"]
fn bestiary_npc_shared_animation() {
    let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").expect("repository root"));
    d2r_assets::gamefiles::require();
    for (dir, weapon, bindings) in [
        ("roguehire", ("LH", "sbw"), [("neutral", "neutral001"), ("walk", "walk001"), ("attack1", "attack3")]),
        ("act5barb3", ("RH", "axe"), [("neutral", "neutral001"), ("walk", "walk001"), ("attack1", "attack3")]),
        ("act5barb3", ("RH", "bsd"), [("neutral", "neutral002"), ("walk", "walk002"), ("attack1", "attack5")]),
        ("act5hire1", ("RH", "lsd"), [("neutral", "neutral001"), ("attack2", "attack4"), ("run", "run001")]),
        ("act5hire1", ("RH", "bsd"), [("neutral", "neutral002"), ("attack2", "attack7"), ("run", "run002")]),
        ("wargoatman", ("RH", "btx"), [("neutral", "neutral"), ("walk", "walk"), ("attack1", "attack1")]),
    ] {
        let weapon = Some((weapon.0.to_owned(), weapon.1.to_owned()));
        let loaded = load_preview_actor(&root, dir, weapon.clone(), None, &wgpu::Limits::default())
            .unwrap_or_else(|e| panic!("{dir} {weapon:?}: {e}"));
        for (mode, clip) in bindings {
            assert_eq!(loaded.clip_aliases.get(mode).map(String::as_str), Some(clip), "{dir} {weapon:?} {mode}");
            assert!(loaded.clouds.contains_key(clip), "{dir} {weapon:?} {mode}: {:?}", loaded.clip_failures);
            let duration = loaded.set.duration(clip).unwrap();
            let (start, _) = loaded.set.skin(clip, 0.).unwrap();
            let (later, _) = loaded.set.skin(clip, 0.4 * duration).unwrap();
            assert_ne!(start, later, "{dir} {weapon:?} {mode} has no posed motion");
        }
    }
    let guard = load_preview_actor(&root, "act5barb2", Some(("RH".into(), "bsd".into())), None, &wgpu::Limits::default()).unwrap();
    for clip in ["Fidget01", "Fidget02", "Fidget03", "additive_look_left_right", "attack3", "death", "dead"] {
        assert!(guard.clouds.contains_key(clip), "{clip}: {:?}", guard.clip_failures);
    }
    let anya = load_preview_actor(&root, "drehyaiced", None, None, &wgpu::Limits::default()).unwrap();
    assert_eq!(anya.clip_aliases.get("walk").map(String::as_str), Some("walk001"));
    let (start, _) = anya.set.skin("walk001", 0.).unwrap();
    let (later, _) = anya.set.skin("walk001", anya.set.duration("walk001").unwrap() * 0.4).unwrap();
    assert_ne!(start, later);
}

#[test]
#[ignore = "loads installed weapon component choices and socket mounts"]
fn bestiary_source_weapon_choices() {
    let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").expect("repository root"));
    let game = d2r_assets::gamefiles::require();
    let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
    let source = source("zealot1", None, &read).unwrap_or_else(|e| panic!("{e}"));
    let limits = wgpu::Limits::default();
    for code in ["btx", "hal", "pax", "scy"] {
        let choice = ("S1".to_owned(), code.to_owned());
        assert!(source.source_weapons.contains(&choice), "source weapon {code}");
        let loaded = load_preview_actor(&root, "zealot1", Some(choice.clone()), None, &limits)
            .unwrap_or_else(|e| panic!("weapon {code}: {e}"));
        assert_eq!(loaded.selected_weapon, Some(choice));
        assert!(loaded.weapon.is_some() && loaded.clouds.contains_key("attack1"), "{code}: {}", loaded.note);
    }
    let empty = load_preview_actor(&root, "overseer1", Some(("LH".into(), "lit".into())), None, &limits)
        .unwrap_or_else(|e| panic!("Overseer from source: {e}"));
    assert!(empty.weapon.is_none() && empty.note.is_empty(), "{}", empty.note);
    assert!(equipped_weapon(Some(("RH".into(), "nil".into()))).is_none());
    for (dir, code, rest) in [
        ("sk_archer1", "sbw", false),
        ("cr_archer1", "lbw", false),
        ("pantherwoman1", "whp", true),
        ("rogue1", "sbw", false),
        ("slinger5", "gpl", true),
        ("slinger5", "opl", true),
        ("doomknight1", "flc", false),
        ("doomknight2", "flc", false),
    ] {
        let loaded = load_preview_actor(&root, dir, Some(("LH".into(), code.into())), None, &limits)
            .unwrap_or_else(|e| panic!("{dir} left weapon: {e}"));
        let weapon = loaded.weapon.unwrap_or_else(|| panic!("{dir} {code}: {}", loaded.note));
        assert_eq!(weapon.source_rest_pose, rest, "{dir} {code}: {}", loaded.note);
        // Hand bows play the item state machine their owner declares, under its BaseW class.
        let bow_class = match dir {
            "sk_archer1" | "cr_archer1" => Some(WeaponClass::Bow),
            "rogue1" => Some(WeaponClass::Hth),
            _ => None,
        };
        assert_eq!(weapon.animation.as_ref().map(|bow| bow.class), bow_class, "{dir} {code}: {}", loaded.note);
        println!("{dir} {code}: mounted, source rest pose {rest}, bow class {bow_class:?}");
    }
    // The corrupt rogue archers' first pick is RH "lit": a bare hand with no HD attachment. Their
    // equipped bow is the LHv default "lbb", mounted exactly as the explicit LH pick (and the
    // skeleton archer's LH bow control) without changing the request key.
    let control = load_preview_actor(&root, "sk_archer1", Some(("LH".into(), "sbw".into())), None, &limits).unwrap();
    let control = control.weapon.expect("skeleton archer bow control");
    let explicit = load_preview_actor(&root, "cr_archer1", Some(("LH".into(), "lbb".into())), None, &limits).unwrap();
    let explicit = explicit.weapon.expect("explicit corrupt rogue long battle bow");
    let bare = load_preview_actor(&root, "cr_archer1", Some(("RH".into(), "lit".into())), None, &limits).unwrap();
    assert_eq!(bare.selected_weapon, Some(("RH".into(), "lit".into())));
    // ...and reports the mounted left-hand choice for the Bestiary weapon picker (ui).
    assert_eq!(bare.mounted_weapon, Some(("LH".into(), "lbb".into())));
    assert!(bare.note.is_empty(), "{}", bare.note);
    let bow = bare.weapon.expect("corrupt rogue default bow");
    assert_eq!((bow.socket, bow.model_count, bow.local, bow.source_rest_pose),
        (explicit.socket, explicit.model_count, explicit.local, explicit.source_rest_pose));
    assert_eq!(bow.source_rest_pose, control.source_rest_pose);
    // Both play the long battle bow's corrupt rogue state machine under class bow, as the control.
    let classes = [&bow, &explicit, &control].map(|w| w.animation.as_ref().map(|a| a.class));
    assert_eq!(classes, [Some(WeaponClass::Bow); 3]);
}

/// bestiaryreuse BE6: the monstats2 default shield draws beside the default weapon outside Block
/// (Iron Wolf act3hire RH lsd + SH buc, bound to `act3hire_shield`), Block keeps its own shield, and a unit
/// whose first SHv code is the authored nil (skeleton1) gains nothing.
#[test]
#[ignore = "mounts installed hireling and monster equipment through the Bestiary loader"]
fn bestiary_default_shield_beside_weapon() {
    let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").expect("repository root"));
    d2r_assets::gamefiles::require();
    let limits = wgpu::Limits::default();
    let shield_extra = |loaded: &super::Loaded| loaded.extras.iter().find(|(part, _, _)| part == "shield").map(|(_, code, _)| code.clone());
    for (dir, weapon, code) in [("act3hire", ("RH", "lsd"), "buc"), ("pantherwoman1", ("LH", "whp"), "buc"),
        ("slinger1", ("LH", "jav"), "buc"), ("minion1", ("RH", "lit"), "med")]
    {
        let weapon = Some((weapon.0.to_owned(), weapon.1.to_owned()));
        let loaded = load_preview_actor(&root, dir, weapon.clone(), None, &limits).unwrap_or_else(|e| panic!("{dir}: {e}"));
        assert!(loaded.weapon.is_some(), "{dir} weapon: {}", loaded.note);
        assert_eq!(shield_extra(&loaded).as_deref(), Some(code), "{dir} default shield: {}", loaded.note);
        assert!(loaded.shield.is_none(), "{dir}: no Block request, no Block shield");
        let block = BlockPreview { candidates: vec![code.to_owned()], preferred: None };
        let blocking = load_preview_actor(&root, dir, weapon, Some(&block), &limits).unwrap_or_else(|e| panic!("{dir} Block: {e}"));
        assert_eq!(shield_extra(&blocking), None, "{dir}: Block draws its own shield only");
        assert_eq!(blocking.shield.as_ref().map(|(c, _)| c.as_str()), Some(code), "{dir} Block shield: {}", blocking.note);
        println!("{dir}: default shield {code} drawn beside {:?}", loaded.mounted_weapon);
    }
    let skeleton = load_preview_actor(&root, "skeleton1", None, None, &limits).unwrap();
    assert_eq!(shield_extra(&skeleton), None, "skeleton1 SHv starts with nil");
}

#[test]
#[ignore = "loads installed monsters through the real preview loader"]
fn bestiary_default_other_hand_beside_weapon() {
    let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").expect("repository root"));
    d2r_assets::gamefiles::require();
    let limits = wgpu::Limits::default();
    let extra = |loaded: &super::Loaded, part: &str| loaded.extras.iter().find(|(p, _, _)| p == part).map(|(_, code, _)| code.clone());
    // monstats2 RH and LH both enabled, both first codes drawable: the second hand joins the picker weapon.
    for (dir, weapon, other, code) in [("act5barb1", ("RH", "axe"), "lhand", "axe"), ("act5barb3", ("LH", "axe"), "rhand", "axe"),
        ("act5hire1", ("RH", "lsd"), "lhand", "lsd"), ("bloodlord1", ("RH", "axe"), "lhand", "axe")]
    {
        let weapon = Some((weapon.0.to_owned(), weapon.1.to_owned()));
        let loaded = load_preview_actor(&root, dir, weapon, None, &limits).unwrap_or_else(|e| panic!("{dir}: {e}"));
        assert!(loaded.weapon.is_some(), "{dir} weapon: {}", loaded.note);
        assert_eq!(extra(&loaded, other).as_deref(), Some(code), "{dir} default {other}: {}", loaded.note);
        println!("{dir}: default {other} {code} drawn beside {:?}", loaded.mounted_weapon);
    }
    // monstats2 HD default helm: the head entity's model is empty, the helm is its attachment item.
    for (dir, code) in [("act5barb1", "fhm"), ("act5hire1", "fhm"), ("colbarbthrow", "lit"), ("colbarbfrenzy", "lit")] {
        let loaded = load_preview_actor(&root, dir, None, None, &limits).unwrap_or_else(|e| panic!("{dir}: {e}"));
        assert_eq!(extra(&loaded, "head").as_deref(), Some(code), "{dir} default helm: {}", loaded.note);
        println!("{dir}: default helm {code} drawn");
    }
    // cr_archer1 RH lit has no attachment item: the bow alone, no second hand.
    let archer = load_preview_actor(&root, "cr_archer1", Some(("LH".to_owned(), "lbb".to_owned())), None, &limits).unwrap();
    assert_eq!(extra(&archer, "rhand"), None, "cr_archer1 RH lit draws nothing");
}

#[test]
#[ignore = "enumerates the installed game through the real preview loader"]
fn bestiary_preview_roster() {
    let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").expect("repository root"));
    let output = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_OUT").expect("audit JSONL output"));
    let game = d2r_assets::gamefiles::require();
    let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
    let catalogue = d2r_ui::bestiary::load_catalogue(&read, None).expect("load selectable catalogue");
    let tables = &catalogue.tables;
    let npcs_only = std::env::var_os("D2R_BESTIARY_CENSUS_NPCS_ONLY").is_some();
    let mut batches: BTreeMap<(String, Option<(String, String)>), Vec<Value>> = BTreeMap::new();
    let mut entries_without_model = Vec::new();
    let mut entry_count = 0;
    for entry in catalogue.entries.iter().filter(|e| !npcs_only || e.npc) {
        entry_count += 1;
        let id = tables.monstats.get(entry.row, "Id");
        let ex = tables.monstats.get(entry.row, "MonStatsEx");
        let row2 = tables.monstats2.find("Id", if ex.is_empty() { id } else { ex });
        let modes: Vec<_> = tables.modes(row2).iter().map(|m| json!({"mode": m.token, "clip": m.clip})).collect();
        let appearance = json!({"id": entry.id, "name": entry.label(), "monstats": id, "kind": format!("{:?}", entry.kind), "enabled": entry.enabled,
            "npc_table_flag": entry.npc, "shown_in_npc_filter": entry.npc && entry.name.is_some(), "modes": modes});
        if let Some(dir) = tables.hd_dirs.get(&id.to_ascii_lowercase()) {
            // The page's first selectable weapon pick, in its RH/LH/SH component order.
            let weapon = tables.components(row2).into_iter().filter(|c| matches!(c.slot, "RH" | "LH" | "SH"))
                .find_map(|c| c.choices.into_iter().next().map(|(code, _)| (c.slot.to_owned(), code)));
            batches.entry((dir.clone(), equipped_weapon(weapon))).or_default().push(appearance);
        } else {
            entries_without_model.push(appearance);
        }
    }

    let mut out = BufWriter::new(File::create(output).expect("create audit JSONL"));
    let mut write = |row: Value| {
        serde_json::to_writer(&mut out, &row).unwrap();
        writeln!(out).unwrap();
        out.flush().unwrap();
    };
    write(json!({"record": "manifest", "schema": 2, "game_build": catalogue.build,
        "entries": entry_count, "preview_keys": batches.len(), "npc_entries_only": npcs_only,
        "scope": "default-selected weapon, all source clips, CPU preview load and pose only"}));
    for entry in entries_without_model {
        write(json!({"record": "entry", "status": "no_hd_mapping", "stage": "catalogue", "render_checked": false, "entry": entry}));
    }

    let mut batches: Vec<_> = batches.into_iter().collect();
    // Put reported regressions and the changed presentation paths first.
    batches.sort_by_key(|((dir, _), _)| match dir.as_str() {
        "diablo" | "zealot1" | "catapultspotter1" | "evilhut" | "willowisp1" | "izualghost" => 0,
        _ => 1,
    });
    let limits = wgpu::Limits::default();
    for ((dir, weapon), entries) in batches {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_preview_actor(&root, &dir, weapon.clone(), None, &limits)));
        let report = match result {
            Ok(Ok(loaded)) => {
                let mut posed: Vec<_> = loaded.clouds.keys().collect();
                posed.sort_unstable();
                let status = if loaded.effects.is_some() && loaded.set.mesh_count() == 0 { "effect_cpu_checked" } else if loaded.rest_pose { "static_pose_checked" } else { "cpu_pose_checked" };
                json!({"status": status, "posed_clips": posed,
                    "entity_path": loaded.entity_path, "animation_archive": loaded.animation_path,
                    "clip_aliases": loaded.clip_aliases, "clip_load_or_pose_failures": loaded.clip_failures,
                    "selected_weapon": loaded.selected_weapon, "weapon_loaded": loaded.weapon.is_some(),
                    "weapon_source_rest_pose": loaded.weapon.as_ref().is_some_and(|w| w.source_rest_pose),
                    "weapon_animated": loaded.weapon.as_ref().is_some_and(|w| w.animation.is_some()),
                    "embedded_rigid_bones": loaded.set.embedded_rigid_bones().collect::<Vec<_>>(),
                    "attachment_failure": (!loaded.note.is_empty()).then_some(&loaded.note), "withheld_materials": loaded.set.withheld,
                    "effects": loaded.effects.as_ref().map(|fx| fx.names().collect::<Vec<_>>())})
            }
            Ok(Err(error)) => {
                let input = source(&dir, weapon.as_ref(), &read);
                let decode = input.as_ref().ok().map(|input| -> Result<_, String> {
                    let entity = input.entity_path.clone();
                    if let Some((state_file, state)) = &input.compound {
                        let (posed, _, failed) = compound_clips(state, npc_animation_class(&dir, weapon.as_ref()), &read);
                        let count = posed.len() + failed.len();
                        let failures = failed.into_iter().map(|(clip, cause)| json!({"clip": clip, "cause": cause})).collect();
                        return Ok((entity, Some(state_file.clone()), count, failures));
                    }
                    let Some((archive, animation)) = &input.archive else { return Ok((entity, None, 0, vec![])) };
                    let mut reader = d2r_assets::gr2::Reader::new(animation).map_err(|e| e.to_string())?;
                    let names = d2r_animation::decode::animation_names(&mut reader).map_err(|e| e.to_string())?;
                    let failed: Vec<_> = names.iter().filter_map(|clip| d2r_animation::decode::read_animation(&mut reader, clip).err().map(|e| json!({"clip": clip, "cause": e.to_string()}))).collect();
                    Ok((entity, Some(archive.clone()), names.len(), failed))
                });
                match (input, decode) {
                    (Err(SourceIssue::Invisible(entity)), _) => json!({"status": "intentionally_invisible", "stage": "source_presentation", "cause": error, "entity_path": entity}),
                    (Err(SourceIssue::EffectsOnly { entity_path, effects }), _) => json!({"status": "effects_preview_pending", "stage": "source_presentation", "cause": error, "entity_path": entity_path, "effects": effects}),
                    (Err(SourceIssue::MissingBody { entity_path, skeleton, models, archives }), _) => json!({"status": "load_failure", "stage": "installed_body_dependencies", "cause": error, "entity_path": entity_path,
                        "missing_skeleton": skeleton, "missing_models": models, "missing_archives": archives}),
                    (Err(SourceIssue::Unavailable(source_error)), _) => json!({"status": "load_failure", "stage": if source_error.starts_with("unit definition") {"unit_definition"} else {"animation_bundle"}, "cause": error, "source_probe": source_error}),
                    (Ok(input), _) if !input.effects.is_empty() => json!({"status": "effects_preview_pending", "stage": "effect_preparation_or_pose", "cause": error, "entity_path": input.entity_path, "effects": input.effects}),
                    (Ok(_), Some(Ok((entity, archive, total, failed)))) if !failed.is_empty() => json!({"status": "load_failure", "stage": "animation_decode", "cause": error, "entity_path": entity, "animation_archive": archive, "total_clips": total, "failed_clips": failed}),
                    (Ok(_), Some(Ok((entity, archive, total, _)))) => json!({"status": "load_failure", "stage": if archive.is_some() { "model_or_pose_setup" } else { "static_geometry" }, "cause": error, "entity_path": entity, "animation_archive": archive, "total_clips": total}),
                    (Ok(_), Some(Err(source_error))) => json!({"status": "load_failure", "stage": "animation_bundle", "cause": error, "source_probe": source_error}),
                    (Ok(_), None) => unreachable!(),
                }
            }
            Err(panic) => json!({"status": "load_failure", "stage": "preview_panic", "cause": panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&str>().copied()).unwrap_or("non-string panic")}),
        };
        for entry in entries {
            let missing_modes = report["posed_clips"].as_array().map(|posed| {
                entry["modes"].as_array().unwrap().iter().filter(|mode| {
                    let src = mode["clip"].as_str().unwrap();
                    let actual = report["clip_aliases"].get(src).unwrap_or(&mode["clip"]);
                    !posed.contains(actual)
                }).cloned().collect::<Vec<_>>()
            });
            write(json!({"record": "entry", "entry": entry, "hd_dir": dir, "weapon": weapon, "preview": report,
                "clip_only_failures": missing_modes, "render_checked": false}));
        }
    }
    write(json!({"record": "complete", "entries": entry_count}));
}

#[test]
#[ignore = "loads installed object effects and original hidden mesh contexts"]
fn bestiary_effect_only_actors() {
    let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").expect("repository root"));
    let game = d2r_assets::gamefiles::require();
    let read = |p: &str| game.read(p).map_err(|e| e.to_string());
    for (dir, expected) in [("willowisp1", 2), ("izualghost", 6)] {
        let unit = load_preview_actor(&root, dir, None, None, &wgpu::Limits::default()).unwrap_or_else(|e| panic!("{dir}: {e}"));
        assert_eq!(unit.set.mesh_count(), 0, "{dir} ordinary body");
        assert!(!unit.rest_pose && !unit.clouds.is_empty(), "{dir} posed effect context");
        let effects = unit.effects.as_ref().unwrap();
        assert_eq!(effects.names().count(), expected, "{dir} original effects");
        if dir == "izualghost" {
            assert_eq!(effects.posed_meshes("_topWings_objFX.particles"), [
                "wings_03_meshShape", "wings_02_meshShape", "wings_01_meshShape",
            ]);
            assert_eq!(effects.posed_meshes("_topWingsShell_objFX.particles"), [
                "wings_03_vfx_mesh_newShape", "wings_02_vfx_mesh_newShape", "wings_01_vfx_mesh_newShape",
            ]);
            assert_eq!(effects.posed_meshes("_bottomWingsShell_objFX.particles"), [
                "wings_07_vfx_mesh_newShape", "wings_06_vfx_mesh_newShape",
                "wings_05_vfx_mesh_newShape", "wings_04_vfx_mesh_newShape",
            ]);
            assert_eq!(effects.fresnel_flags("_topWingsShell_objFX.particles"), [[1; 3]; 3]);
            assert_eq!(effects.fresnel_flags("_bottomWingsShell_objFX.particles"), [[1; 3]; 4]);
            assert_eq!(effects.fresnel_flags("_topWings_objFX.particles"), [[0; 3]; 3]);
        }
    }
    assert!(matches!(source("catapultspotter1", None, &read), Err(SourceIssue::Invisible(_))));
    assert!(matches!(source("quillbear1", None, &read), Err(SourceIssue::MissingBody { skeleton: Some(_), .. })));
}

#[test]
#[ignore = "uses installed actor, animation, equipment, and sound sources"]
fn bestiary_shield_block_catalogue() {
    let root = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_REPO").expect("repository root"));
    let output = PathBuf::from(std::env::var_os("D2R_BESTIARY_CENSUS_OUT").expect("audit JSONL output"));
    let game = d2r_assets::gamefiles::require();
    let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
    let catalogue = d2r_ui::bestiary::load_catalogue(&read, None).unwrap();
    let tables = &catalogue.tables;
    let mut out = BufWriter::new(File::create(output).unwrap());
    let mut write = |row: Value| {
        serde_json::to_writer(&mut out, &row).unwrap();
        writeln!(out).unwrap();
        out.flush().unwrap();
    };
    let limits = wgpu::Limits::default();
    let mut resolved_rigs = BTreeMap::new();
    let mut summary: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &catalogue.entries {
        let id = tables.monstats.get(entry.row, "Id");
        let ex = tables.monstats.get(entry.row, "MonStatsEx");
        let row2 = tables.monstats2.find("Id", if ex.is_empty() { id } else { ex });
        let modes = tables.modes(row2);
        let block_mode = modes.iter().find(|mode| mode.token == "BL");
        let components = tables.components(row2);
        let candidates: Vec<_> = components.iter().filter(|c| c.slot == "SH")
            .flat_map(|c| &c.choices).filter(|(code, _)| code != "nil").map(|(code, _)| code.clone()).collect();
        let dir = tables.hd_dirs.get(&id.to_ascii_lowercase());
        let mut details = Value::Null;
        let status = match (block_mode, candidates.is_empty(), dir) {
            (None, true, _) => "neither",
            (None, false, _) => "shield_without_block",
            (Some(_), true, _) => "shieldless_block",
            (Some(_), false, None) => "no_hd_mapping",
            (Some(block_mode), false, Some(dir)) => {
                let weapon = components.iter().filter(|c| matches!(c.slot, "RH" | "LH"))
                    .find_map(|c| c.choices.first().map(|(code, _)| (c.slot.to_owned(), code.clone())));
                let key = (dir.clone(), candidates.clone(), block_mode.clip.clone());
                let (status, report) = resolved_rigs.entry(key).or_insert_with(|| {
                    let preferred = (dir == "skeleton1").then(|| "kit".to_owned());
                    let request = BlockPreview { candidates: candidates.clone(), preferred };
                    match load_preview_actor(&root, dir, equipped_weapon(weapon), Some(&request), &limits) {
                        Ok(loaded) => {
                            let actual = loaded.clip_aliases.get(&block_mode.clip).unwrap_or(&block_mode.clip);
                            let clip_ok = !loaded.rest_pose && loaded.clouds.contains_key(actual);
                            let shield = loaded.shield.as_ref().map(|(code, shield)| json!({
                                "code": code, "socket": loaded.set.bone_names()[shield.socket],
                                "mount": shield.local, "item_rest_pose": shield.source_rest_pose,
                                "model_count": shield.model_count,
                                "vertices": shield.models.raw20_vertex_streams().map(|vertices| vertices.len() / 20).sum::<usize>(),
                            }));
                            let choices: BTreeMap<_, _> = candidates.iter().map(|code| {
                                let state = if loaded.source_shields.contains(code) { "mount_resolved" }
                                    else if code == "tch" { "not_a_shield" } else { "mount_unavailable" };
                                (code, state)
                            }).collect();
                            let status = if !clip_ok { "block_clip_unavailable" } else if shield.is_none() {
                                "shield_mount_unavailable"
                            } else {
                                "resolved"
                            };
                            let timeline = format!("data/hd/character/enemy/{dir}/animation/combined.timelines");
                            let markers = read(&timeline).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                                .and_then(|tl| tl["timelines"][actual]["animationEvents"].as_array().cloned());
                            (status, json!({ "clip": actual, "shield": shield, "variants": choices, "weapon": loaded.selected_weapon,
                                "weapon_loaded": loaded.weapon.is_some(), "attachment_failure": loaded.note,
                                "clip_failure": loaded.clip_failures.get(actual), "source_timeline_events": markers }))
                        }
                        Err(e) => ("preview_load_failed", json!({ "error": e })),
                    }
                });
                details = report.clone();
                *status
            }
        };
        *summary.entry(status).or_insert(0) += 1;
        write(json!({ "record": "entry", "id": entry.id, "label": entry.label(), "monstats": id,
            "monstats2": row2.map(|row| tables.monstats2.get(row, "Id")), "hd_dir": dir, "declared_variants": candidates,
            "status": status, "resolver": details }));
    }
    #[cfg(feature = "map-audio")]
    {
        use d2r_audio::{decode, mix::Clip, tables::Bank};
        let bank = Bank::load(&read).unwrap();
        let pool = crate::audio::shield_block_pool(&bank, |path| game.contains(path));
        let mut samples = BTreeMap::new();
        for index in pool {
            let row = &bank.rows[index];
            let (path, bytes) = row.paths().into_iter().find_map(|path| read(&path).ok().map(|bytes| (path, bytes))).unwrap();
            let sha256 = decode::hash(&bytes);
            let clip = Clip::decode(&path, bytes).unwrap();
            assert!(!clip.frames.is_empty(), "{}", row.sound);
            assert!(samples.insert(sha256.clone(), row.sound.clone()).is_none(), "duplicate source clip {}", row.sound);
            write(json!({ "record": "sound", "row": row.sound, "path": path, "sha256": sha256,
                "frames": clip.frames.len(), "rate": clip.rate }));
        }
        assert!(samples.values().any(|name| name.contains("block_blade")) && samples.values().any(|name| name.contains("block_arrow")));
        println!("bestiary shield block: {} distinct source audio files decoded", samples.len());
    }
    let shield = |dir: &str, code: &str| resolved_rigs.iter().any(|((rig, _, _), (status, report))| {
        rig == dir && *status == "resolved" && report["shield"]["code"] == code
    });
    write(json!({ "record": "summary", "game_build": catalogue.build, "entries": catalogue.entries.len(),
        "resolved_preview_keys": resolved_rigs.len(), "counts": summary }));
    println!("bestiary shield block: {} preview keys, {summary:?}", resolved_rigs.len());
    assert!(shield("fallen1", "sml") || shield("fallen1", "buc"), "Fallen needs an original mount");
    assert!(shield("skeleton1", "kit"), "Burning Dead needs the explicitly selected Kite Shield");
    assert!(shield("pantherwoman1", "buc"), "the Sabre Cat rig needs its original buckler");
    assert!(summary.contains_key("shieldless_block"), "shieldless Block is a supported catalogue case");
    let idle_kite = load_preview_actor(&root, "skeleton1", Some(("SH".into(), "kit".into())), None, &limits).unwrap();
    assert!(idle_kite.weapon.is_some(), "Kite Shield also renders outside Block: {}", idle_kite.note);
}
