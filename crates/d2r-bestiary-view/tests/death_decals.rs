//! Original DT programs whose only renderer is the projected decal family.
use d2r_bestiary_view::bestiary_view::{death_decal_seam::records, monster_fx_seam::picker};
use std::path::Path;

#[test]
fn installed_death_decal_picker() {
    let _ = d2r_assets::gamefiles::require();
    let mut ui = picker().unwrap();
    let mut missed = Vec::new();
    for id in ["act5pow", "arach1", "baboon1", "boneprison1", "clawviper1", "quillrat1",
        "scarab1", "suicideminion1", "vilechild1"] {
        if !(ui.select_by_name(id) && ui.pick_anim("DT")) { missed.push(id); }
    }
    assert!(missed.is_empty(), "missing ordinary DT selection: {missed:?}");
}

macro_rules! check_death {
    ($name:ident, $id:literal, $first:expr, $state:expr, $layers:expr, $live:expr) => {
        #[test]
        fn $name() {
            let _ = d2r_assets::gamefiles::require();
            let run = records(Path::new(env!("CARGO_MANIFEST_DIR")), $id).unwrap();
            let first = run.counts.iter().position(|&n| n != 0).map(|i| i + 1);
            let peak = run.counts.iter().max().copied().unwrap_or_default();
            println!("DEATH_DECAL {} DT program={} time={} before={} first_vm_tick={first:?} peak={peak} live={:?}",
                $id, run.key, run.first, run.before, run.live);
            assert!(run.before.contains("no renderable mesh/billboard samples"), "{}", run.before);
            assert_eq!(run.first, f64::from($first as f32));
            assert_eq!(run.state, $state);
            assert_eq!(run.layers, $layers);
            assert_eq!(run.live.into_iter().collect::<Vec<_>>(), $live);
            assert!(peak > 0);
        }
    };
}

// All declared renderer layers, followed by those expected to issue records
// during Death. Corpse-only layers must not run on this clock.
check_death!(installed_act5pow_decal, "act5pow", 0.8666668, None, [2], [2]);
check_death!(installed_arach_decal, "arach1", 0.633333445, Some(0), [3], [3]);
check_death!(installed_baboon_decal, "baboon1", 0.25, Some(0), [2, 3], [2]);
check_death!(installed_boneprison_decal, "boneprison1", 0., None, [1], [1]);
check_death!(installed_clawviper_decal, "clawviper1", 0.100000016, Some(0), [2, 3, 5], [2, 5]);
check_death!(installed_quillrat_decal, "quillrat1", 0.0333333351, None, [2], [2]);
check_death!(installed_scarab_decal, "scarab1", 0.200000018, Some(0), [2, 3], [2]);
check_death!(installed_suicideminion_decal, "suicideminion1", 0., Some(0), [4, 6], [4]);
check_death!(installed_vilechild_decal, "vilechild1", 0.03333334, Some(0), [2, 3], [2]);
