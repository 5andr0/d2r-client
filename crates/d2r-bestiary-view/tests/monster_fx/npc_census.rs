//! NPC-only counterpart of the view's preview roster audit. One CPU load per distinct request.
use super::{installed, root, seam};
use seam::npc_pose::{self, Unposed};
use std::collections::BTreeMap;

#[test]
fn installed_npc_shared_animation() {
    if installed("installed_npc_shared_animation").is_none() {
        return;
    }
    let root = root();
    for (dir, weapon, bindings) in [
        (
            "roguehire",
            ("LH", "sbw"),
            [("neutral", "neutral001"), ("walk", "walk001"), ("attack1", "attack3")],
        ),
        (
            "act5barb3",
            ("RH", "axe"),
            [("neutral", "neutral001"), ("walk", "walk001"), ("attack1", "attack3")],
        ),
        (
            "act5barb3",
            ("RH", "bsd"),
            [("neutral", "neutral002"), ("walk", "walk002"), ("attack1", "attack5")],
        ),
        (
            "act5hire1",
            ("RH", "lsd"),
            [("neutral", "neutral001"), ("attack2", "attack4"), ("run", "run001")],
        ),
        (
            "act5hire1",
            ("RH", "bsd"),
            [("neutral", "neutral002"), ("attack2", "attack7"), ("run", "run002")],
        ),
        (
            "wargoatman",
            ("RH", "btx"),
            [("neutral", "neutral"), ("walk", "walk"), ("attack1", "attack1")],
        ),
    ] {
        let weapon = Some((weapon.0.to_owned(), weapon.1.to_owned()));
        let loaded = npc_pose::load(&root, dir, weapon.clone()).unwrap_or_else(|e| panic!("{dir} {weapon:?}: {e:?}"));
        for (mode, clip) in bindings {
            assert_eq!(
                loaded.aliases.get(mode).map(String::as_str),
                Some(clip),
                "{dir} {weapon:?} {mode}"
            );
            assert!(
                loaded.posed.contains(clip),
                "{dir} {weapon:?} {mode}: {:?}",
                loaded.failures
            );
            assert!(loaded.moves(clip), "{dir} {weapon:?} {mode} has no posed motion");
        }
    }
    let guard = npc_pose::load(&root, "act5barb2", Some(("RH".into(), "bsd".into()))).unwrap();
    for clip in [
        "Fidget01",
        "Fidget02",
        "Fidget03",
        "additive_look_left_right",
        "attack3",
        "death",
        "dead",
    ] {
        assert!(guard.posed.contains(clip), "{clip}: {:?}", guard.failures);
    }
    let anya = npc_pose::load(&root, "drehyaiced", None).unwrap();
    assert_eq!(anya.aliases.get("walk").map(String::as_str), Some("walk001"));
    assert!(anya.moves("walk001"));
}

#[test]
fn installed_npc_preview_roster() {
    if installed("installed_npc_preview_roster").is_none() {
        return;
    }
    let picker = seam::picker().unwrap();
    let catalogue = picker.catalogue().unwrap();
    let tables = &catalogue.tables;
    let mut batches = BTreeMap::new();
    let mut unmapped = 0;
    let mut named = 0;
    let mut entries = 0;
    for entry in catalogue.entries.iter().filter(|e| e.npc) {
        entries += 1;
        named += usize::from(entry.name.is_some());
        let id = tables.monstats.get(entry.row, "Id");
        let Some(dir) = tables.hd_dirs.get(&id.to_ascii_lowercase()) else {
            unmapped += 1;
            println!("NPC_CENSUS {id} named={} no_hd_mapping", entry.name.is_some());
            continue;
        };
        let ex = tables.monstats.get(entry.row, "MonStatsEx");
        let row2 = tables.monstats2.find("Id", if ex.is_empty() { id } else { ex });
        let weapon = tables
            .components(row2)
            .into_iter()
            .filter(|c| matches!(c.slot, "RH" | "LH" | "SH"))
            .find_map(|c| c.choices.into_iter().next().map(|(code, _)| (c.slot.to_owned(), code)));
        batches
            .entry((dir, npc_pose::default_weapon(weapon)))
            .or_insert_with(Vec::new)
            .push((entry, tables.modes(row2)));
    }
    let mut failures = Vec::new();
    let mut invisible = 0;
    let mut effects_only = 0;
    let mut missing_body = 0;
    let mut loaded = 0;
    let mut named_modes = 0;
    let mut named_missing = 0;
    println!(
        "NPC_CENSUS build={:?} entries={entries} named={named} requests={}",
        catalogue.build,
        batches.len()
    );
    for ((dir, weapon), group) in batches {
        let result = std::panic::catch_unwind(|| npc_pose::load(&root(), dir, weapon.clone()));
        for (entry, modes) in group {
            let id = &entry.id;
            let shown = entry.name.is_some();
            let pose = match &result {
                Ok(Ok(pose)) => pose,
                Ok(Err(reason)) => {
                    println!("NPC_CENSUS {id} named={shown} {dir} {weapon:?} unposed={reason:?}");
                    match reason {
                        Unposed::Invisible(_) => invisible += 1,
                        Unposed::EffectsOnly(..) => effects_only += 1,
                        Unposed::MissingBody { .. } => missing_body += 1,
                        Unposed::LoadFailure(error) => failures.push(format!("{id} {dir} {weapon:?}: {error}")),
                    }
                    continue;
                }
                Err(_) => {
                    failures.push(format!("{id} {dir} {weapon:?}: loader panicked"));
                    continue;
                }
            };
            loaded += 1;
            let mut missing = Vec::new();
            for mode in &modes {
                let clip = pose.aliases.get(&mode.clip).unwrap_or(&mode.clip);
                if !pose.posed.contains(clip) {
                    missing.push((mode.token, &mode.clip, clip));
                }
            }
            if shown {
                named_modes += modes.len();
                named_missing += missing.len();
            }
            println!(
                "NPC_CENSUS {id} named={shown} {dir} {weapon:?} entity={} archive={:?} modes={} posed={:?} aliases={:?} missing={missing:?} clip_failures={:?} note={:?}",
                pose.entity,
                pose.archive,
                modes.len(),
                pose.posed,
                pose.aliases,
                pose.failures,
                pose.note
            );
        }
    }
    println!(
        "NPC_CENSUS entries={entries} loaded={loaded} unmapped={unmapped} invisible={invisible} effects_only={effects_only} missing_body={missing_body} failures={} named_modes={named_modes} named_missing={named_missing}",
        failures.len()
    );
    assert_eq!(
        entries,
        loaded + unmapped + invisible + effects_only + missing_body + failures.len()
    );
    assert!(named > 0 && named_modes > named_missing, "no named NPC poses");
    assert!(failures.is_empty(), "{failures:#?}");
    // BE6 tracks only missing choices on loaded, named entries. Missing assets are separate.
    assert!(
        named_missing <= 29,
        "named NPC animation gaps increased to {named_missing}"
    );
}
