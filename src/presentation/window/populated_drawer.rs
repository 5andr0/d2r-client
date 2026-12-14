// CPU composition of the installed drawer and Inventory using synthetic published totals.
#[test]
#[ignore = "dedicated native 95032 process, installed English tables and UI, default wording and wrap"]
fn installed_95032_populated_drawer_two_extents() {
    use crate::presentation::{Snapshot, model, tables::Tables};
    use d2r_ui::draw::{DrawList, Quad, raster};
    use d2r_ui::inventory::{InventoryLayout, InventoryPanel, PanelFrame, Variant, panel_rect};
    use d2r_ui::panel_slots::{
        Decision, KeepReason, OpenPanel, PanelKind, PanelSlots, Unresolved, borders::PanelBorders, layout_width,
    };
    use d2r_ui::skill_tree_panel::game_wrap_lines;
    use d2r_ui::text::VAlign;

    // The ruleset and compiled stat columns are process-wide. Only select the
    // native profile in this test's own process, before any table reader runs.
    let module = module_path!().split_once("::").unwrap().1;
    let case = format!("{module}::installed_95032_populated_drawer_two_extents");
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(
        args,
        ["realm", "--ignored", "--exact", "--test-threads=1", "--nocapture", case.as_str(), "--", "--d2r"]
    );
    crate::ruleset::startup_args().unwrap();
    d2r_assets::gamefiles::require();
    crate::ruleset::bind_installed_profile().unwrap();
    assert_eq!(crate::ruleset::d2r_profile().build, 95032);

    type Row = (u16, i32);
    const COLD: &[Row] = &[(187, 300)];
    // First cold roll in wire/native/observer_tests/sunder_rolled.rs (row 427).
    const ROLLED: &[Row] = &[(34, 10), (80, 19), (99, 24), (187, 300), (335, 8)];
    const WORDING: &[Row] = &[(80, 149), (105, 125)];

    // Render only the first five rows plus their gutters. The layout and the draw list
    // are always computed at the full output size. Integer translation preserves pixel centers.
    struct Area {
        origin: [u32; 2],
        w: u32,
        h: u32,
    }

    impl Area {
        fn pixels<'a>(&self, atlas: &d2r_ui::text::Atlas, quads: impl Iterator<Item = &'a Quad>) -> Vec<u8> {
            self.on_background(atlas, quads, 0)
        }

        fn on_background<'a>(&self, atlas: &d2r_ui::text::Atlas, quads: impl Iterator<Item = &'a Quad>, fill: u8) -> Vec<u8> {
            let mut list = DrawList::new();
            for q in quads {
                let mut q = q.clone();
                q.dst[0] -= self.origin[0] as f32;
                q.dst[1] -= self.origin[1] as f32;
                if q.dst[0] < self.w as f32 && q.dst[1] < self.h as f32 && q.dst[0] + q.dst[2] > 0. && q.dst[1] + q.dst[3] > 0. {
                    list.quads.push(q);
                }
            }
            let mut pixels = vec![fill; (self.w * self.h * 4) as usize];
            raster(&list, atlas, &mut pixels, self.w, self.h);
            pixels
        }

        fn point(&self, i: usize) -> [f32; 2] {
            let i = i as u32;
            [(self.origin[0] + i % self.w) as f32 + 0.5, (self.origin[1] + i / self.w) as f32 + 0.5]
        }
    }

    // Independently lay out the unshadowed installed strings without a list clip.
    // Compare each line with the actual foreground quads, including atlas identity.
    fn check_rows(
        ui: &mut Ui<'_>,
        area: &Area,
        layout: &AdvancedStatsLayout,
        descs: &StatDescriptions,
        rows: &[Row],
        painted: &[Quad],
        list: Rect,
    ) {
        let s = ui.scale;
        let mut style = layout.stat_text.style;
        style.shadow = None;
        style.v = VAlign::Center;
        let mut actual = painted.iter().filter(|q| {
            matches!(q.tex, Tex::Glyphs) && q.tint == style.color && q.dst[1] + q.dst[3] > list.y && q.dst[1] < list.bottom()
        });
        let mut previous: Option<u32> = None;
        for (i, &(id, value)) in rows.iter().enumerate() {
            let label = descs.line(id, value).expect("missing installed row");
            let cell_y = list.y + layout.row_pitch() * s * i as f32 + layout.row.y * s;
            let cell_h = layout.row.h * s;
            let x = list.x + layout.row.x * s + layout.stat_text.rect.x * s;
            let width = layout.stat_text.rect.w * s;
            let parts = game_wrap_lines(ui, &label, &style, width);
            assert!(!parts.is_empty());
            assert_eq!(parts.join(" "), label.split_whitespace().collect::<Vec<_>>().join(" "));
            let line_h = ui.line_h(&style);
            let top = cell_y + (cell_h - line_h * parts.len() as f32) * 0.5;
            for (k, part) in parts.iter().enumerate() {
                let mut expected = DrawList::new();
                let rect = Rect::new(x, top + k as f32 * line_h, width, line_h);
                ui.fonts.draw(&mut expected, part, &style, rect, s);
                assert!(!expected.quads.is_empty(), "blank line {part}");
                let mut ink = Vec::new();
                for want in &expected.quads {
                    let got = actual.next().unwrap_or_else(|| panic!("missing glyph in {part}"));
                    assert_eq!((got.src, got.dst), (want.src, want.dst), "clipped or misplaced glyph in {part}");
                    ink.push(got);
                }
                let mask = area.pixels(&ui.fonts.atlas, ink.into_iter());
                let mut first = u32::MAX;
                let mut last = 0;
                for (j, p) in mask.chunks_exact(4).enumerate().filter(|(_, p)| p[3] >= 128) {
                    let [px, py] = area.point(j);
                    assert!(
                        px >= x && px < x + width && py >= cell_y && py < cell_y + cell_h,
                        "ink outside cell {id} at {px},{py}, alpha {}",
                        p[3]
                    );
                    first = first.min(py as u32);
                    last = last.max(py as u32);
                }
                assert!(first <= last, "no visible glyphs for {id} {part}");
                if let Some(end) = previous {
                    assert!(first > end + 1, "touching line or row at {id} y={first}, previous end={end}");
                }
                eprintln!("drawer row={id} value={value} line={k} y={first}..={last} {part:?}");
                previous = Some(last);
            }
        }
        assert!(actual.next().is_none(), "unexpected foreground beyond the supplied rows");
    }

    for key in ["D2R_ADV_STATS_PARSE", "D2R_ADV_STATS_WRAP"] {
        assert!(!std::env::var(key).is_ok_and(|s| s.trim() == "0"), "{key} disabled");
    }
    let tables = Tables::load(&GameReader::new().unwrap());
    let descs = tables.stat_descriptions().expect("installed stat descriptions");
    // Native compiled row identity and wording from the installed Sunder fixture.
    assert_eq!(descs.get(212).unwrap().stat, "passive_mastery_gethit_rate");
    assert_eq!(descs.get(213).unwrap().stat, "passive_mastery_attack_speed");
    assert_eq!(descs.line(187, 300).unwrap(), tables.item_modifier("ModItemMonColdSunder").unwrap());
    assert_eq!(
        descs.line(335, 8).unwrap(),
        d2r_ui::advanced_stats_panel::format_value(&tables.item_modifier("Moditemenrescoldsk").unwrap(), 8).unwrap()
    );
    assert_eq!(descs.line(80, 149).as_deref(), Some("149% Better Chance of Getting Magic Items"));
    assert_eq!(descs.line(105, 125).as_deref(), Some("+125% Faster Cast Rate"));

    // Published total fixtures, not a save, an equipped-character claim or a protocol replay.
    // The sheet-only Cold penalty and fixed-point vitals must not become additional cells.
    let mut overlay = overlay(false);
    let (slots, _) = PanelSlots::load(&overlay.assets);
    for extent @ [w, h] in [[1600, 1080], [1680, 945]] {
        let width = layout_width(w as f32, h as f32);
        let decide = |opening, kind| slots.decide_one(opening, OpenPanel { kind, modal: false }, width);
        use PanelKind::{AdvancedStats, Character, Inventory};
        assert_eq!(decide(Inventory, AdvancedStats), Decision::Unresolved(Unresolved::CompanionFollowsOwner));
        assert_eq!(
            decide(AdvancedStats, Inventory),
            if slots.place(AdvancedStats).unwrap().overlaps(slots.place(Inventory).unwrap(), width) {
                Decision::Unresolved(Unresolved::Overlap)
            } else {
                Decision::Keep(KeepReason::Separate)
            }
        );
        // The hand opens the owner first. It does not call make_room(AdvancedStats).
        for (opening, open) in [(Character, Inventory), (Inventory, Character)] {
            assert_eq!(decide(opening, open), Decision::Keep(KeepReason::Separate));
        }
        let mut normal = Vec::new();
        for (stage, large) in [("normal", false), ("large", true), ("restored", false)] {
            overlay.assets.set_large_font(large);
            assert_eq!(overlay.assets.large_font(), large);
            let char_layout = CharacterPanelLayout::load(&overlay.assets).unwrap();
            let drawer = AdvancedStatsLayout::load(&overlay.assets).unwrap();
            let bag = InventoryLayout::load(&overlay.assets, Variant::Expansion).unwrap();
            let borders = PanelBorders::load(&overlay.assets);
            let (list, inventory) = frame(&mut overlay, extent, Input::default(), |ui| {
                let origin = AdvancedStatsPanel::origin(ui, &drawer);
                (layout_rect(origin, drawer.list, ui.scale), panel_rect(ui, &bag))
            });
            let pitch = drawer.row_pitch() * output_scale(extent);
            let joint = list.intersect(&inventory);
            assert!(list.w > 0. && list.h >= pitch * 5. && pitch > 0. && inventory.w > 0.);
            // Same two coverage controls as installed_character_advanced_routes_covered_input_to_inventory.
            // Use this profile's panel rectangles and row pitch for all pixel measurements.
            assert_eq!(joint.w > 0. && joint.h > 0., w == 1600);
            let left = list.x.floor() as u32;
            let top = list.y.floor() as u32;
            let area = Area {
                origin: [left, top],
                w: list.right().max(inventory.x + 48.).ceil() as u32 - left,
                h: (list.y + 6. * pitch).ceil() as u32 - top,
            };
            assert!(left + area.w <= w && top + area.h <= h);
            eprintln!("drawer {extent:?} {stage} list={list:?} inventory={inventory:?} joint={joint:?}");

            for (index, (case, expected)) in [("cold", COLD), ("rolled", ROLLED), ("wording", WORDING)].into_iter().enumerate() {
                let mut snap = Snapshot { stat_totals: expected.to_vec(), expansion: Some(true), difficulty: Some(0), ..Default::default() };
                match case {
                    "cold" => snap.stat_totals.push((43, -81)),
                    "rolled" => snap.stat_totals.extend([(9, 49), (43, -70)]),
                    _ => {}
                }
                snap.stat_totals.sort_unstable();
                let rows = model::advanced_stats(&snap, &tables);
                assert_eq!(rows.as_slice(), expected);
                let mut character = CharacterPanel::default();
                let mut advanced = AdvancedStatsPanel::default();
                let mut panel = InventoryPanel::default();
                let parts = model::InventoryParts::new(None);
                let inv = parts.inventory();
                let published = PanelFrame { inventory: &inv, gold: None, weapon_set: None };
                let hands = (None, None);
                let sheet = model::character_sheet(&snap, &tables, &hands);
                // Snapshot both the true pixels and the same composition without drawer glyphs.
                // This subtracts row art, shadows from other panels and the inventory itself.
                // Drive one transition per frame. A held frame must not re-open
                // the drawer or reset a panel to its expected state.
                enum Step { CharacterOpen, CharacterClose, BagOpen, BagClose, Toggle, Hold }
                use Step::*;
                let mut bag_limits = None;
                let mut shot = |step: Step, expected: (bool, bool, bool), stats: &[Row], inspect: bool| {
                    let toggle = match step {
                        CharacterOpen => { character.set_open(true); false }
                        CharacterClose => { character.set_open(false); false }
                        BagOpen => { panel.set_open(true); false }
                        BagClose => { panel.set_open(false); false }
                        Toggle => true,
                        Hold => false,
                    };
                    let show = character.is_open();
                    let bag_open = panel.is_open();
                    let mut range = 0..0;
                    let mut bag_range = 0..0;
                    let out = overlay.custom(&Input::default(), w, h, |ui| {
                        if let Some(b) = &borders {
                            let _ = b.draw(ui, [show, bag_open]);
                        }
                        with_character_pointer(ui, false, &mut character, &mut advanced, |ui, owner, child| {
                            let event = owner.draw(ui, &char_layout, &sheet);
                            assert!(event.is_none());
                            child.follow(toggle.then_some(PanelAction::ToggleAdvancedStats), owner.is_open());
                            let start = ui.list.quads.len();
                            super::with_advanced_pointer(ui, bag_open.then_some(inventory), child, |ui, child| {
                                assert!(child.draw(ui, &drawer, descs, stats).is_none());
                            });
                            range = start..ui.list.quads.len();
                            assert_eq!(!range.is_empty(), expected.1, "hidden drawer submitted art or visible drawer missing");
                            if inspect {
                                let glyphs = ui.list.quads[range.clone()].to_vec();
                                check_rows(ui, &area, &drawer, descs, stats, &glyphs, list);
                            }
                        });
                        let start = ui.list.quads.len();
                        assert!(panel.draw(ui, &bag, &published).is_none());
                        bag_range = start..ui.list.quads.len();
                        assert_eq!(bag_open, ui.list.quads[start..].iter().any(|q| matches!(q.tex, Tex::Sheet(_))));
                        assert_eq!((character.is_open(), advanced.is_open(), panel.is_open()), expected);
                    });
                    let atlas = &overlay.fonts.atlas;
                    let quads = &out.list.quads;
                    if !show && bag_open && bag_limits.is_none() {
                        // Only Inventory quads, excluding the holders behind the character.
                        // Equal results over black/transparent and white/opaque mean that
                        // this pixel is independent of every underlying drawer colour.
                        bag_limits = Some([0, 255].map(|fill| {
                            area.on_background(atlas, quads[bag_range.clone()].iter(), fill)
                        }));
                    }
                    let image = area.pixels(atlas, quads.iter());
                    let clean = area.pixels(
                        atlas,
                        quads
                            .iter()
                            .enumerate()
                            .filter_map(|(i, q)| (!(range.contains(&i) && matches!(q.tex, Tex::Glyphs))).then_some(q)),
                    );
                    let mask = area.pixels(
                        atlas,
                        quads[range].iter().filter(|q| matches!(q.tex, Tex::Glyphs) && q.tint == drawer.stat_text.style.color),
                    );
                    (image, clean, mask)
                };

                let owner = (true, false, false);
                let open = (true, true, false);
                let both = (true, true, true);
                let pair = (true, false, true);
                let bag_only = (false, false, true);
                let closed = shot(CharacterOpen, owner, &rows, false);
                let empty = shot(Toggle, open, &[], true);
                assert!(empty.0 == empty.1, "empty list contains ink");
                let plain = shot(Hold, open, &rows, true);
                assert!(plain.0 != empty.0 && plain.0 != plain.1, "missing visible rows");
                let together = shot(BagOpen, both, &rows, true);
                assert!(shot(Hold, both, &rows, false) == together, "inventory second changed while held");
                let cleared = shot(Hold, both, &[], true);
                assert!(cleared.0 == cleared.1 && cleared.2.iter().all(|&b| b == 0), "empty update retained text");
                assert!(shot(Hold, both, &rows, true) == together, "repeated totals duplicated or lost a row");
                assert!(shot(BagClose, open, &rows, false) == plain, "inventory second recovery");
                assert!(shot(CharacterClose, (false, false, false), &rows, false).2.iter().all(|&b| b == 0));
                let alone = shot(BagOpen, bag_only, &rows, false);
                assert!(alone.0.chunks_exact(4).any(|p| p[3] == 255), "inventory has no opaque art");
                let no_drawer = shot(CharacterOpen, pair, &rows, false);
                let reverse = shot(Toggle, both, &rows, true);
                assert!(shot(Hold, both, &rows, false) == reverse, "drawer second changed while held");
                assert!(reverse == together, "opening order changed the composite");
                assert!(plain.2 == together.2, "inventory changed the submitted glyphs");
                assert!(shot(Toggle, pair, &rows, false) == no_drawer, "drawer toggle left stale ink");
                assert!(shot(Toggle, both, &rows, false) == together, "drawer reopen duplicated or lost ink");
                assert!(shot(CharacterClose, bag_only, &rows, false) == alone, "closing owner disturbed Inventory");
                assert!(shot(CharacterOpen, pair, &rows, false) == no_drawer, "owner reopen resurrected drawer");
                assert!(shot(Toggle, both, &rows, false) == together);
                assert!(shot(BagClose, open, &rows, false) == plain, "drawer second recovery");
                assert!(shot(Toggle, owner, &rows, false) == closed, "owner-only recovery");
                let [dark, light] = bag_limits.unwrap();
                let mut covered_ink = 0;
                let (mut ink, mut risk, mut changed, mut lost, mut replaced, mut outside, mut drift) = (0, 0, 0, 0, 0, 0, 0);
                for (i, glyph) in plain.2.chunks_exact(4).enumerate() {
                    let p = area.point(i);
                    if !list.contains(p) {
                        continue;
                    }
                    let at = i * 4..i * 4 + 4;
                    let before = &plain.0[at.clone()];
                    let after = &together.0[at.clone()];
                    let bag_pixel = &alone.0[at.clone()];
                    if before != after && !joint.contains(p) {
                        outside += 1;
                        if bag_pixel[3] == 0 {
                            drift += 1;
                        }
                    }
                    if glyph[3] < 128 || before == &plain.1[at.clone()] {
                        continue;
                    }
                    ink += 1;
                    if joint.contains(p) {
                        risk += 1;
                        let over_dark = &dark[at.clone()];
                        if over_dark == &light[at.clone()] {
                            covered_ink += 1;
                            assert_eq!(after, over_dark, "Inventory did not cover drawer ink at {p:?}");
                            assert_eq!(after, &together.1[at.clone()], "underlying glyph leaked at {p:?}");
                        }
                    }
                    if before != after {
                        changed += 1;
                    }
                    if after == &together.1[at] {
                        lost += 1;
                        if after == bag_pixel {
                            replaced += 1;
                        }
                    }
                }
                eprintln!(
                    "drawer {extent:?} {stage} {case} both orders stable, recovered, ink={ink} joint={risk} changed={changed} lost={lost} inventory_match={replaced} outside_joint={outside} unexplained_drift={drift} fully_covered_ink={covered_ink}"
                );
                assert!(ink > 0 && drift == 0);
                assert!(ink > lost, "no drawer ink remained visible");
                if w == 1600 {
                    assert!(covered_ink > 0 && lost >= covered_ink, "narrow control did not exercise opaque coverage");
                }
                if w == 1680 {
                    assert_eq!((risk, changed, lost), (0, 0, 0), "clear control");
                }
                if stage == "normal" {
                    normal.push((plain, together));
                } else if stage == "restored" {
                    assert!(normal[index] == (plain, together), "{case} did not restore its normal pixels");
                }
            }
        }
    }
}
