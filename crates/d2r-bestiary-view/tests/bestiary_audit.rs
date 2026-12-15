//! Deterministic CPU integration tests for the Bestiary viewer:
//! - Catalogue filtering (case-insensitivity, whitespace normalization, Act/Category filters) and
//!   D2R 3.4 monster/boss/Warlock-demon/Uber/Colossal Ancient completeness.
//! - Animation mode switching, Ghostly/palette tint transitions, and clean teardown.
//! - Keyboard navigation bounds (`VK_UP`, `VK_DOWN`, `VK_PRIOR`, `VK_NEXT`) and auto-scroll.
//! - Camera orbit/zoom/tilt clamping and reset behavior.

use d2r_bestiary::catalog::FilterKind;
use d2r_bestiary::{Entry, EntryKind, Filter, SupportLevel};
use d2r_bestiary_view::bestiary_orbit::{OrbitCamera, OrbitMotion};
use d2r_bestiary_view::bestiary_view::{monster_fx_seam, preview_seam};
use d2r_ui::bestiary::{
    PREVIEW_TILT_DEG, PREVIEW_ZOOM_MAX, PREVIEW_ZOOM_MIN, VK_DOWN, VK_NEXT, VK_PRIOR, VK_UP,
};
use std::collections::BTreeSet;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

fn installed(test: &str) -> Option<&'static d2r_assets::gamefiles::GameFiles> {
    match d2r_assets::gamefiles::init_from_env() {
        Ok(Some(game)) => Some(game),
        Ok(None) => {
            eprintln!("SKIP {test}: no installed game (D2R_GAME_FILES unset)");
            None
        }
        Err(e) => {
            eprintln!("SKIP {test}: installed game unavailable ({e})");
            None
        }
    }
}

fn synthetic_entry(
    kind: EntryKind,
    id: &str,
    name: Option<&str>,
    acts: &[u8],
    boss: bool,
    npc: bool,
) -> Entry {
    Entry {
        kind,
        id: id.into(),
        row: 0,
        su_row: (kind == EntryKind::SuperUnique).then_some(0),
        name: name.map(str::to_owned),
        enabled: true,
        acts: acts.iter().copied().collect::<BTreeSet<_>>(),
        boss,
        prime_evil: boss && id == "diablo",
        npc,
        human_invulnerable_npc: npc,
        killable: !npc,
        spawns: !acts.is_empty(),
    }
}

#[test]
fn catalogue_filter_whitespace_case_and_category_bounds() {
    let entries = [
        synthetic_entry(EntryKind::Monster, "wargoatman", Some("Goatman"), &[1, 2, 3, 4, 5], false, false),
        synthetic_entry(EntryKind::Monster, "diablo", Some("Diablo"), &[4], true, false),
        synthetic_entry(EntryKind::SuperUnique, "Corpsefire", Some("Corpsefire"), &[1], false, false),
        synthetic_entry(EntryKind::Monster, "akara", Some("Akara"), &[1], false, true),
        synthetic_entry(EntryKind::Monster, "baalcrab", Some("Baal"), &[5], true, false),
    ];

    let all_named = Filter { kind: FilterKind::Named, search: String::new() };
    assert!(all_named.matches(&entries[0], Some(SupportLevel::Full)));
    assert!(all_named.matches(&entries[1], Some(SupportLevel::Full)));
    assert!(all_named.matches(&entries[2], Some(SupportLevel::Full)));
    assert!(!all_named.matches(&entries[3], Some(SupportLevel::Full)), "Named filter excludes NPCs");
    assert!(all_named.matches(&entries[4], Some(SupportLevel::Full)));

    let act4 = Filter { kind: FilterKind::Act(4), search: String::new() };
    assert!(act4.matches(&entries[0], Some(SupportLevel::Full)));
    assert!(act4.matches(&entries[1], Some(SupportLevel::Full)));
    assert!(!act4.matches(&entries[2], Some(SupportLevel::Full)));
    assert!(!act4.matches(&entries[4], Some(SupportLevel::Full)));

    let bosses = Filter { kind: FilterKind::Bosses, search: String::new() };
    assert!(!bosses.matches(&entries[0], Some(SupportLevel::Full)));
    assert!(bosses.matches(&entries[1], Some(SupportLevel::Full)));
    assert!(!bosses.matches(&entries[2], Some(SupportLevel::Full)));
    assert!(bosses.matches(&entries[4], Some(SupportLevel::Full)));

    let su = Filter { kind: FilterKind::SuperUniques, search: String::new() };
    assert!(su.matches(&entries[2], Some(SupportLevel::Full)));
    assert!(!su.matches(&entries[1], Some(SupportLevel::Full)));

    let npcs = Filter { kind: FilterKind::Npcs, search: String::new() };
    assert!(npcs.matches(&entries[3], Some(SupportLevel::Full)));
    assert!(!npcs.matches(&entries[0], Some(SupportLevel::Full)));

    // Case-insensitivity and whitespace collapse on search queries.
    let goat_spaced = Filter { kind: FilterKind::Named, search: "  GOATMAN  ".into() };
    assert!(goat_spaced.matches(&entries[0], Some(SupportLevel::Full)));
    assert!(!goat_spaced.matches(&entries[1], Some(SupportLevel::Full)));

    let id_search = Filter { kind: FilterKind::Named, search: "  BAALCRAB ".into() };
    assert!(id_search.matches(&entries[4], Some(SupportLevel::Full)));
}

