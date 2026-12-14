//! Retail UI checks for portraits, tooltips, NPC menus and Large Font mode.

use super::*;
use d2r_ui::draw::Rect;
use d2r_ui::hireables_panel::{HireablesLayout, Slot, CRITICAL_BAR_RGBA, LOW_BAR_RGBA, MEASURED_BAR_RGBA};

/// The installed layout: the hireling on the top row (46, 60), its summons after it at 175 steps, the party's other
/// players down the first set from (46, 266); bar colours by life; the summon set and the hireling's set agree.
#[test]
fn portraits_take_the_retail_rows_and_life_colours() {
    let reader = d2r_ui::assets::GameReader::new().expect("installed game files (D2R_GAME_FILES)");
    let assets = d2r_ui::assets::Assets::load(Box::new(reader)).expect("installed assets");
    let l = HireablesLayout::load(&assets).expect("installed hireablespanelhd.json");
    assert_eq!(l.second_set, Some(([46., 60.], [175., 0.])));
    assert_eq!(l.slot_units(Slot::Second(0)), [46., 60.], "the hireling");
    assert_eq!(l.slot_units(Slot::Second(1)), [221., 60.], "the first summon after it");
    assert_eq!([l.slot_units(Slot::First(0)), l.slot_units(Slot::First(1))], [[46., 266.], [46., 470.]], "the players");
    let pets = pets::PetLayout::load(&assets).expect("pet layout");
    for n in 0..4 {
        assert_eq!(pets.entry(n), l.slot_units(Slot::Second(n)), "summon set entry {n}");
    }
    let fill = |p: u16| l.bar_colors_for_life(Some(p)).expect("measured colour").fill;
    assert_eq!([fill(100), fill(50), fill(49), fill(40), fill(25), fill(24), fill(16)],
        [MEASURED_BAR_RGBA, MEASURED_BAR_RGBA, LOW_BAR_RGBA, LOW_BAR_RGBA, LOW_BAR_RGBA, CRITICAL_BAR_RGBA, CRITICAL_BAR_RGBA]);
    assert_eq!(l.tooltip_delay_ms, Some(700.));
}

/// The hireling tooltip: `tooltipOffset` from the entry is the box's bottom-left (retail box x 205..1169, y 42..173 at
/// 4K for the entry at (46, 60)), kept inside the output.
#[test]
fn the_hireling_tooltip_hangs_from_its_bottom_left() {
    let b = allies::tip_box([206., 175.], [964., 131.], [3840., 2160.]);
    assert_eq!(b, Rect::new(206., 44., 964., 131.));
    assert_eq!(allies::tip_box([206., 100.], [964., 131.], [3840., 2160.]).y, 0., "never above the output");
    assert_eq!(allies::tip_box([3500., 175.], [964., 131.], [3840., 2160.]).x, 3840. - 964., "never past the right edge");
}

/// The NPC menu: centred over the NPC's drawn name anchor, its bottom `MENU_LIFT` above it; the middle of the output
/// without an anchor. The anchor is found by the server unit id in any spawn generation.
#[test]
fn the_npc_menu_sits_over_the_npc() {
    use crate::presentation::npc_menu::{dialog_anchor, npc_name_anchor, MENU_LIFT};
    let key = |spawn: u64, id: u32| (spawn << 32) | u64::from(id);
    let anchors = [(key(1, 7), [100., 200.]), (key(3, 42), [960., 400.]), (key(0, 9), [f32::NAN, 1.])];
    assert_eq!(npc_name_anchor(&anchors, 42), Some([960., 400.]));
    assert_eq!(npc_name_anchor(&anchors, 9), None, "a non-finite anchor is no anchor");
    assert_eq!(npc_name_anchor(&anchors, 5), None);
    assert_eq!(dialog_anchor(Some([960., 400.]), [1920., 1080.], 0.5), [960., 400. - MENU_LIFT * 0.5]);
    assert_eq!(dialog_anchor(None, [1920., 1080.], 0.5), [960., 540.], "the fallback");
}

