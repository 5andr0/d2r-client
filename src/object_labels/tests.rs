use super::*;
use crate::stash_pick::{PickableObject, WorldPick};
use crate::world_pointer::hover;
use d2r_ui::monster_target::PickCandidate;
use d2_gs::d2gs::Position;

const EXTENT: [f32; 2] = [1920., 1080.];
const CURSOR: [f32; 2] = [100., 110.];
const BOUNDS: [f32; 4] = [80., 90., 40., 50.];
const ROOT: [f32; 2] = [106., 150.];

fn row(record: u16, name: &str, name_offset: i32) -> ObjectRow {
    ObjectRow {
        record,
        class: "Fixture".into(),
        name: name.into(),
        token: "xx".into(),
        selectable: [true; 8],
        size: [1, 1],
        name_offset,
        operate_fn: 0,
        operate_ms: None,
    }
}

fn fixture(key: ObjectKey, row: &ObjectRow) -> (PointerSnapshot, WorldPicks) {
    let catalog = ObjectLabelCatalog::parse(
        br#"[{"Key":"waypoint-fixture","test":"Waypoint fixture"},
             {"Key":"chest-fixture","test":"Chest fixture"}]"#,
        "test",
    )
    .unwrap();
    let mut pointer = PointerSnapshot {
        player: Some(Position { x: 1, y: 1 }),
        objects: vec![PickableObject {
            key,
            subtile: [1., 1.],
            depth: 2.,
        }],
        ..Default::default()
    };
    pointer.object_labels.insert(key, catalog.resolve(row).unwrap());
    let picks = WorldPicks {
        objects: vec![PickCandidate {
            key,
            rect: Rect::new(BOUNDS[0], BOUNDS[1], BOUNDS[2], BOUNDS[3]),
            depth: 2.,
            selectable: true,
        }],
        ..Default::default()
    };
    (pointer, picks)
}

#[test]
fn waypoint_and_chest_use_their_own_current_root_and_installed_offset() {
    for (record, name, offset, expected) in [
        (119, "waypoint-fixture", -70, "Waypoint fixture"),
        (139, "chest-fixture", -60, "Chest fixture"),
    ] {
        let key = ObjectKey { guid: 10, generation: u32::from(record) };
        let supplier = key.supplier_key().unwrap();
        let (pointer, picks) = fixture(key, &row(record, name, offset));
        assert_eq!(hover(&picks, CURSOR, &[]), Some(WorldPick::Object(key)));
        let show = |root, bounds| rendered_label(
            key, &pointer, &picks, &[(supplier, bounds)], &[(supplier, root)], EXTENT,
        );
        assert_eq!(show(ROOT, BOUNDS), Some((expected.to_owned(), [106., 150. + offset as f32 * 1.8])));
        // A newly projected root moves the label. An old pick with a differently projected box is refused.
        assert_eq!(show([110., 160.], BOUNDS).unwrap().1, [110., 160. + offset as f32 * 1.8]);
        assert!(show(ROOT, [82., 90., 40., 50.]).is_none());
    }
}

