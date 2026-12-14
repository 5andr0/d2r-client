//! Installed HD hover controls for known flags and class-dependent descriptions.
use super::*;
use crate::presentation::HoverQuality;
use d2r_ui::item_tooltip::Tint;
use d2r_ui::options::store::{Store, gameplay::ids::SHOW_ITEM_LEVEL};

#[test]
fn installed_ordinary_cards_keep_known_flags_and_viewer_rows() {
    ordinary_cards(false);
}

#[test]
fn installed_ordinary_cards_add_only_the_item_level_on_toggle() {
    ordinary_cards(true);
}

fn ordinary_cards(check_toggle: bool) {
    let w = Witness::get();
    let rules = ItemRules::load(w.files);
    let specs = [
        Spec::new(1, b"7cr "),
        Spec { durability: (20, 20), ..Spec::new(2, b"crs ") },
        Spec { quality: 4, identified: false, durability: (20, 20), ..Spec::new(3, b"crs ") },
        Spec {
            level: 60,
            flags: ItemFlags::ETHEREAL | ItemFlags::SOCKETED,
            defense: Some(210),
            durability: (44, 44),
            sockets: Some(4),
            ..Spec::new(4, b"uit ")
        },
        Spec { flags: ItemFlags::COMPACT_SAVE, ..Spec::new(7, b"r01 ") },
        Spec { durability: (20, 20), ..Spec::new(11, b"ob1 ") },
    ];
    let refs: Vec<_> = specs.iter().collect();
    let cells = pack(w, &refs, &[]);
    let packets = specs.iter().zip(&cells).map(|(spec, &(c, r))| author(w, spec, c, r)).collect();
    let mut scene = Scene::new(w, packets);
    let (publisher, presenter, actions) = crate::presentation::channel();
    let mut app = App::new(presenter.shared, presenter.actions, Config { size: SIZE, ..Default::default() });
    app.present_trace = None;
    // Keep the original retail row indices, including the compact rune's blank separator.
    let mut settings = Store::memory();
    settings.set(SHOW_ITEM_LEVEL, false.into());
    let store = Arc::new(std::sync::RwLock::new(settings));
    app.create_ui(store.clone(), None).unwrap();

    for spec in &specs {
        let id = spec.id;
        let snapshot = scene.snapshot(if id == 11 { SORCERESS } else { PALADIN }, &rules);
        let mut missing = snapshot.clone();
        let births = snapshot.bag_move_births.as_deref().unwrap();
        assert!(births.iter().any(|b| b.id == id));
        missing.bag_move_births = Some(births.iter().copied().filter(|b| b.id != id).collect());
        publisher.publish(missing);
        app.ui.as_mut().unwrap().accept_snapshot(app.shared.take_latest().unwrap());
        if !app.ui.as_ref().unwrap().panel.is_open() {
            click_menu(&mut app, "MiniMenuInventory");
        }
        let ui = app.ui.as_mut().unwrap();
        let item = ui.snapshot.inventory.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap();
        let Location::Bag { column, row } = item.location else { panic!("expected bag item {id}") };
        let layout = ui.layout.as_ref().unwrap();
        let anchor = layout.transform(EXTENT).rect(layout.grid.footprint(column, row, item.size));
        ui.cursor_moved(anchor.center().map(f64::from));
        let _ = frame(&mut app);
        let _ = frame(&mut app);
        check_hints(app.ui.as_ref().unwrap(), id, "without bag identity", DROP_ONLY, &mut |why| panic!("{why}"));

        publisher.publish(snapshot);
        app.ui.as_mut().unwrap().accept_snapshot(app.shared.take_latest().unwrap());
        let _ = frame(&mut app);
        let ui = app.ui.as_ref().unwrap();
        let hints = if matches!(id, 2 | 11) { EQUIP_DROP } else { DROP_ONLY };
        check_hints(ui, id, "confirmed bag identity", hints, &mut |why| panic!("{why}"));
        let item = ui.snapshot.inventory.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap();
        let lines = presenter_lines(ui, item);
        let rows = item_tooltip::rows(&lines);
        let body = &ui.quick.drawn[0].body;
        assert!(body.iter().map(String::as_str).eq(rows.iter().map(|r| r.0)), "presenter and hover disagree for {id}");
        assert!(!body.iter().any(|row| row.starts_with("Item Level:")), "disabled card {id}");
        let last = *rows.last().unwrap();
        match id {
            1 => assert_eq!(last, ("Sword Class - Very Fast Attack Speed", Tint::Default)),
            2 => assert_eq!(last, ("Sword Class - Fast Attack Speed", Tint::Default)),
            3 => {
                assert_eq!((item.hover.quality, item.hover.identified), (Some(HoverQuality::Magic), Some(false)));
                assert_eq!(rows[0], ("Crystal Sword", Tint::Magic));
                assert_eq!(last, ("Unidentified", Tint::Red));
                assert!(!body.iter().any(|row| row.contains("Attack Speed")));
            }
            4 => {
                assert_eq!((item.hover.identified, item.hover.ethereal), (Some(true), Some(true)));
                assert_eq!(rows[0], ("Monarch", Tint::Socketed));
                assert_eq!(rows[5], ("Required Strength: 146", Tint::Red));
                assert_eq!(last, ("Ethereal (Cannot be Repaired), Socketed (4)", Tint::Magic));
            }
            7 => {
                assert_eq!(rows[3], ("Weapons: +50 to Attack Rating,", Tint::Default));
                assert_eq!(rows[4], ("+1 to Light Radius", Tint::Default));
                assert_eq!(rows[5], ("Armor: +15 Defense,", Tint::Default));
                assert_eq!(rows[6], ("+1 to Light Radius", Tint::Default));
                assert_eq!(rows[7], ("Helms: +15 Defense,", Tint::Default));
                assert_eq!(rows[8], ("+1 to Light Radius", Tint::Default));
                assert_eq!(rows[9], ("Shields: +15 Defense,", Tint::Default));
                assert_eq!(rows[10], ("+1 to Light Radius", Tint::Default));
            }
            11 => assert_eq!(last, ("Staff Class - Fast Attack Speed", Tint::Default)),
            _ => unreachable!(),
        }
        if check_toggle {
            let level = match id {
                4 => "Item Level: 60",
                7 => "Item Level: Unknown",
                1 | 2 | 3 | 11 => "Item Level: 30",
                _ => unreachable!(),
            };
            let retail = body.clone();
            let mut enabled = retail.clone();
            enabled.insert(1, level.to_owned());
            // No new snapshot or pointer movement between these frames.
            for (show, expected) in [(true, &enabled), (false, &retail)] {
                assert!(store.write().unwrap().set(SHOW_ITEM_LEVEL, show.into()));
                let _ = frame(&mut app);
                let ui = app.ui.as_ref().unwrap();
                check_hints(ui, id, "item level toggle", hints, &mut |why| panic!("{why}"));
                assert_eq!(&ui.quick.drawn[0].body, expected, "item {id}, show level {show}");
            }
        }
        while let Some(action) = actions.try_recv() {
            assert!(matches!(action, Action::Wire(crate::wire::commands::WireCommand::TradeUiFacts(_))), "hover {id} sent {action:?}");
        }
    }
}
