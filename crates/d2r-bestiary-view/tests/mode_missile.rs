//! Plain monstats mode missiles of the Bestiary (`bestiary_view::mode_missile_seam`): an animation-mode
//! pick of a hosted family launches the mode's monstats missile (MissA1 / MissA2) through the arrow or the reused
//! missile preview.
//!
//! One launch checks every hosted monster: the selection table, the activity choice of the view, and for each
//! monster the installed missile, its host, the prepared cast, the flight to the wall and to a receiver, the model
//! release, the contact children and two CPU playback cycles. Each verdict prints on a `MODE` line.
//! The installed test reads the game through `D2R_GAME_FILES` and SKIPs without it.

use d2r_bestiary_view::bestiary_view::mode_missile_seam as seam;

/// The families of `bestiary_mode_missile` with their mode, rig and missile column.
const FAMILIES: [(&str, usize, &str, &str); 15] = [
    ("Corrupt archer arrow", 5, "A1", "cr_archer1"),
    ("Skeleton archer arrow", 9, "A1", "sk_archer1"),
    ("Skeleton archer ice arrow", 2, "A1", "sk_archer1"),
    ("Skeleton mage cold bolt", 6, "A1", "skmage_cold1"),
    ("Skeleton mage fire bolt", 7, "A1", "skmage_fire1"),
    ("Skeleton mage charged bolt", 7, "A1", "skmage_ltng1"),
    ("Skeleton mage poison bolt", 7, "A1", "skmage_pois1"),
    ("Sand maggot goo spit", 7, "A2", "sandmaggot1"),
    ("Fetish blow dart", 8, "A1", "fetishblow1"),
    ("Slinger javelin", 7, "A1", "slinger1"),
    ("Slinger potion", 2, "A1", "slinger5"),
    ("Quill rat spike", 8, "A2", "quillrat1"),
    ("Afflicted lightning", 10, "A2", "bighead1"),
    ("Hollow One breath", 9, "A2", "unraveler1"),
    ("Water Watcher goo", 3, "A1", "tentaclehead1"),
];

#[test]
fn mode_missile_entries_and_activity_choice() {
    let entries = seam::entries();
    for (label, count, mode, rig) in FAMILIES {
        let family: Vec<_> = entries.iter().filter(|e| e.label == label).collect();
        assert_eq!(family.len(), count, "{label}");
        for e in family {
            assert_eq!((e.mode.as_str(), e.rig.as_str()), (mode, rig), "{label} {}", e.monster);
            let (column, clip) = if mode == "A2" { ("MissA2", "attack2") } else { ("MissA1", "attack1") };
            assert_eq!((e.column.as_str(), e.clip.as_str()), (column, clip), "{}", e.monster);
        }
    }
    assert_eq!(entries.len(), FAMILIES.iter().map(|f| f.1).sum::<usize>());
    let monsters: std::collections::BTreeSet<_> = entries.iter().map(|e| e.monster.as_str()).collect();
    assert_eq!(monsters.len(), entries.len(), "one entry per monster");

    // The activity choice of an animation-mode pick without a selected skill.
    let archer = seam::mode_choice("sk_archer2", "A1").expect("sk_archer2 A1");
    assert_eq!((archer.rig.as_str(), archer.label.as_str()), ("sk_archer1", "Skeleton archer arrow"));
    assert_eq!(seam::mode_choice("sk_archer2", "a1"), Some(archer));
    assert_eq!(seam::mode_choice("sk_archer2", "A2"), None);
    assert_eq!(seam::mode_choice("sk_archer9", "A1").map(|e| e.label), Some("Skeleton archer ice arrow".into()));
    assert_eq!(seam::mode_choice("quillrat7", "A2").map(|e| e.rig), Some("quillrat1".into()));
    assert_eq!(seam::mode_choice("quillrat7", "A1"), None);
    assert_eq!(seam::mode_choice("bighead10", "A2").map(|e| e.rig), Some("bighead1".into()));
    let watcher = seam::mode_choice("tentaclehead3", "A1").expect("tentaclehead3 A1");
    assert_eq!((watcher.rig.as_str(), watcher.label.as_str()), ("tentaclehead1", "Water Watcher goo"));
    assert_eq!(seam::mode_choice("tentaclehead1", "A2"), None);
    // Skill archers keep their named skill previews; potion slingers play their A1 mode missiles.
    assert_eq!(seam::mode_choice("cr_archer6", "A1"), None);
    let orange = seam::mode_choice("slinger5", "A1").expect("slinger5 A1");
    assert_eq!((orange.rig.as_str(), orange.label.as_str()), ("slinger5", "Slinger potion"));
    let green = seam::mode_choice("slinger6", "A1").expect("slinger6 A1");
    assert_eq!((green.rig.as_str(), green.label.as_str()), ("slinger5", "Slinger potion"));
    assert_eq!(seam::mode_choice("slinger5", "A2"), None);
    // The Tainted's A2 is the reused Tainted Fire Ball skill preview, not a mode missile.
    assert_eq!(seam::mode_choice("warbighead", "A2"), None);
    assert_eq!(seam::MODE_MISSILE_OFF_ENV, "D2R_BESTIARY_MODE_MISSILE");
}

/// The view loads extracted files only when no installed game is active; the test always has one.
fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn installed_mode_missiles() {
    match d2r_assets::gamefiles::init_from_env() {
        Ok(Some(_)) => {}
        Ok(None) => return eprintln!("SKIP installed_mode_missiles: no installed game (D2R_GAME_FILES unset)"),
        Err(e) => return eprintln!("SKIP installed_mode_missiles: installed game unavailable ({e})"),
    }
    let verdicts = seam::report(&root());
    let mut failed = Vec::new();
    for v in &verdicts {
        let e = &v.entry;
        let state = match &v.result {
            Ok(_) => "PASS",
            Err(_) => "FAIL",
        };
        println!("MODE {state} {} {} [{}] missile={:?} host={:?}: {}", e.monster, e.mode, e.label, v.missile, v.host,
            v.result.as_ref().unwrap_or_else(|error| error));
        match &v.result {
            Err(error) => failed.push(format!("{} {}: {error}", e.monster, e.mode)),
            // A flight that draws nothing would show no missile. A dummy program (the Hollow One breath entity) is
            // the source's own choice: its visible part is the clip SpawnVFX.
            Ok(line) if line.contains("host=reuse") && line.contains("peaks[flash,flight,children]=[") => {
                let peaks = line.split("peaks[flash,flight,children]=[").nth(1).and_then(|rest| rest.split(']').next()).unwrap_or("");
                let peaks: Vec<usize> = peaks.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                let dummy = line.contains("dummy");
                if peaks.len() != 3 || (peaks[1] == 0 && !dummy) || (dummy && peaks[0] == 0) {
                    failed.push(format!("{} {}: nothing visible, peaks {peaks:?}", e.monster, e.mode));
                }
            }
            Ok(_) => {}
        }
    }
    assert_eq!(verdicts.len(), FAMILIES.iter().map(|f| f.1).sum::<usize>());
    assert!(failed.is_empty(), "{} of {} mode missiles failed:\n{}", failed.len(), verdicts.len(), failed.join("\n"));
}
