//! Authored received rolls. Only the server chooses a recipe outcome or changes an immunity.
use super::{ASSIGN, FULL, NO_IMMUNITIES, Observer, WorldEvent};
use crate::cube_view;
use crate::live_items::{
    Place,
    tests::{F, ME},
};
use crate::presentation::{HoverField, HoverQuality, ItemView, Location, NameStatus, Snapshot, model, tables::Tables};
use d2_gs::d2gs::Position;
use d2_gs::unit_states::StateMessage;
use d2r_assets::item_catalog::{CatalogFiles, STRING_FILES, UNIQUEITEMS};
use d2r_ui::advanced_stats_panel::{format_value, strings_en};
use d2r_ui::horadric_cube_panel::SERVER_GRID;
use d2r_ui::item_stat_lines::{self, StatLine, StatSource, StatValue};

const ITEM: u32 = 17;
type Line = (u16, i32, &'static str);
type Stat = (u16, i32);

// Expected tooltip order is independent of stat ID order on the wire.
// Each received item has both fixed properties and one selection from each
// of the five populated groups, including the reduction after the gap.
fn rolls(row: u16, effect: Line, penalty: Line, pierce: Line, other: Line) -> [[Line; 7]; 2] {
    let reduction = (34, 10, "ModStr2u");
    // Flat reduction and physical damage received tie on priority. ID 34 wins.
    let [a, b] = if row == 436 { [reduction, penalty] } else { [penalty, reduction] };
    let first = [effect, (99, 24, "ModStr4p"), pierce, (9, 49, "ModStr1e"), a, b, (80, 19, "ModStr1x")];
    let second = match row {
        436 => [effect, other, (0, 3, "Moditem2allattrib"), (9, 34, "ModStr1e"), (34, 9, "ModStr2u"), penalty, (79, 24, "ModStr1w")],
        437 => [effect, (96, 6, "ModStr4s"), other, (9, 72, "ModStr1e"), penalty, (35, 9, "ModStr2t"), (80, 14, "ModStr1x")],
        _ => [effect, (99, 16, "ModStr4p"), other, (7, 53, "ModStr1u"), penalty, (35, 5, "ModStr2t"), (80, 17, "ModStr1x")],
    };
    [first, second]
}

fn members(id: u16) -> Vec<u16> {
    match id {
        0 => vec![0, 1, 2, 3],
        17 => vec![17, 18],
        _ => vec![id],
    }
}

// 9C PutInContainer and 9D RemoveFromContainer. The lift keeps the source
// coordinates but changes the mode and includes the player's owner field.
fn frame(row: u16, stats: &[Stat], source: Place, lift: bool) -> Vec<u8> {
    let (page, x, y) = match source {
        Place::Cube { x, y } => (4, x, y),
        Place::Bag { x, y } => (1, x, y),
        _ => unreachable!(),
    };
    let mut bytes = if lift { vec![0x9d, 5, 0, 0] } else { vec![0x9c, 4, 0, 0] };
    bytes.extend(ITEM.to_le_bytes());
    if lift {
        bytes.push(0);
        bytes.extend(ME.to_le_bytes());
    }
    let mut bit = 0u32;
    let mut put = |v: u32, width: u32| {
        assert!(width == 32 || v < 1 << width);
        for n in 0..width {
            if bit == 0 {
                bytes.push(0);
            }
            *bytes.last_mut().unwrap() |= (((v >> n) & 1) as u8) << bit;
            bit = (bit + 1) % 8;
        }
    };
    put(F, 32);
    put(101, 10);
    put(if lift { 4 } else { 0 }, 3);
    put(0, 4);
    put(x.into(), 4);
    put(y.into(), 4);
    put(page, 3);
    put(u32::from_le_bytes(*b"cs2 "), 32);
    put(0, 3);
    put(75, 7);
    put(7, 4);
    put(1, 1);
    put(2, 3);
    put(0, 1);
    put(row.into(), 12);
    for &(id, value) in stats {
        // Enhanced Damage stores both values under a single leading ID.
        if id != 18 {
            put(id.into(), 9);
        }
        let (width, bias) = match id {
            0 | 9 => (8, 32),
            1..=3 => (7, 32),
            7 => (9, 32),
            17 | 18 => (9, 0),
            34 | 35 => (6, 0),
            36 | 37 | 39 | 41 | 43 | 45 => (9, 200),
            79 => (9, 100),
            80 => (8, 100),
            96 | 99 => (7, 20),
            187 | 189..=193 => (10, 0),
            329..=332 | 357 => (9, 50),
            333..=336 | 358 | 366 => (8, 0),
            _ => panic!("unexpected stat {id}"),
        };
        put((value + bias).try_into().unwrap(), width);
    }
    put(511, 9);
    bytes[2] = bytes.len().try_into().unwrap();
    bytes
}

#[track_caller]
fn tooltip(item: &ItemView, tables: &Tables, title: &str, base: &str, stats: &[Stat], expected: &[Line; 7]) {
    assert_eq!((item.id, item.size), (ITEM, [1, 3]));
    assert_eq!(item.hover.name, NameStatus::Final);
    assert_eq!(item.hover.identified, Some(true));
    assert_eq!(item.label, title);
    assert_eq!(item.hover.quality, Some(HoverQuality::Unique));
    assert_eq!(item.hover.base_code.as_deref(), Some("cs2"));
    assert_eq!(item.hover.base_name.as_deref(), Some(base));
    let HoverField::Value(lists) = &item.hover.stats else { panic!("missing stats on {title}") };
    assert!(lists.complete && lists.sets.is_empty() && lists.runeword.is_empty());
    let decoded: Vec<_> = lists.base.iter().map(|s| (s.id, s.param, s.value)).collect();
    assert_eq!(decoded, stats.iter().map(|&(id, v)| (id, 0, i64::from(v))).collect::<Vec<_>>(), "{title}");
    let source =
        StatSource::Lists { stats: decoded.into_iter().map(|(id, param, value)| StatValue { id, param, value }).collect(), complete: lists.complete };
    let actual = item_stat_lines::property_lines_with_level(tables.item_stat_text(), tables.item_skill_names(), &source, Some(75));
    let wanted = expected.map(|(id, value, key)| {
        let template = tables.item_modifier(key).unwrap();
        let text = format_value(&template, if id == 36 { -value } else { value }).unwrap();
        StatLine::Text { ids: members(id), text }
    });
    assert_eq!(actual, wanted, "{title}");
}

#[track_caller]
fn panels(o: &Observer, tables: &Tables, level: u32, active: &[Stat]) {
    let mut s = Snapshot { difficulty: Some(0), expansion: Some(true), ..Default::default() };
    s.hud.class = Some(0);
    s.hud.attributes.extend([(12, level), (39, 10), (43, 10), (41, 10), (45, 10)]);
    let w = &o.world;
    s.resistance_totals = w.resistance.totals(&s.hud.attributes, &w.items);
    s.stat_totals = w.resistance.advanced_totals(&s.hud.attributes, &w.items, s.hud.class, &w.skills);
    let mut sheet = [10; 4];
    let mut advanced = Vec::new();
    for &(id, value) in active {
        if let Some(slot) = [39, 43, 41, 45].iter().position(|&s| s == id) {
            sheet[slot] += value;
        } else if id >= 34 {
            // Primary attributes, fixed-point vitals and the outgoing damage
            // operations are not independent rows on this panel.
            advanced.push((id, value));
        }
    }
    assert_eq!(model::character_sheet(&s, tables, &(None, None)).resistances, sheet.map(Some));
    assert_eq!(model::advanced_stats(&s, tables), advanced, "level {level}, active stats {active:?}");
}

#[test]
#[ignore = "requires installed build 93847 data and default Advanced Stats wording; cannot run against installed 95032"]
fn renewed_sunder_cube_rolls_and_bag_activation_93847() {
    renewed_sunder_cube_rolls_and_bag_activation(93847);
}

#[test]
#[ignore = "requires installed 95032 data and default Advanced Stats wording"]
fn renewed_sunder_cube_rolls_and_bag_activation_95032() {
    renewed_sunder_cube_rolls_and_bag_activation(95032);
}

fn renewed_sunder_cube_rolls_and_bag_activation(build: u32) {
    let files = d2r_assets::gamefiles::require();
    assert_eq!(crate::native_profile::installed_profile().unwrap().build, build);
    let mut o = Observer::new("Ash", build);
    let tables = o.world.install_sunder_test_tables(files);
    o.world.apply(&WorldEvent::PlayerAssigned { id: ME, class: 0, name: b"Ash".to_vec(), position: Position { x: 120, y: 133 } });
    o.world.resistance.act_loaded();
    let states = StateMessage::All { unit_type: 0, unit_id: ME, states: vec![] };
    let all = states.to_server_message(|s| o.world.resistance.send_width(s)).unwrap().encode();
    o.world.resistance.on_state_message(&all);
    let names = strings_en(&String::from_utf8(CatalogFiles::read(files, STRING_FILES[0]).unwrap()).unwrap()).unwrap();
    let bytes = CatalogFiles::read(files, UNIQUEITEMS).unwrap();
    let unique = d2_tables::table::Table::parse(UNIQUEITEMS, bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes));
    let records = unique.records();
    o.receive_frame(&ASSIGN);
    let spawn = o.spawn();
    assert_eq!(o.status(), None);
    o.receive_frame(&FULL);
    let cube = Place::Cube { x: 0, y: 0 };
    let bag = Place::Bag { x: 9, y: 1 };

    for (row, effect, penalty, pierce, other) in [
        (427u16, (187, 300, "ModItemMonColdSunder"), (43, -70, "ModStr1k"), (335, 8, "Moditemenrescoldsk"), (331, 12, "ModitemdamColdsk")),
        (433, (189, 300, "ModItemMonFireSunder"), (39, -70, "ModStr1j"), (333, 8, "Moditemenresfiresk"), (329, 12, "ModitemdamFiresk")),
        (434, (190, 300, "ModItemMonLightSunder"), (41, -70, "ModStr1l"), (334, 8, "Moditemenresltngsk"), (330, 12, "ModitemdamLtngsk")),
        (435, (191, 300, "ModItemMonPoisonSunder"), (45, -70, "ModStr1n"), (336, 8, "Moditemenrespoissk"), (332, 12, "ModitemdamPoissk")),
        (
            436,
            (192, 300, "ModItemMonPhysicalSunder"),
            (36, -10, "ModStr2uPercentNegative"),
            (366, 8, "ModStrDamPierce"),
            (17, 97, "strModEnhancedDamage"),
        ),
        (437, (193, 300, "ModItemMonMagicSunder"), (37, -45, "ModStr1m"), (358, 8, "ModStrMagPierce"), (357, 14, "ModStrMagMastery")),
    ] {
        let record = records[usize::from(row)];
        assert_eq!(unique.get(record, "*ID").parse::<u16>().unwrap(), row);
        assert_eq!(unique.get(record, "code"), "cs2");
        assert_eq!(unique.get(record, "lvl req"), "75");
        assert_eq!(unique.get(record, "carry1"), "1004");
        let title = &names[unique.get(record, "index")];
        for expected in rolls(row, effect, penalty, pierce, other) {
            let mut stats: Vec<_> = expected.iter().flat_map(|&(id, v, _)| members(id).into_iter().map(move |s| (s, v))).collect();
            stats.sort_unstable();
            o.receive_frame(&frame(row, &stats, cube, false));
            assert_eq!(o.world.items.get(ITEM).unwrap().place, cube);
            assert!(o.world.items.view().items.is_empty());
            let view = cube_view::build(&mut o.world.items, SERVER_GRID);
            let [item] = view.items.as_slice() else { panic!("expected one cube output for {row}") };
            tooltip(item, &tables, title, &names["cm3"], &stats, &expected);
            panels(&o, &tables, 75, &[]);
            assert_eq!(o.status(), Some((spawn, 91, 0x3f)));

            o.receive_frame(&frame(row, &stats, cube, true));
            assert_eq!(o.world.items.cursor().unwrap().id, ITEM);
            assert!(cube_view::build(&mut o.world.items, SERVER_GRID).items.is_empty());
            panels(&o, &tables, 75, &[]);
            assert_eq!(o.status(), Some((spawn, 91, 0x3f)));
            o.receive_frame(&frame(row, &stats, bag, false));
            let inventory = o.world.items.view();
            let [shown] = inventory.items.as_slice() else { panic!("expected one bag item for {row}") };
            assert_eq!(shown.location, Location::Bag { column: 9, row: 1 });
            tooltip(shown, &tables, title, &names["cm3"], &stats, &expected);
            panels(&o, &tables, 74, &[]);
            panels(&o, &tables, 75, &stats);
            assert_eq!(o.status(), Some((spawn, 91, 0x3f)));
            o.receive_frame(&NO_IMMUNITIES);
            assert_eq!(o.status(), Some((spawn, 91, 0)));
            panels(&o, &tables, 75, &stats);

            o.receive_frame(&frame(row, &stats, bag, true));
            assert_eq!(o.world.items.cursor().unwrap().id, ITEM);
            assert!(o.world.items.view().items.is_empty());
            panels(&o, &tables, 75, &[]);
            assert_eq!(o.status(), Some((spawn, 91, 0)));
            o.receive_frame(&FULL);
            // Reuse the item GUID on the next receipt with a different roll.
            let mut remove = [0x0a, 4, 0, 0, 0, 0];
            remove[2..].copy_from_slice(&ITEM.to_le_bytes());
            o.receive_frame(&remove);
            assert!(o.world.items.get(ITEM).is_none());
            assert_eq!(o.status(), Some((spawn, 91, 0x3f)));
        }
    }
}