#[test]
fn stale_duplicate_missing_or_invalid_frame_rows_do_not_supply_titles() {
    let key = ObjectKey { guid: 10, generation: 1 };
    let renewed = ObjectKey { generation: 2, ..key };
    let supplier = key.supplier_key().unwrap();
    let new_supplier = renewed.supplier_key().unwrap();
    let (pointer, picks) = fixture(key, &row(139, "chest-fixture", -60));
    let (new_pointer, new_picks) = fixture(renewed, &row(139, "chest-fixture", -60));
    let bounds = [(supplier, BOUNDS)];
    let roots = [(supplier, ROOT)];
    let show = |boxes: &[_], anchors: &[_]| rendered_label(key, &pointer, &picks, boxes, anchors, EXTENT);
    assert!(show(&[], &roots).is_none());
    assert!(show(&bounds, &[]).is_none());
    assert!(show(&[bounds[0]; 2], &roots).is_none());
    assert!(show(&bounds, &[roots[0]; 2]).is_none());
    assert!(show(&[(supplier, [80., 90., 0., 50.])], &roots).is_none());
    assert!(show(&[(supplier, [f32::NAN, 90., 40., 50.])], &roots).is_none());
    assert!(show(&bounds, &[(supplier, [106., f32::INFINITY])]).is_none());
    assert!(rendered_label(renewed, &new_pointer, &new_picks, &bounds, &roots, EXTENT).is_none());
    assert!(rendered_label(key, &new_pointer, &picks, &bounds, &roots, EXTENT).is_none());
    assert!(rendered_label(renewed, &new_pointer, &new_picks, &[(new_supplier, BOUNDS)], &roots, EXTENT).is_none());
    assert!(rendered_label(renewed, &new_pointer, &new_picks, &[(new_supplier, BOUNDS)], &[(new_supplier, ROOT)], EXTENT).is_some());

    let mut duplicate_pick = picks.clone();
    duplicate_pick.objects.push(picks.objects[0]);
    assert!(rendered_label(key, &pointer, &duplicate_pick, &bounds, &roots, EXTENT).is_none());
    let mut duplicate_offer = pointer.clone();
    duplicate_offer.objects.push(pointer.objects[0]);
    assert!(rendered_label(key, &duplicate_offer, &picks, &bounds, &roots, EXTENT).is_none());
    let mut no_offer = pointer.clone();
    no_offer.objects.clear();
    assert!(rendered_label(key, &no_offer, &picks, &bounds, &roots, EXTENT).is_none());
    let mut no_selection = picks;
    no_selection.objects[0].selectable = false;
    assert!(rendered_label(key, &pointer, &no_selection, &bounds, &roots, EXTENT).is_none());
}

#[test]
fn catalog_requires_a_unique_exact_key_in_the_selected_language() {
    let bytes = br#"[{"Key":"case","xx":"Localized","enUS":"Other text"},
                     {"Key":"dup","xx":"A"},{"Key":"dup"},
                     {"Key":"other","yy":"C"},{"Key":"blank","xx":"  "}]"#;
    let catalog = ObjectLabelCatalog::parse(bytes, "xx").unwrap();
    let meta = catalog.resolve(&row(119, "case", -70)).unwrap();
    assert_eq!((&*meta.text, meta.name_offset), ("Localized", -70));
    for key in ["Case", "dup", "other", "blank", "missing"] {
        assert!(catalog.resolve(&row(119, key, -70)).is_none());
    }
    assert!(ObjectLabelCatalog::parse(b"[]", "xx").is_ok());
    assert!(ObjectLabelCatalog::parse(b"{}", "xx").is_err());
}

#[test]
fn sewer_chest_uses_only_its_exact_unique_key_and_selected_language() {
    let objects = br#"[{"Key":"ordinary","test":"Object fixture"}]"#;
    let items = br#"[{"Key":"ratnest","test":"Sewer fixture","enUS":"Other text"},
                     {"Key":"item-only","test":"Unrelated fixture"}]"#;
    let sewer = row(246, "ratnest", -60);
    let mut catalog = ObjectLabelCatalog::parse(objects, "test").unwrap();
    catalog.sewer_chest = catalog.sewer_chest_text(items, "test").unwrap();
    let title = catalog.resolve(&sewer).unwrap();
    assert_eq!((&*title.text, title.name_offset), ("Sewer fixture", -60));
    for (record, key) in [(139, "ratnest"), (246, "RatNest"), (246, "item-only")] {
        assert!(catalog.resolve(&row(record, key, -60)).is_none());
    }
    for input in [
        r#"[]"#,
        r#"[{"Key":"Ratnest","test":"Wrong case"}]"#,
        r#"[{"Key":"ratnest","enUS":"Other language"}]"#,
        r#"[{"Key":"ratnest","test":" "}]"#,
        r#"[{"Key":"ratnest","test":"Duplicate"},{"Key":"ratnest"}]"#,
    ] {
        assert!(catalog.sewer_chest_text(input.as_bytes(), "test").unwrap().is_none());
    }
    assert!(catalog.sewer_chest_text(b"{}", "test").is_err());
    assert_eq!(&*catalog.resolve(&row(139, "ordinary", -60)).unwrap().text, "Object fixture");
    let collision = ObjectLabelCatalog::parse(br#"[{"Key":"ratnest","test":"Collision"}]"#, "test").unwrap();
    assert!(collision.sewer_chest_text(items, "test").unwrap().is_none());
    assert_eq!(collision.sewer_chest_text(b"[]", "test").unwrap().as_deref(), Some("Collision"));
}

