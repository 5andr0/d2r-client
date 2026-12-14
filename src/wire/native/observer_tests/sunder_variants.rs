//! Native received item and observer messages in one client. Each status is an
//! explicit server input, including while the item changes location.
use super::{ASSIGN, ID, Observer, REMOVE, ServerUnitId, WorldEvent};
use crate::live_items::tests::{F, ME};
use crate::monster_view::{ActorKey, native_hover_status};
use crate::presentation::{HoverField, Location, NameStatus, Snapshot, model, tables::Tables};
use d2_gs::d2gs::Position;
use d2_gs::d2r::Event;
use d2_gs::unit_states::StateMessage;
use d2r_assets::item_catalog::{CatalogFiles, STRING_FILES, UNIQUEITEMS};
use d2r_ui::advanced_stats_panel::{format_value, strings_en};
use d2r_ui::item_stat_lines::{self, StatSource, StatValue};
use d2r_ui::monster_target::{format_immunities_line, monster_immunities_on};

const ITEM: u32 = 17;

fn charm_code(row: u16) -> [u8; 4] {
    match row {
        401..=406 | 426 | 428..=432 => *b"cm3 ",
        427 | 433..=437 => *b"cs2 ",
        _ => panic!("unexpected Sunder row {row}"),
    }
}

// Exercise the ownerless 9C inventory placement and the owned 9D lift.
// Write both coordinates in the actual bitstream, including the last valid
// origin of a 1x3 charm in a 10x4 bag. Keep the two rolls explicit.
fn item_frame(row: u16, stats: [(u16, i32); 2], slot: Option<(u8, u8)>) -> Vec<u8> {
    let mut frame = if slot.is_some() { vec![0x9c, 4, 0, 0] } else { vec![0x9d, 5, 0, 0] };
    frame.extend(ITEM.to_le_bytes());
    if slot.is_none() {
        frame.push(0);
        frame.extend(ME.to_le_bytes());
    }
    let mut bit = 0u32;
    let mut put = |value: u32, width: u32| {
        assert!(width == 32 || value < (1 << width));
        for n in 0..width {
            if bit == 0 {
                frame.push(0);
            }
            *frame.last_mut().unwrap() |= (((value >> n) & 1) as u8) << bit;
            bit = (bit + 1) % 8;
        }
    };
    let (x, y) = slot.unwrap_or_default();
    put(F, 32);
    put(101, 10);
    put(if slot.is_some() { 0 } else { 4 }, 3);
    put(0, 4);
    put(x.into(), 4);
    put(y.into(), 4);
    put(u32::from(slot.is_some()), 3);
    put(u32::from_le_bytes(charm_code(row)), 32);
    put(0, 3);
    put(85, 7);
    put(7, 4);
    put(1, 1);
    put(2, 3);
    put(0, 1);
    put(row.into(), 12);
    for (id, value) in stats {
        put(id.into(), 9);
        match id {
            187 | 189..=193 => put(value.try_into().unwrap(), 10),
            36 | 37 | 39 | 41 | 43 | 45 => put((value + 200).try_into().unwrap(), 9),
            _ => panic!("unexpected fixture stat {id}"),
        }
    }
    put(511, 9);
    frame[2] = frame.len().try_into().unwrap();
    frame
}

#[track_caller]
fn panels(o: &Observer, tables: &Tables, active: Option<[(u16, i32); 2]>) {
    let mut expected = [10; 4];
    let mut advanced = Vec::new();
    if let Some([effect, (id, roll)]) = active {
        if let Some(slot) = [39, 43, 41, 45].iter().position(|&stat| stat == id) {
            expected[slot] += roll;
        } else {
            advanced.push((id, roll));
        }
        advanced.push(effect);
    }
    // A separate positive source in Hell keeps even the worst roll above
    // the floor. The sheet must show the exact same delta as in Normal.
    for (difficulty, base) in [(0, 10), (2, 110)] {
        let mut s = Snapshot { difficulty: Some(difficulty), expansion: Some(true), ..Default::default() };
        s.hud.class = Some(0);
        s.hud.attributes.extend([(12, 75), (39, base), (43, base), (41, base), (45, base)]);
        let w = &o.world;
        s.resistance_totals = w.resistance.totals(&s.hud.attributes, &w.items);
        s.stat_totals = w.resistance.advanced_totals(&s.hud.attributes, &w.items, s.hud.class, &w.skills);
        assert_eq!(model::character_sheet(&s, tables, &(None, None)).resistances, expected.map(Some));
        assert_eq!(model::advanced_stats(&s, tables), advanced);
    }
}

