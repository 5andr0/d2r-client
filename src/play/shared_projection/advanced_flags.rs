use super::{ARMOR, MISC, Table, WEAPONS, installed, material};
use d2_gs::stash::Slot;
use d2r_ui::{
    assets::{Assets, Files, GameReader},
    inventory_layout::{Variant, merged},
    jsonc, stash_panel,
    stash_tabs::{ADVANCED, StashTabsLayout},
};
use std::collections::{BTreeMap, HashSet};

#[test]
#[ignore = "requires installed D2R 3.4 build 95032 via D2R_GAME_FILES"]
fn installed_advanced_flags_match_slots() {
    d2r_assets::gamefiles::require();
    let reader = GameReader::new().unwrap();
    let tables = installed().expect("native client item classes");
    let mut flagged = BTreeMap::new();
    let mut index = 0usize;
    for path in [WEAPONS, ARMOR, MISC] {
        let bytes = reader.read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let table = Table::parse(path, bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes));
        let mut columns = table
            .header
            .iter()
            .filter(|h| h.eq_ignore_ascii_case("AdvancedStashStackable"));
        let flag = columns.next();
        assert!(columns.next().is_none(), "{path}: duplicate flag column");
        // Even a table without the flag column contributes every compiled class.
        for row in table.records() {
            let id = u16::try_from(index).unwrap();
            index += 1;
            let Some(column) = flag else { continue };
            let code = table.get(row, "code").trim();
            match table.get(row, column).trim() {
                "" | "0" => {}
                "1" => assert!(
                    flagged.insert(code.to_ascii_lowercase(), id).is_none(),
                    "{path}: duplicate {code}"
                ),
                other => panic!("{path}: {code} unexpected AdvancedStashStackable {other:?}"),
            }
        }
    }
    assert_eq!(index, 692);
    assert_eq!(tables.classes.len(), index);

    let assets = Assets::load(Box::new(reader)).unwrap();
    let tree = merged(&assets, stash_panel::layout_file(Variant::Expansion), 0);
    let layout = StashTabsLayout::from_tree(&tree, &assets.profile).unwrap();
    let mut seen = HashSet::new();
    let mut slots = BTreeMap::new();
    for (tab, name) in ADVANCED {
        let children = jsonc::find(&tree, name).unwrap()["children"]
            .as_array()
            .unwrap();
        let widgets = children
            .iter()
            .filter(|w| w["type"] == "AdvancedStashSlotWidget");
        let mut parsed = layout.slots(tab).iter();
        for widget in widgets {
            let fields = assets.profile.resolve(&widget["fields"]);
            let code = fields["itemCode"].as_str().expect("advanced slot itemCode");
            assert_eq!(
                parsed.next().expect("missing parsed slot").code,
                code,
                "{name}"
            );
            let mut raw = [b' '; 4];
            assert!(
                code.is_ascii() && code.len() <= raw.len(),
                "{name}: {code:?}"
            );
            raw[..code.len()].copy_from_slice(code.as_bytes());
            // Exercise the confirmed-bank projection at the reported cap, without a save.
            let (key, id, count) = material(&tables.classes, &mut seen, raw, 99)
                .unwrap_or_else(|e| panic!("{name}: {code:?}: {e}"));
            assert_eq!(key, code, "withdrawal uses exact UI code equality");
            assert_eq!(count, 99);
            assert_eq!(Slot::material(id).material_class(), Some(id), "{code}");
            assert!(slots.insert(key, id).is_none(), "{name}: duplicate {code}");
        }
        assert!(parsed.next().is_none(), "{name}: extra parsed slot");
    }
    assert_eq!(
        slots, flagged,
        "UI code -> projected class vs flag -> combined record ID"
    );
    assert_eq!(flagged.len(), 91, "build 95032");
}
