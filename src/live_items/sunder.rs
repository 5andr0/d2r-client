//! Native Sunder Charm and Colossal Jewel identity on short item updates. The installed catalog resolves
//! the localized title and the regular stat formatter words the received modifiers.
//! A unique row alone never supplies a roll or indicates an active player effect.

use super::{ItemCode, ItemFlags, ItemQuality, LiveItem, WireRow};

/// Called only when no new row was decoded and the quality is unchanged. A move
/// can keep the previous name, but a newly unidentified charm or jewel must lose it.
pub(super) fn retained_row(previous: &LiveItem, flags: Option<ItemFlags>, native: bool) -> WireRow {
    let row = previous.quality_row;
    if native
        && previous.quality == Some(ItemQuality::Unique)
        && flags.is_some_and(|f| !f.identified())
        && matches!(
            (previous.code.as_ref().map(ItemCode::as_str), row),
            (Some("cm3"), WireRow::Row(401..=406 | 426 | 428..=432))
                | (Some("cs2"), WireRow::Row(427 | 433..=437))
                | (Some("cjw"), WireRow::Row(420..=425))
        )
    {
        WireRow::NotSent
    } else {
        row
    }
}

#[cfg(test)]
mod tests {
    use super::retained_row;
    use crate::classic_tables::{ClassicFiles, TableView};
    use crate::live_items::tests::{F, ME, owned};
    use crate::live_items::{
        HoverField, HoverStat, ItemAction, ItemCatalog, ItemCode, ItemFlags, ItemPacket, ItemQuality, LiveItems, Location, NameStatus,
        WireRow,
    };
    use crate::server_stats::ServerColumns;
    use d2_items::items::decode_item_bits;
    use d2r_assets::item_catalog::{CatalogFiles, STRING_FILES, UNIQUEITEMS};
    use d2r_ui::advanced_stats_panel::{ITEM_MODIFIERS, format_value, strings_en};
    use d2r_ui::item_stat_lines::{self, SkillNames, StatSource, StatText, StatValue};
    use std::sync::Arc;

    // Authored owned item in the bag, with the native scalar save widths.
    // No implicit modifiers, even for a renewed charm.
    fn packet(code: &[u8; 4], row: Option<u16>, stats: &[HoverStat]) -> ItemPacket {
        let mut bytes = Vec::<u8>::new();
        let mut pos = 0usize;
        let mut put = |value: u32, width: usize| {
            for bit in 0..width {
                if pos % 8 == 0 {
                    bytes.push(0u8);
                }
                bytes[pos / 8] |= (((value >> bit) & 1) as u8) << (pos % 8);
                pos += 1;
            }
        };
        put(if row.is_some() { F } else { F & !ItemFlags::IDENTIFIED }, 32);
        put(101, 10);
        put(0, 3 + 4 + 4 + 4);
        put(1, 3);
        put(u32::from_le_bytes(*code), 32);
        put(0, 3);
        put(83, 7);
        put(7, 4);
        put(1, 1);
        put(2, 3);
        put(0, 1);
        if let Some(row) = row {
            put(u32::from(row), 12);
            for stat in stats {
                put(u32::from(stat.id), 9);
                match stat.id {
                    36 | 37 | 39 | 41 | 43 | 45 => put((stat.value + 200) as u32, 9),
                    187 | 189..=193 => put(stat.value as u32, 10),
                    _ => panic!("unexpected fixture stat {stat:?}"),
                }
            }
            put(511, 9);
        }
        owned(ItemAction::PutInContainer, 10, (0, ME), decode_item_bits(&bytes))
    }