#[track_caller]
fn check_status(o: &mut Observer, key: ActorKey, expected: Option<(u8, u8)>) {
    let view = o.wire.publish_current();
    assert_eq!(native_hover_status(key, &view, o.profile.capabilities), expected);
}

#[test]
#[ignore = "requires installed D2R build 93847, immunity labels and default Advanced Stats wording; cannot run against installed 95032"]
fn native_sunder_variants_bag_cursor_and_confirmed_immunities_93847() {
    native_sunder_variants_bag_cursor_and_confirmed_immunities(93847);
}

#[test]
#[ignore = "requires installed D2R build 95032, immunity labels and default Advanced Stats wording"]
fn native_sunder_variants_bag_cursor_and_confirmed_immunities_95032() {
    native_sunder_variants_bag_cursor_and_confirmed_immunities(95032);
}

fn native_sunder_variants_bag_cursor_and_confirmed_immunities(build: u32) {
    let files = d2r_assets::gamefiles::require();
    assert_eq!(crate::native_profile::installed_profile().unwrap().build, build);
    let mut o = Observer::new("Ash", build);
    let tables = o.world.install_sunder_test_tables(files);
    o.world.apply(&WorldEvent::PlayerAssigned { id: ME, class: 0, name: b"Ash".to_vec(), position: Position { x: 120, y: 133 } });
    o.world.resistance.act_loaded();
    let states = StateMessage::All { unit_type: 0, unit_id: ME, states: vec![] };
    let frame = states.to_server_message(|s| o.world.resistance.send_width(s)).unwrap().encode();
    o.world.resistance.on_state_message(&frame);
    panels(&o, &tables, None);
    let read = |path: &str| CatalogFiles::read(files, path).unwrap();
    let names = strings_en(&String::from_utf8(read(STRING_FILES[0])).unwrap()).unwrap();
    let ui = strings_en(&String::from_utf8(read("data/local/lng/strings/ui.json")).unwrap()).unwrap();
    assert!(monster_immunities_on());
    let badge = |mask| format_immunities_line(mask, &|key| ui.get(key).cloned());
    let bytes = read(UNIQUEITEMS);
    let unique = d2_tables::table::Table::parse(UNIQUEITEMS, bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes));
    let records = unique.records();
    let desc = tables.stat_descriptions().unwrap();
    let text = tables.item_stat_text().unwrap();

    // Original, Latent and Renewed. The explicit server masks use a
    // different bit order from the HUD. A class never supplies a status.
    for (rows, effect, penalty, rolls, effect_key, negative_key, class, mon, level, wire, hud) in [
        ([401, 426, 427], 187, 43, [-81, -73, -70], "ModItemMonColdSunder", "ModStr1k", 1u16, "skeleton2", 66, 16, 2),
        ([402, 428, 433], 189, 39, [-90, -71, -70], "ModItemMonFireSunder", "ModStr1j", 19u16, "fallen1", 67, 4, 1),
        ([403, 429, 434], 190, 41, [-89, -70, -70], "ModItemMonLightSunder", "ModStr1l", 165, "cr_lancer1", 68, 8, 4),
        ([404, 430, 435], 191, 45, [-88, -72, -70], "ModItemMonPoisonSunder", "ModStr1n", 170, "sk_archer1", 68, 32, 8),
        ([405, 431, 436], 192, 36, [-20, -11, -10], "ModItemMonPhysicalSunder", "ModStr2uPercentNegative", 38, "wraith1", 75, 1, 16),
        ([406, 432, 437], 193, 37, [-65, -46, -45], "ModItemMonMagicSunder", "ModStr1m", 9, "zombie5", 77, 2, 32),
    ] {
        let mut assign = ASSIGN;
        assign[5..7].copy_from_slice(&class.to_le_bytes());
        o.receive_frame(&assign);
        let id = ServerUnitId(ID);
        let key = ActorKey { id, spawn: o.spawn() };
        assert_eq!(o.world.monsters.get(id).unwrap().class.id.as_deref(), Some(mon));
        check_status(&mut o, key, None);
        let status = |immunities: u8| Event::MonsterStatus { unit_id: ID, level, immunities }.encode().unwrap();
        o.receive_frame(&status(wire));
        let (suffix, color) = match effect {
            187 => (2, 3),
            189 => (1, 1),
            190 => (3, 9),
            191 => (4, 2),
            192 => (5, 4),
            193 => (6, 8),
            _ => unreachable!(),
        };
        let label = &ui[&format!("strScaryMonDesc{suffix}")];
        assert!(!label.trim().is_empty());
        let expected = format!("\u{ff}c{color}{label}");
        for (row, roll) in rows.into_iter().zip(rolls) {
            let stats: [(u16, i32); 2] = [(effect, 300), (penalty, roll)];
            let record = records[usize::from(row)];
            assert_eq!(unique.get(record, "*ID").parse::<u16>().unwrap(), row);
            let name = &names[unique.get(record, "index")];
            assert_eq!(unique.get(record, "code").as_bytes(), &charm_code(row)[..3]);
            assert_eq!(unique.get(record, "lvl req"), "75");
            let bound = |field: &str| unique.get(record, field).parse::<i32>().unwrap();
            assert!((bound("min2")..=bound("max2")).contains(&roll), "row {row} roll {roll}");
            let line = tables.item_modifier(effect_key).unwrap();
            assert_eq!(desc.line(effect, 300).unwrap(), line);
            let value = if penalty == 36 { -roll } else { roll };
            let negative = format_value(&tables.item_modifier(negative_key).unwrap(), value).unwrap();
            if matches!(penalty, 36 | 37) {
                assert_eq!(desc.line(penalty, roll).unwrap(), negative);
            }
            for (column, bag_row) in [(9, 1), (2, 0)] {
                o.receive_frame(&item_frame(row, stats, Some((column, bag_row))));
                let bag = o.world.items.view();
                let [shown] = bag.items.as_slice() else { panic!("expected one bag charm for row {row}") };
                assert_eq!((shown.id, shown.size), (ITEM, [1, 3]));
                assert_eq!(shown.location, Location::Bag { column, row: bag_row });
                assert_eq!(shown.hover.name, NameStatus::Final);
                assert_eq!(&shown.label, name);
                assert_eq!(shown.hover.base_name.as_deref(), Some(names["cm3"].as_str()));
                let HoverField::Value(lists) = &shown.hover.stats else { panic!("row {row} has no stats") };
                assert!(lists.complete);
                let source = StatSource::Lists {
                    stats: lists.base.iter().map(|s| StatValue { id: s.id, param: s.param, value: s.value }).collect(),
                    complete: lists.complete,
                };
                let lines = item_stat_lines::property_lines_with_level(Some(text), tables.item_skill_names(), &source, Some(75));
                assert_eq!(item_stat_lines::snapshot(Some(text), &lines), [line.clone(), negative.clone()], "row {row}");
                panels(&o, &tables, Some(stats));
                check_status(&mut o, key, Some((level, hud)));
                o.receive_frame(&status(0));
                check_status(&mut o, key, Some((level, 0)));
                let reported = native_hover_status(key, &o.wire.publish_current(), o.profile.capabilities).unwrap();
                assert_eq!(badge(reported.1), None);
                panels(&o, &tables, Some(stats));

                o.receive_frame(&item_frame(row, stats, None));
                assert_eq!(o.world.items.cursor().unwrap().id, ITEM);
                assert!(o.world.items.view().items.is_empty());
                panels(&o, &tables, None);
                check_status(&mut o, key, Some((level, 0)));
                o.receive_frame(&status(wire));
                check_status(&mut o, key, Some((level, hud)));
                let reported = native_hover_status(key, &o.wire.publish_current(), o.profile.capabilities).unwrap();
                assert_eq!(badge(reported.1).as_deref(), Some(expected.as_str()));
                panels(&o, &tables, None);
            }
            let mut remove = [0x0a, 4, 0, 0, 0, 0];
            remove[2..].copy_from_slice(&ITEM.to_le_bytes());
            o.receive_frame(&remove);
            assert!(o.world.items.get(ITEM).is_none());
            check_status(&mut o, key, Some((level, hud)));
        }
        o.receive_frame(&REMOVE);
        check_status(&mut o, key, None);
    }
}