/// A pick area widened by the key's own classic selection box still carries the
/// title from the drawn root; the same area without a published classic box, or one that does not contain the drawn
/// box, is refused.
#[test]
fn a_classic_widened_waypoint_pick_keeps_its_title() {
    let key = ObjectKey { guid: 10, generation: 119 };
    let supplier = key.supplier_key().unwrap();
    let (mut pointer, mut picks) = fixture(key, &row(119, "waypoint-fixture", -70));
    picks.objects[0].rect = Rect::new(60., 70., 90., 80.); // contains BOUNDS (80, 90, 40, 50)
    let show = |pointer: &PointerSnapshot, picks: &WorldPicks| rendered_label(key, pointer, picks, &[(supplier, BOUNDS)], &[(supplier, ROOT)], EXTENT);
    assert!(show(&pointer, &picks).is_none(), "no classic box: a substituted area");
    pointer.classic_select.push(crate::stash_pick::ClassicSelect {
        key, subtile: [1., 1.], select: crate::classic_select::ClassicBox { left: -40, top: -60, right: 40, bottom: 10 },
    });
    assert_eq!(show(&pointer, &picks), Some(("Waypoint fixture".to_owned(), [106., 150. - 70. * 1.8])));
    // r34b: the union's x + w missed the drawn right edge (120) by a rounding step while the camera scrolled.
    picks.objects[0].rect = Rect::new(60.1, 70., 120. - 60.1 - 1e-4, 80.);
    assert_eq!(show(&pointer, &picks), Some(("Waypoint fixture".to_owned(), [106., 150. - 70. * 1.8])));
    picks.objects[0].rect = Rect::new(85., 70., 90., 80.); // does not contain the drawn box
    assert!(show(&pointer, &picks).is_none());
}