#[test]
fn orbit_motion_and_lens_clamping_and_reset() {
    // OrbitMotion: yaw wrapping across 0 / 2*PI, tilt clamping, NaN resilience, stale rejection.
    let mut motion = OrbitMotion::default();
    let pass_tilt = |c: OrbitCamera| c.tilt_deg;
    let base = OrbitCamera { yaw: 0.0, half: 0.5, tilt_deg: 0.0, focus: [0.0, 2.0, 0.0] };
    let init = motion.request(base, &pass_tilt).expect("initial orbit request");
    assert_eq!(motion.request(base, &pass_tilt), None, "in-flight request blocks duplicates");
    assert_eq!(motion.accept(init, base), Ok(true));
    assert_eq!(motion.request(base, &pass_tilt), None, "unchanged camera produces no new request");

    // Non-finite aim is ignored cleanly.
    motion.aim(f32::NAN);
    motion.aim(f32::INFINITY);
    motion.aim(0.1);
    let step0 = motion.request(base, &pass_tilt).expect("step to 0.1 rad");
    assert_eq!(motion.accept(step0, step0.camera), Ok(true));
    motion.aim(TAU - 0.2);

    // Request steps smoothly across 0 -> 2*PI boundary and clamps out-of-range tilt.
    let mut current = step0.camera;
    let mut applied = 0;
    for _ in 0..32 {
        let wanted = OrbitCamera { yaw: current.yaw, half: 0.5, tilt_deg: 200.0, focus: [0.0, 2.0, 0.0] };
        let Some(req) = motion.request(wanted, &pass_tilt) else {
            break;
        };
        let yaw = req.camera.yaw;
        let tilt = req.camera.tilt_deg;
        assert!(yaw.is_finite() && (0.0..TAU).contains(&yaw), "yaw out of [0, TAU): {yaw}");
        assert!(
            tilt >= PREVIEW_TILT_DEG[0] && tilt <= PREVIEW_TILT_DEG[1],
            "tilt out of PREVIEW_TILT_DEG: {tilt}"
        );
        // Mismatched request must return Err; matching request with matching focus/half returns Ok(true).
        let mut wrong = req;
        wrong.generation += 99;
        assert!(motion.accept(wrong, req.camera).is_err());
        assert_eq!(motion.accept(req, req.camera), Ok(true));
        current = req.camera;
        applied += 1;
    }
    assert!(applied > 0, "expected at least one orbit step");
    let wrap_err = ((current.yaw - (TAU - 0.2) + PI).rem_euclid(TAU) - PI).abs();
    assert!(wrap_err < 0.02, "expected yaw near target across 0/TAU seam: current={} err={wrap_err}", current.yaw);
    assert!(
        (current.tilt_deg - PREVIEW_TILT_DEG[1]).abs() < 0.05,
        "expected tilt to settle at max clamp {}: got {}",
        PREVIEW_TILT_DEG[1],
        current.tilt_deg
    );

    // OrbitLens: zoom and tilt clamping, NaN/Inf sanitization, and neutral reset.
    let (v_reset, p_reset, tilt_reset) = preview_seam::orbit_lens_camera(0.0, 0.0, 1.0);
    assert!(v_reset.iter().all(|v| v.is_finite()));
    assert!(p_reset.iter().all(|v| v.is_finite()));
    assert!(tilt_reset.abs() < 1e-3, "neutral reset tilt should be ~0 deg, got {tilt_reset}");

    let (v_nan, p_nan, tilt_nan) = preview_seam::orbit_lens_camera(f32::NAN, f32::INFINITY, f32::NEG_INFINITY);
    assert_eq!(v_nan, v_reset);
    assert_eq!(p_nan, p_reset);
    assert!((tilt_nan - tilt_reset).abs() < 1e-4);

    let (_, p_min, _) = preview_seam::orbit_lens_camera(0.0, 0.0, PREVIEW_ZOOM_MIN);
    let (_, p_under, _) = preview_seam::orbit_lens_camera(0.0, 0.0, 0.001);
    assert_eq!(p_under, p_min, "zoom below PREVIEW_ZOOM_MIN must clamp");

    let (_, p_max, _) = preview_seam::orbit_lens_camera(0.0, 0.0, PREVIEW_ZOOM_MAX);
    let (_, p_over, _) = preview_seam::orbit_lens_camera(0.0, 0.0, 999.0);
    assert_eq!(p_over, p_max, "zoom above PREVIEW_ZOOM_MAX must clamp");

    let (_, _, tilt_hi) = preview_seam::orbit_lens_camera(FRAC_PI_2, 180.0, 1.0);
    let (_, _, tilt_lo) = preview_seam::orbit_lens_camera(FRAC_PI_2, -180.0, 1.0);
    assert!(
        (tilt_hi - PREVIEW_TILT_DEG[1]).abs() < 1e-2,
        "tilt above max must clamp to {}: got {tilt_hi}",
        PREVIEW_TILT_DEG[1]
    );
    assert!(
        (tilt_lo - PREVIEW_TILT_DEG[0]).abs() < 1e-2,
        "tilt below min must clamp to {}: got {tilt_lo}",
        PREVIEW_TILT_DEG[0]
    );
}