/// All tooltip rows turn red for an unusable skill. HUD buttons check both the town rule and
/// skill requirements. The picker checks only the requirements.
#[test]
fn skill_tooltips_turn_red_by_the_retail_rule() {
    use crate::presentation::skill_desc::TipLine;
    use crate::presentation::skill_ui::tip_rows;
    use d2r_ui::item_tooltip::Tint;
    let lines = vec![TipLine { text: "Bone Spear".into(), tint: Tint::Default }, TipLine { text: "Mana Cost: 7".into(), tint: Tint::Magic }];
    assert_eq!(tip_rows(&lines, false), lines, "a usable skill keeps its colours");
    assert!(tip_rows(&lines, true).iter().all(|l| l.tint == Tint::Red), "an unusable one is all red");
    assert_eq!(tip_rows(&lines, true).iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Bone Spear", "Mana Cost: 7"]);
    // skills.txt rows: 0 Attack (InTown 0), 3 Unsummon (InTown 1), 4 a skill not usable in game (InGame 0).
    let table = skill_use_table(&[(0, "1\t\t\t\t\t0\t0\t8\t"), (3, "1\t1\t\t\t\t0\t0\t8\t"), (4, "0\t1\t\t\t\t0\t0\t8\t")]);
    let hud = skill_use::Rule::with(Some(&table), true, None, None);
    let picker = hud.requirements_only();
    assert!(hud.unusable(0, None) && !picker.unusable(0, None), "town only: red on the HUD button, white in the picker");
    assert!(!hud.unusable(3, None) && !picker.unusable(3, None));
    assert!(hud.unusable(4, None) && picker.unusable(4, None), "a missing requirement is red in both");
}

/// Large Font Mode leaves the automap unit labels at their HD size (retail automap with Large Font on and off).
#[test]
fn large_font_keeps_the_automap_label_size() {
    let reader = d2r_ui::assets::GameReader::new().expect("installed game files (D2R_GAME_FILES)");
    let mut assets = d2r_ui::assets::Assets::load(Box::new(reader)).expect("installed assets");
    let hd = automap_labels::Look::from_assets(&assets).point_size;
    let medium = |a: &d2r_ui::assets::Assets| d2r_ui::jsonc::num(Some(&a.var("MediumFontSize")));
    let hd_medium = medium(&assets);
    assets.set_large_font(true);
    assert!(assets.large_font());
    assert_ne!(medium(&assets), hd_medium, "Large Font Mode changes the profile's MediumFontSize");
    assert_eq!(automap_labels::Look::from_assets(&assets).point_size, hd, "the automap labels keep their size");
    assets.set_large_font(false);
    assert_eq!(automap_labels::Look::from_assets(&assets).point_size, hd);
}

/// The picker's bind help ("Press F1-F8 to bind a skill"): the installed text's `ÿc4` run is drawn gold (the item
/// tooltip's Unique colour), the rest in the line's own colour.
#[test]
fn the_bind_help_draws_its_key_range_gold() {
    use d2r_ui::item_tooltip::{Look, Tint};
    let reader = d2r_ui::assets::GameReader::new().expect("installed game files (D2R_GAME_FILES)");
    let assets = d2r_ui::assets::Assets::load(Box::new(reader)).expect("installed assets");
    let raw = assets.strings.get("SkillSelectSkillBindingHelpText").cloned().expect("installed bind help text");
    assert!(raw.contains("ÿc4"), "the installed text carries the gold code: {raw:?}");
    let look = Look::from_assets(&assets);
    let white = [1.; 4];
    let runs = d2r_ui::playtest_hud::bind_runs(&raw, white, &look);
    assert!(runs.len() >= 2, "{runs:?}");
    assert_eq!(runs[0].1, white, "the text before the code keeps the line colour: {runs:?}");
    assert!(runs.iter().any(|(_, c)| *c == look.color(Tint::Unique)), "a gold run: {runs:?}");
    assert!(runs.iter().all(|(t, _)| !t.contains('ÿ')), "no codes drawn: {runs:?}");
}