    #[test]
    fn native_sunder_short_updates_only_forget_unidentified_native_sunders() {
        let mut live = LiveItems::with_server_columns(None, &ServerColumns::Installed);
        live.set_player(ME);
        live.apply(&packet(b"cm3 ", Some(401), &[]));
        let mut item = live.get(10).unwrap().clone();
        assert_eq!(item.quality, Some(ItemQuality::Unique));
        assert_eq!(item.quality_row, WireRow::Row(401));
        let hidden = Some(ItemFlags(F & !ItemFlags::IDENTIFIED));
        for (code, row, sunder) in [
            ("cm3", 401, true),
            ("cm3", 426, true),
            ("cs2", 427, true),
            ("cm3", 359, false),
            ("cs2", 426, false),
            ("cm3", 427, false),
            ("cs2", 438, false),
            ("rin", 401, false),
        ] {
            item.code = ItemCode::new(code);
            item.quality_row = WireRow::Row(row);
            assert_eq!(retained_row(&item, hidden, true), if sunder { WireRow::NotSent } else { item.quality_row });
            assert_eq!(retained_row(&item, hidden, false), item.quality_row);
            assert_eq!(retained_row(&item, None, true), item.quality_row);
            assert_eq!(retained_row(&item, Some(ItemFlags(F)), true), item.quality_row);
        }
        item.code = ItemCode::new("cm3");
        item.quality = Some(ItemQuality::Set);
        assert_eq!(retained_row(&item, hidden, true), WireRow::Row(401));
    }