#[test]
fn activity_switch_ghostly_swap_and_release_teardown() {
    preview_seam::verify_activity_switch_and_release_teardown();
    preview_seam::verify_ghostly_surface_swap_state_machine();
}

#[test]
fn installed_warlock_demons_bosses_ubers_modes_and_tints() {
    if installed("installed_warlock_demons_bosses_ubers_modes_and_tints").is_none() {
        return;
    }
    let mut ui = monster_fx_seam::picker().expect("load Bestiary picker from installed D2R");

    // 1. Verify Warlock Demons, Act Bosses, Uber Bosses, and Colossal Ancients select cleanly
    //    with localized names, default NU mode, and valid mode switching.
    let required = [
        // Warlock Demons (D2R 3.4)
        "wargoatman",
        "warbighead",
        "warputriddefiler",
        // Act Bosses
        "andariel",
        "duriel",
        "mephisto",
        "diablo",
        "baalcrab",
        // Uber Bosses & Diablo Clone
        "uberandariel",
        "uberduriel",
        "uberizual",
        "ubermephisto",
        "uberdiablo",
        "uberbaal",
        "diabloclone",
        // Colossal Ancients (D2R 3.4)
        "colossal1",
        "colossal2",
        "colossal3",
        "colbarbwhirl",
        "colbarbthrow",
        "colbarbfrenzy",
    ];

    for id in required {
        let prev_serial = ui.preview_serial();
        assert!(ui.select_by_name(id), "failed to select {id}");
        assert_ne!(ui.preview_serial(), prev_serial, "selecting {id} must advance preview serial");
        assert!(ui.pick_anim("NU"), "{id} must support default NU mode");

        // Switch through standard animation modes supported by this monster and confirm serial advances.
        let mut switched = 0usize;
        for token in ["WL", "RN", "A1", "A2", "S1", "S2", "S3", "S4", "GH", "DT", "DD"] {
            let before = ui.preview_serial();
            if ui.pick_anim(token) {
                assert_ne!(ui.preview_serial(), before, "{id} mode {token} must advance serial");
                switched += 1;
            }
        }
        assert!(switched >= 2, "{id} should have at least 2 playable non-NU modes, found {switched}");
    }

    // 2. Verify Normal / Champion / Unique palette selection across normal monsters, Warlock Demons,
    //    bosses, and SuperUniques.
    let catalogue = ui.catalogue().expect("loaded catalogue");
    let tables = &catalogue.tables;
    use d2r_bestiary::modifiers::Rank;

    for monster in ["fallen1", "zombie1", "wraith1", "wargoatman", "andariel", "baalcrab"] {
        let normal = preview_seam::verify_palette_selection_for_installed(tables, monster, Rank::Normal, 0, None, None);
        let champ = preview_seam::verify_palette_selection_for_installed(tables, monster, Rank::Champion, 0, None, None);
        let unique = preview_seam::verify_palette_selection_for_installed(tables, monster, Rank::Unique, 0, None, None);
        // Normal monsters and bosses with palshift tables resolve palette selections cleanly without panicking.
        if monster == "fallen1" || monster == "zombie1" || monster == "wraith1" {
            assert!(champ.is_some(), "{monster} Champion should resolve a palette selection");
            assert!(unique.is_some(), "{monster} Unique should resolve a palette selection");
        }
        let _ = (normal, champ, unique);
    }

    for su_name in ["Corpsefire", "Rakanishu"] {
        let su_row = tables.superuniques.find("Superunique", su_name).expect("SuperUnique row");
        let class_id = tables.superuniques.get(su_row, "Class");
        let sel = preview_seam::verify_palette_selection_for_installed(tables, class_id, Rank::Unique, 0, Some(su_row), None);
        assert!(sel.is_some(), "SuperUnique {su_name} ({class_id}) should resolve a palette selection");
    }

    // 3. Clean teardown on close.
    ui.close();
    assert!(ui.view().is_none(), "closing Bestiary must clear active View");
    assert!(ui.preview_request().is_none(), "closing Bestiary must clear PreviewRequest");
}

