//! Exact installed cards for world A. Keep the English expectations independent of the packet author and presenter.
use super::super::tooltip_gpu::presenter_lines;
use super::*;
use crate::presentation::{HoverCount, HoverField, HoverQuality, NameStatus};
use d2_gs::item_commands::{ItemGuid, ItemStat};
use serde_json::{Value, json};

type Body = [(&'static str, Tint); 4];
// Act I entries 8, 234 and 118, independently of the panel's palette selection.
const UNUSABLE: [u8; 4] = [144, 0, 0, 63];
const STORED: [u8; 4] = [24, 0, 104, 63];
const HOVER: [u8; 4] = [24, 100, 8, 63];

fn rgba_unit(bytes: [u8; 4]) -> [f32; 4] {
    bytes.map(|b| f32::from(b) / 255.)
}

const LOW: Body = [
    ("Low Quality Leather Armor", Tint::Default),
    ("Defense: 10", Tint::Default),
    ("Durability: 5 of 6", Tint::Default),
    ("Required Strength: 15", Tint::Red),
];
const NORMAL: Body = [
    ("Leather Armor", Tint::Default),
    ("Defense: 15", Tint::Default),
    ("Durability: 24 of 24", Tint::Default),
    ("Required Strength: 15", Tint::Red),
];
const BROKEN: Body =
    [("Cracked Sash", Tint::Red), ("Defense: 1", Tint::Default), ("Belt Size: +4 Slots", Tint::Default), ("Durability: 0 of 3", Tint::Default)];
const REPAIRED: Body = [
    ("Cracked Sash", Tint::Default),
    ("Defense: 1", Tint::Default),
    ("Belt Size: +4 Slots", Tint::Default),
    ("Durability: 3 of 3", Tint::Default),
];
const SASH: Body = [
    ("Sash", Tint::Default),
    ("Defense: 2", Tint::Default),
    ("Belt Size: +4 Slots", Tint::Default),
    ("Durability: 12 of 12", Tint::Default),
];

/// Check the actual card as well as the presenter. DrawnCard keeps text only, so inspect each foreground
/// glyph after this card's background, including the hint block below the divider.
pub(super) fn check_card(
    ui: &mut UiState,
    point: Point,
    repaired: bool,
    list: &draw::DrawList,
    rgba: Option<&[u8]>,
    fails: &mut Vec<String>,
) -> Vec<Value> {
    let (id, body, hint) = match point {
        Point::Bag(1) => (1, LOW, DROP),
        Point::Bag(2) => (2, NORMAL, DROP),
        Point::Equipped(9) => (9, if repaired { REPAIRED } else { BROKEN }, UNEQUIP),
        Point::Equipped(10) => (10, SASH, UNEQUIP),
        _ => return vec![],
    };
    let sash_slot = if matches!(point, Point::Equipped(_)) { point_rect(ui, point) } else { None };
    let Some(item) = ui.snapshot.inventory.as_ref().and_then(|v| v.items.iter().find(|i| i.id == id)) else {
        fails.push(format!("{point:?}: missing inventory item"));
        return vec![];
    };
    let lines = presenter_lines(ui, item);
    let rows = item_tooltip::rows(&lines);
    if rows != body {
        fails.push(format!("{point:?}: presenter {rows:?}, want {body:?}"));
    }
    let hint = hint_text(&ui.overlay.assets.strings, hint);
    let [card] = ui.quick.drawn.as_slice() else {
        fails.push(format!("{point:?}: expected one card, got {}", ui.quick.drawn.len()));
        return vec![];
    };
    if ui.panel.hovered_item() != Some(id) || card.body != body.map(|(t, _)| t) || card.hints != [hint.as_str()] {
        fails.push(format!(
            "{point:?}: hovered {:?}, body {:?}, hints {:?}, want {body:?} and {hint:?}",
            ui.panel.hovered_item(),
            card.body,
            card.hints
        ));
    }
    let r = card.rect;
    // Retail 02: the card is centred against the top of the slot, leaving the full sash visible.
    if let Some(slot) = sash_slot
        && ((r.bottom() - slot.y).abs() > 0.01 || (r.center()[0] - slot.center()[0]).abs() > 0.01)
    {
        fails.push(format!("{point:?}: card {r:?} should be centred immediately above {slot:?}"));
    }
    let look = item_tooltip::Look::from_assets(&ui.overlay.assets);
    let Some(bg) = list.quads.iter().rposition(|q| matches!(q.tex, draw::Tex::White) && q.dst == r.arr() && q.tint == look.background) else {
        fails.push(format!("{point:?}: missing card background at {r:?}"));
        return vec![];
    };
    let (mut h, mut pad) = (0., [0.; 4]);
    ui.overlay.custom(&d2r_ui::ui::Input::default(), WIDTH, HEIGHT, |u| {
        h = u.line_h(&look.font);
        pad = look.padding.map(|p| u.px(p));
    });
    let mut report = Vec::new();
    for (i, (text, tint)) in body.into_iter().chain([(hint.as_str(), Tint::Substring)]).enumerate() {
        let y = r.y + pad[1] + if i < body.len() { h * i as f32 } else { item_tooltip::block_h(body.len(), h, pad) };
        let band = draw::Rect::new(r.x, y, r.w, h);
        // The installed HD font colours and Large Font Mode substringColor.
        let color = rgba_unit(match tint {
            Tint::Red => [252, 70, 70, 255],
            Tint::Default => [240, 240, 240, 255],
            Tint::Substring => [150, 128, 77, 255],
            _ => unreachable!(),
        });
        if look.color(tint) != color {
            fails.push(format!("{point:?} {text:?}: installed {tint:?} {:?}, want {color:?}", look.color(tint)));
        }
        let glyphs: Vec<_> = list.quads[bg + 1..]
            .iter()
            .filter(|q| {
                let [x, y, w, h] = q.dst;
                matches!(q.tex, draw::Tex::Glyphs)
                    && band.contains([x + w * 0.5, y + h * 0.5])
                    && !look.font.shadow.is_some_and(|(shadow, _)| shadow == q.tint)
            })
            .collect();
        let count = text.chars().filter(|c| !c.is_whitespace()).count();
        let wrong = glyphs.iter().find(|q| q.tint != color);
        if glyphs.len() != count || wrong.is_some() {
            fails.push(format!(
                "{point:?} {text:?}: {} glyphs, wrong tint {:?}, want {count} in {tint:?} {color:?}",
                glyphs.len(),
                wrong.map(|q| q.tint)
            ));
        }
        // Fully covered pixels must also survive the actual composite in this row's installed colour.
        if let Some(rgba) = rgba {
            let mut ink = 0;
            for y in band.y.ceil() as u32..band.bottom() as u32 {
                for x in band.x.ceil() as u32..band.right() as u32 {
                    if near(pixel(rgba, x as f32, y as f32), color, 3) {
                        ink += 1;
                    }
                }
            }
            if ink < 20 {
                fails.push(format!("{point:?} {text:?}: only {ink} pixels near {tint:?} {color:?}"));
            }
            report.push(json!({"text": text, "tint": format!("{tint:?}"), "rgba": color, "glyphs": glyphs.len(), "pixels": ink}));
        }
    }
    report
}

fn fill_quads(list: &draw::DrawList, rect: draw::Rect) -> Vec<(usize, &draw::Quad)> {
    list.quads.iter().enumerate().filter(|(_, q)| matches!(q.tex, draw::Tex::White) && q.dst == rect.arr()).collect()
}

fn assert_fill(list: &draw::DrawList, rect: draw::Rect, want: Option<[u8; 4]>) {
    let colors: Vec<_> = fill_quads(list, rect).iter().map(|(_, q)| q.tint).collect();
    assert_eq!(colors, want.map(rgba_unit).as_slice(), "fill at {rect:?}");
}

/// Compare against the same panel replayed without these fills. At transparent parts of the item sprite,
/// the real pixel must be the palette colour blended over the unfilled panel at 63/255. Opaque icon pixels
/// cannot prove this, so require a visible change and a substantial sample in each footprint.
pub(super) fn check_fills(
    ui: &mut UiState,
    point: Point,
    list: &draw::DrawList,
    rgba: &[u8],
    replay: impl FnOnce(&draw::DrawList, &d2r_ui::text::Atlas) -> Vec<u8>,
    fails: &mut Vec<String>,
) -> Vec<Value> {
    let hovered = [(point, HOVER)];
    let targets: &[(Point, [u8; 4])] = match point {
        Point::Nothing => &[(Point::Bag(1), UNUSABLE), (Point::Equipped(9), UNUSABLE), (Point::Bag(5), STORED)],
        Point::Equipped(9) | Point::Bag(1 | 2 | 4 | 5) => &hovered,
        _ => return vec![],
    };
    let mut probes = Vec::new();
    for &(target, bytes) in targets {
        let color = rgba_unit(bytes);
        let Some(rect) = point_rect(ui, target) else {
            fails.push(format!("missing fill footprint for {target:?}"));
            continue;
        };
        let fills = fill_quads(list, rect);
        let [(index, quad)] = fills.as_slice() else {
            fails.push(format!("{target:?}: {} fill quads at {rect:?}, want one", fills.len()));
            continue;
        };
        if quad.tint != color {
            fails.push(format!("{target:?}: fill {:?}, want {color:?} at alpha 63/255", quad.tint));
        }
        probes.push((*index, target, rect, color));
    }
    let mut unfilled = draw::DrawList::new();
    unfilled.quads.extend(list.quads.iter().enumerate().filter(|(i, _)| !probes.iter().any(|p| p.0 == *i)).map(|(_, q)| q.clone()));
    let base = replay(&unfilled, ui.overlay.glyphs());
    let mut report = Vec::new();
    for (_, target, r, color) in probes {
        let mut matched = 0;
        let mut sample = None;
        for y in r.y.ceil() as u32..r.bottom() as u32 {
            for x in r.x.ceil() as u32..r.right() as u32 {
                let before = pixel(&base, x as f32, y as f32);
                let after = pixel(rgba, x as f32, y as f32);
                let expected = [0, 1, 2].map(|c| (color[c] * 63. + f32::from(before[c]) * (192. / 255.)).round() as u8);
                if (0..3).any(|c| before[c].abs_diff(after[c]) >= 10) && (0..3).all(|c| expected[c].abs_diff(after[c]) <= 2) {
                    matched += 1;
                    sample.get_or_insert((x, y, before, expected, after));
                }
            }
        }
        if matched < 64 {
            fails.push(format!("{target:?}: only {matched} composited pixels match {color:?} at {r:?}"));
        }
        report.push(json!({"point": format!("{target:?}"), "rect": r.arr(), "rgba": color, "pixels": matched, "sample_xy_before_expected_after": sample}));
    }
    report
}

#[test]
fn installed_inferior_armor_and_broken_sash_refresh_on_hover_and_repair() {
    let w = Witness::get();
    let rules = ItemRules::load(w.files);
    let world = &worlds()[0];
    let (mut items, wire) = receipts(w, world);
    let initial = snapshot(world, &rules, &mut items, &wire);
    let inv = initial.inventory.as_ref().unwrap();
    let reqs = initial.item_requirements.as_ref().unwrap();
    for (id, code, name, quality, defense, current, max) in [
        (1, "lea", LOW[0].0, HoverQuality::Inferior, 10, 5, 6),
        (2, "lea", NORMAL[0].0, HoverQuality::Normal, 15, 24, 24),
        (9, "lbl", BROKEN[0].0, HoverQuality::Inferior, 1, 0, 3),
    ] {
        let item = inv.items.iter().find(|i| i.id == id).unwrap();
        let h = &item.hover;
        assert_eq!((item.label.as_str(), h.name, h.identified, h.quality), (name, NameStatus::Final, Some(true), Some(quality)));
        assert_eq!((h.armor_base_code.as_deref(), h.armor_base_defense), (Some(code), Some(defense)));
        assert_eq!(h.durability, HoverField::Value(HoverCount { current, max, max_final: true }));
        assert_eq!(h.broken, Some(false), "initial red sash title must follow zero durability alone");
        let mut facts = item_tooltip::ItemFacts::default();
        reqs.fill(id, &mut facts);
        assert_eq!(facts.required_strength.map(|r| (r.value, r.met)), (id != 9).then_some((15, Some(false))));
    }
    let (mut app, publisher, actions) = open_inventory(initial);
    let mut fails = Vec::new();
    let ui = app.ui.as_mut().unwrap();
    let slot = point_rect(ui, Point::Equipped(9)).unwrap();
    let stored = point_rect(ui, Point::Bag(5)).unwrap();
    ui.cursor_moved([200., 900.]);
    let out = frame(&mut app);
    assert_fill(&out.list, slot, Some(UNUSABLE));
    assert_fill(&out.list, stored, Some(STORED));
    // Same panel, consecutive hovers. No sash storage row or broken title may leak onto either armor.
    for point in [Point::Equipped(9), Point::Bag(1), Point::Bag(2), Point::Bag(5), Point::Equipped(8), Point::Equipped(9)] {
        let ui = app.ui.as_mut().unwrap();
        let rect = point_rect(ui, point).unwrap();
        ui.cursor_moved(rect.center().map(f64::from));
        let out = frame(&mut app);
        let ui = app.ui.as_mut().unwrap();
        let id = match point {
            Point::Equipped(id) | Point::Bag(id) => id,
            _ => unreachable!(),
        };
        assert_eq!(ui.panel.hovered_item(), Some(id));
        assert_fill(&out.list, rect, Some(HOVER));
        if id != 9 {
            assert_fill(&out.list, slot, Some(UNUSABLE));
        }
        if id != 5 {
            assert_fill(&out.list, stored, Some(STORED));
        }
        check_card(ui, point, false, &out.list, None, &mut fails);
    }
    // Keep the pointer stationary through 0x3E updates to the same equipped item, including the broken flag transition.
    for value in [3, 0, 3] {
        items.apply_stat(&ItemStat { item: ItemGuid(9), stat: 72, layer: 0, value });
        publisher.publish(snapshot(world, &rules, &mut items, &wire));
        let ui = app.ui.as_mut().unwrap();
        ui.accept_snapshot(app.shared.take_latest().unwrap());
        let sash = ui.snapshot.inventory.as_ref().unwrap().items.iter().find(|i| i.id == 9).unwrap();
        assert_eq!(sash.hover.broken, Some(value == 0));
        assert_eq!(sash.hover.durability, HoverField::Value(HoverCount { current: i64::from(value), max: 3, max_final: true }));
        let out = frame(&mut app);
        let ui = app.ui.as_mut().unwrap();
        check_card(ui, Point::Equipped(9), value != 0, &out.list, None, &mut fails);
        assert_fill(&out.list, slot, Some(HOVER));
    }
    app.ui.as_mut().unwrap().cursor_moved([200., 900.]);
    assert_fill(&frame(&mut app).list, slot, None);
    assert!(app.ui.as_ref().unwrap().quick.drawn.is_empty());

    // A normal worn Sash has no resting fill. Moving within its slot must not move the card.
    let normal = World {
        items: vec![(Spec { defense: Some(2), durability: (12, 12), ..spec(10, b"lbl ") }, At::Equip(BELT))],
        strength: 10,
        stash: false,
    };
    publisher.publish(publish(w, &normal, &rules));
    app.ui.as_mut().unwrap().accept_snapshot(app.shared.take_latest().unwrap());
    assert_fill(&frame(&mut app).list, slot, None);
    for cursor in [[slot.x + 1., slot.y + 1.], [slot.right() - 1., slot.bottom() - 1.]] {
        app.ui.as_mut().unwrap().cursor_moved(cursor.map(f64::from));
        let out = frame(&mut app);
        assert_fill(&out.list, slot, Some(HOVER));
        check_card(app.ui.as_mut().unwrap(), Point::Equipped(10), false, &out.list, None, &mut fails);
    }
    while let Some(action) = actions.try_recv() {
        assert!(matches!(action, Action::Wire(crate::wire::commands::WireCommand::TradeUiFacts(_))), "hover sent {action:?}");
    }
    assert!(fails.is_empty(), "{fails:#?}");
}