    #[test]
    #[ignore = "requires installed D2R build 95032 (D2R_GAME_FILES)"]
    fn native_sunder_installed_owned_titles_and_signed_property_lines() {
        use crate::live_items::{
            InvPage, ItemMode,
            tests::{bits, stored},
        };
        use d2_tables::table::Table;

        let files = d2r_assets::gamefiles::require();
        assert_eq!(crate::native_profile::installed_profile().unwrap().build, 95032);
        let columns = ServerColumns::read_d2r(files).unwrap();
        let ServerColumns::D2r { itemstatcost, items, .. } = &columns else { panic!("native columns") };
        let view = ClassicFiles::with_view(files, TableView::D2r(Ok(itemstatcost.as_ref())));
        let catalog = Arc::new(ItemCatalog::load(&view, "enUS"));
        let mut live = LiveItems::with_server_columns(Some(catalog), &columns);
        live.set_player(ME);
        let strings = |path| strings_en(&String::from_utf8(view.read(path).unwrap()).unwrap()).unwrap();
        let names = strings(STRING_FILES[0]);
        let modifiers = strings(ITEM_MODIFIERS);
        let text = StatText::parse(itemstatcost, &modifiers).unwrap();
        let unique = Table::parse(UNIQUEITEMS, &view.read(UNIQUEITEMS).unwrap());
        let properties = "data/global/excel/properties.txt";
        let props = Table::parse(properties, &view.read(properties).unwrap());
        let property_rows = props.records();
        let mut rows = Vec::new();

        for (index, record) in unique.records().into_iter().enumerate() {
            let cell = |key| unique.get(record, key);
            let (immunity, penalty, key, low, high) = match cell("prop1") {
                "pierce-immunity-cold" => (187, 43, "ModItemMonColdSunder", -90, -70),
                "pierce-immunity-fire" => (189, 39, "ModItemMonFireSunder", -90, -70),
                "pierce-immunity-light" => (190, 41, "ModItemMonLightSunder", -90, -70),
                "pierce-immunity-poison" => (191, 45, "ModItemMonPoisonSunder", -90, -70),
                "pierce-immunity-damage" => (192, 36, "ModItemMonPhysicalSunder", -20, -10),
                "pierce-immunity-magic" => (193, 37, "ModItemMonMagicSunder", -65, -45),
                other => {
                    assert!(!other.starts_with("pierce-immunity-"), "{other}");
                    continue;
                }
            };
            let row = cell("*ID").parse::<u16>().unwrap();
            assert_eq!(usize::from(row), index);
            rows.push(row);
            let code = match cell("code") {
                "cm3" => b"cm3 ",
                "cs2" => b"cs2 ",
                other => panic!("unexpected Sunder base {other}"),
            };
            assert_eq!((cell("min1"), cell("max1"), cell("lvl req")), ("300", "300", "75"));
            let min = if code == b"cs2 " { high } else { low };
            assert_eq!((cell("min2").parse::<i64>().unwrap(), cell("max2").parse::<i64>().unwrap()), (min, high));
            for (prop, id, bits, add) in [(cell("prop1"), immunity, 10, 0), (cell("prop2"), penalty, 9, 200)] {
                let p = property_rows.iter().find(|p| props.get(p, "code") == prop).unwrap();
                let def = items.get(id).unwrap();
                assert_eq!(props.get(p, "stat1"), def.name.as_str());
                assert_eq!((def.save_bits, def.save_add, def.param_bits), (bits, add, 0));
            }

            // Use an interior roll where possible so replacing the value by either bound fails.
            let roll = (min + high) / 2;
            let stats = [HoverStat { id: immunity, param: 0, value: 300 }, HoverStat { id: penalty, param: 0, value: roll }];
            live.apply(&packet(code, Some(row), &stats));
            let item = live.get(10).unwrap();
            assert!(live.entry(item).unwrap().is_type("char"));
            assert_eq!(retained_row(item, Some(ItemFlags(F & !ItemFlags::IDENTIFIED)), true), WireRow::NotSent);
            let bag = live.view();
            let [shown] = bag.items.as_slice() else { panic!("row {row} missing from local bag") };
            assert_eq!(shown.location, Location::Bag { column: 0, row: 0 });
            assert_eq!(shown.hover.name, NameStatus::Final);
            assert_eq!(shown.label, names[cell("index")]);
            assert_eq!(shown.hover.base_name.as_deref(), Some(names["cm3"].as_str()));
            let HoverField::Value(lists) = &shown.hover.stats else { panic!("missing stats on {row}") };
            assert!(lists.complete);
            assert_eq!(lists.base, stats);
            let source = StatSource::Lists {
                stats: lists.base.iter().map(|s| StatValue { id: s.id, param: s.param, value: s.value }).collect(),
                complete: lists.complete,
            };
            let lines = item_stat_lines::property_lines_with_level(Some(&text), &SkillNames::default(), &source, None);
            let negative = &text.get(penalty).unwrap().neg_key;
            let displayed = if penalty == 36 {
                assert_eq!(negative, "ModStr2uPercentNegative");
                -roll
            } else {
                roll
            };
            let expected = format_value(&modifiers[negative], displayed as i32).unwrap();
            assert_eq!(item_stat_lines::snapshot(Some(&text), &lines), [modifiers[key].clone(), expected], "row {row}");
        }
        assert_eq!(rows, (401u16..=406).chain(426..=437).collect::<Vec<_>>());

        // The same server id without modifiers must not inherit the previous rolls.
        live.apply(&packet(b"cs2 ", Some(437), &[]));
        assert!(matches!(&live.view().items[0].hover.stats, HoverField::Value(s) if s.complete && s.base.is_empty()));
        // A short unidentified update has no code, complete header or row. Exercise
        // the application hook with the process mode, and the native decision above
        // independently so the test never has to change the process-wide rules.
        let previous = live.get(10).unwrap().clone();
        let short = bits(F & !ItemFlags::IDENTIFIED, ItemMode::Stored, stored(1, 0, Some(InvPage::Inventory)), None);
        live.apply(&owned(ItemAction::PutInContainer, 10, (0, ME), short));
        let moved = live.view();
        assert_eq!(moved.items[0].location, Location::Bag { column: 1, row: 0 });
        assert_eq!(moved.items[0].hover.identified, Some(false));
        assert_eq!(live.get(10).unwrap().quality_row, if crate::ruleset::d2r() { WireRow::NotSent } else { WireRow::Row(437) });
        let mut native = live.get(10).unwrap().clone();
        native.quality_row = retained_row(&previous, native.flags, true);
        let hidden = live.resolve_view(&native, moved.items[0].location, &mut Vec::new()).unwrap();
        assert_eq!(hidden.label, names["cm3"]);
        assert_eq!(hidden.hover.name, NameStatus::Unidentified);
        assert!(matches!(hidden.hover.stats, HoverField::Unknown | HoverField::Absent));
        live.apply(&packet(b"cs2 ", None, &[]));
        let bag = live.view();
        assert_eq!(bag.items[0].label, names["cm3"]);
        assert_eq!(bag.items[0].hover.name, NameStatus::Unidentified);
        assert_eq!(bag.items[0].hover.stats, HoverField::Absent);

        let mut other = packet(b"cm3 ", Some(401), &[]);
        other.owner.as_mut().unwrap().unit_id = ME + 1;
        live.apply(&other);
        assert!(live.view().items.is_empty());
        let mut stash = packet(b"cs2 ", Some(427), &[]);
        stash.item.location = Some(stored(0, 0, Some(InvPage::Stash)));
        live.apply(&stash);
        assert!(live.view().items.is_empty());
    }
}