#[test]
fn installed_keyboard_navigation_bounds_drag_zoom_and_close_teardown() {
    if installed("installed_keyboard_navigation_bounds_drag_zoom_and_close_teardown").is_none() {
        return;
    }
    let reader = d2r_ui::assets::GameReader::new().expect("GameReader");
    let assets = d2r_ui::assets::Assets::load(Box::new(reader)).expect("UI Assets");
    let mut fonts = d2r_ui::text::Fonts::new(&assets).expect("UI Fonts");
    let mut st = d2r_ui::ui::UiState::default();
    let input = d2r_ui::ui::Input::default();

    let mut page = monster_fx_seam::picker().expect("load Bestiary picker");
    page.open();

    let draw_keys = |page: &mut d2r_ui::bestiary::Bestiary,
                     fonts: &mut d2r_ui::text::Fonts,
                     st: &mut d2r_ui::ui::UiState,
                     keys: &[usize]| {
        let mut ui = d2r_ui::ui::Ui::new(&assets, fonts, &input, st, 1920, 1080);
        d2r_ui::bestiary::draw(&mut ui, page, keys)
    };

    // Initial draw with no selection leaves preview empty; first VK_DOWN selects row 0.
    draw_keys(&mut page, &mut fonts, &mut st, &[]);
    assert!(page.view().is_none(), "initial Bestiary draw without selection must not invent a preview");

    draw_keys(&mut page, &mut fonts, &mut st, &[VK_DOWN]);
    let first_id = page.view().map(|v| v.monstats_id.clone());
    assert!(first_id.is_some(), "first VK_DOWN should select row 0 with a preview");

    // VK_UP at index 0 stays clamped at index 0.
    draw_keys(&mut page, &mut fonts, &mut st, &[VK_UP]);
    assert_eq!(page.view().map(|v| v.monstats_id.clone()), first_id, "VK_UP at top must stay clamped");

    // VK_DOWN advances selection and changes preview_serial.
    let serial_0 = page.preview_serial();
    draw_keys(&mut page, &mut fonts, &mut st, &[VK_DOWN]);
    let second_id = page.view().map(|v| v.monstats_id.clone());
    assert_ne!(second_id, first_id, "VK_DOWN must advance to next monster");
    assert_ne!(page.preview_serial(), serial_0);

    // VK_NEXT (PageDown) advances by a page, VK_PRIOR (PageUp) returns cleanly and clamps at top.
    draw_keys(&mut page, &mut fonts, &mut st, &[VK_NEXT]);
    let paged_id = page.view().map(|v| v.monstats_id.clone());
    assert_ne!(paged_id, second_id, "VK_NEXT must jump forward");

    draw_keys(&mut page, &mut fonts, &mut st, &[VK_PRIOR, VK_PRIOR]);
    assert_eq!(page.view().map(|v| v.monstats_id.clone()), first_id, "VK_PRIOR past top must clamp to first entry");

    // Repeated VK_NEXT clamps cleanly at the last entry without panicking or wrapping.
    for _ in 0..80 {
        draw_keys(&mut page, &mut fonts, &mut st, &[VK_NEXT]);
    }
    let last_id = page.view().map(|v| v.monstats_id.clone());
    draw_keys(&mut page, &mut fonts, &mut st, &[VK_DOWN, VK_NEXT]);
    assert_eq!(page.view().map(|v| v.monstats_id.clone()), last_id, "VK_DOWN/VK_NEXT at bottom must clamp");

    // Camera orbit drag & zoom clamping on a live monster View, plus NaN rejection and animation-change reset.
    assert!(page.select_by_name("fallen1"));
    assert!(page.pick_anim("NU"));
    draw_keys(&mut page, &mut fonts, &mut st, &[]);
    assert!(!page.drag_preview(f32::NAN, 0.0));
    assert!(page.drag_preview(120.0, 5000.0));
    assert_eq!(page.view().unwrap().tilt_deg, PREVIEW_TILT_DEG[1]);
    assert!(page.drag_preview(0.0, -9000.0));
    assert_eq!(page.view().unwrap().tilt_deg, PREVIEW_TILT_DEG[0]);
    page.zoom_preview(20.0);
    assert_eq!(page.view().unwrap().zoom, PREVIEW_ZOOM_MAX);
    page.zoom_preview(-20.0);
    assert_eq!(page.view().unwrap().zoom, PREVIEW_ZOOM_MIN);
    page.zoom_preview(f32::NAN);
    assert_eq!(page.view().unwrap().zoom, PREVIEW_ZOOM_MIN);

    // Switching animation resets camera back to neutral framing.
    assert!(page.drag_preview(80.0, 40.0));
    page.zoom_preview(1.0);
    assert!(page.pick_anim("WL"));
    draw_keys(&mut page, &mut fonts, &mut st, &[]);
    let reset_view = page.view().unwrap();
    assert_eq!((reset_view.yaw, reset_view.tilt_deg, reset_view.zoom), (0.0, 0.0, 1.0));

    // Closing Bestiary tears down preview cleanly.
    page.close();
    assert!(page.view().is_none());
    assert!(page.preview_request().is_none());
}