/// The waypoint title is "<level name> Waypoint"; without a level name the bare object name stays.
#[test]
fn waypoint_title_carries_the_level_name() {
    let catalog = ObjectLabelCatalog::parse(br#"[{"Key":"Waypoint","enUS":"Waypoint"}]"#, "enUS").unwrap();
    let meta = catalog.resolve(&row(119, "Waypoint", -70)).unwrap();
    let titled = ObjectLabelCatalog::titled(meta, Some("Rogue Encampment".into()));
    assert_eq!(&*titled.text, "Rogue Encampment Waypoint");
    assert_eq!(titled.name_offset, -70);
    let bare = ObjectLabelCatalog::titled(catalog.resolve(&row(119, "Waypoint", -70)).unwrap(), None);
    assert_eq!(&*bare.text, "Waypoint");
}

/// A waypoint picked via its classic selection box
/// (when HD drawn boxes/roots are absent) still renders its localized `"Waypoint"` hover label from the projected
/// classic waypoint root, and `OperateFn == 23` resolves `"Waypoint"` case-insensitively.
#[test]
fn classic_fallback_waypoint_renders_hover_label() {
    let key = ObjectKey { guid: 511, generation: 1 };
    let mut wp_row = row(511, "waypoint", -70);
    wp_row.operate_fn = 23;
    let catalog = ObjectLabelCatalog::parse(br#"[{"Key":"Waypoint","enUS":"Waypoint"}]"#, "enUS").unwrap();
    let meta = catalog.resolve(&wp_row).expect("waypoint case-insensitive / Waypoint key fallback");
    assert_eq!(&*meta.text, "Waypoint");

    let classic = crate::stash_pick::ClassicSelect {
        key,
        subtile: [10., 10.],
        select: crate::classic_select::ClassicBox { left: -40, top: -60, right: 40, bottom: 10 },
    };
    let mut pointer = PointerSnapshot {
        player: Some(Position { x: 10, y: 10 }),
        objects: vec![PickableObject { key, subtile: [10., 10.], depth: 20. }],
        classic_select: vec![classic],
        ..Default::default()
    };
    pointer.object_labels.insert(key, meta);
    let view = pointer.view(EXTENT, ViewPan::Closed).unwrap();
    let classic_rect = classic.screen_rect(&view).unwrap();
    let picks = WorldPicks {
        objects: vec![PickCandidate { key, rect: classic_rect, depth: 20., selectable: true }],
        ..Default::default()
    };
    // Empty drawn boxes and roots (as when Frigid Highlands WP uses classic_select fallback): label still renders!
    let (text, anchor) = rendered_label_why_in_view(key, &pointer, &picks, &[], &[], EXTENT, None).unwrap();
    let root = view.project(classic.subtile, 0.0).unwrap();
    assert_eq!(text, "Waypoint");
    assert!((anchor[0] - root[0]).abs() < 1e-3 && (anchor[1] - (root[1] - 70. * view.scale())).abs() < 1e-3);
}

#[test]
fn installed_waypoints_all_resolve_hover_labels() {
    let gf = d2r_assets::gamefiles::require();
    use d2r_assets::item_catalog::CatalogFiles;
    let obj_bytes = CatalogFiles::read(gf, crate::stash_pick::OBJECTS_TXT).expect("objects.txt");
    let str_bytes = CatalogFiles::read(gf, crate::portal_pick::OBJECT_STRINGS).expect("object strings");
    let catalog = ObjectLabelCatalog::parse(&str_bytes, crate::wire::strings::LANGUAGE).unwrap();
    let text = String::from_utf8_lossy(&obj_bytes);
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let header: Vec<&str> = lines.next().unwrap().split('\t').collect();
    let op_col = header.iter().position(|h| h.trim() == "OperateFn").unwrap();
    let rows = lines.filter(|l| !l.trim().is_empty() && l.split('\t').next().map(str::trim) != Some("Expansion"));
    let mut wp_count = 0usize;
    for (idx, line) in rows.enumerate() {
        let op = line.split('\t').nth(op_col).and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(0);
        if op != 23 {
            continue;
        }
        if let Ok(row) = ObjectRow::parse(&text, idx as u16) {
            let meta = catalog.resolve(&row);
            assert!(meta.is_some(), "OperateFn=23 waypoint record {} ({:?}, name={:?}) must resolve a hover label", row.record, row.class, row.name);
            wp_count += 1;
        }
    }
    assert!(wp_count >= 10, "expected installed waypoint records across Acts I-V, got {wp_count}");
}

/// Selectable corpses/containers whose objects.txt `Name` lives in item-names/monsters strings
/// (Tristram `wirt's body` rec 268 -> "Wirt's body") get the installed title; objects.json wins, `Dummy` never labels.
#[test]
fn item_and_monster_strings_title_objects_outside_objects_json() {
    let mut catalog = ObjectLabelCatalog::parse(br#"[{"Key":"chest","test":"Chest"}]"#, "test").unwrap();
    catalog
        .add_fallback(
            br#"[{"Key":"wirt's body","test":"Wirt's body"},{"Key":"chest","test":"Item chest"},
                 {"Key":"Dummy","test":"Dummy text"},{"Key":"dup","test":"A"},{"Key":"dup","test":"B"}]"#,
            "test",
        )
        .unwrap();
    catalog.add_fallback(br#"[{"Key":"TrappedSoul","test":"Trapped Soul"},{"Key":"wirt's body","test":"Later"}]"#, "test").unwrap();
    if item_label_fallback_on() {
        assert_eq!(&*catalog.resolve(&row(268, "wirt's body", -40)).unwrap().text, "Wirt's body", "first table wins");
        assert_eq!(&*catalog.resolve(&row(1, "TrappedSoul", -40)).unwrap().text, "Trapped Soul");
        assert!(catalog.resolve(&row(1, "dup", -40)).is_none(), "duplicate key has no unique title");
    }
    assert_eq!(&*catalog.resolve(&row(5, "chest", -40)).unwrap().text, "Chest", "objects.json wins");
    assert!(catalog.resolve(&row(255, "Dummy", -40)).is_none());
    assert!(catalog.resolve(&row(9, "unknown", -40)).is_none());
}
