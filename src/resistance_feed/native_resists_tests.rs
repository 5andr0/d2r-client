//! CPU coverage of native item packets through the same totals and panel models as play.rs.
//! Fixtures supply every modifier explicitly. No effect or roll is inferred from a row.

use super::{LiveItems, ResistanceFeed, ServerColumns};
use crate::classic_tables::{ClassicFiles, TableView};
use crate::live_items::tests::{F, ME, owned};
use crate::presentation::{Snapshot, model, tables::Tables};
use d2_gs::skill_packets::LocalSkills;
use d2_gs::unit_states::{SendWidth, StateMessage, StateStat};
use d2_items::items::{ItemAction, ItemFlags, ItemPacket, decode_item_bits};
use d2r_assets::item_catalog::{CatalogFiles, ItemCatalog};
use d2r_ui::advanced_stats_panel::format_value;
use d2r_ui::assets::Files;
use std::sync::Arc;

// Supply the compiled projection to the window tables even when this test runs
// in a default classic process. Do not mutate the process-wide ruleset.
struct PanelFiles<'a>(ClassicFiles<'a>);

impl Files for PanelFiles<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read(path)
    }
}

// One complete unique item, stored in the specified page. Encode the save
// fields independently of the reader so a regression in the widths is visible.
fn charm(code: &[u8; 4], row: u16, stats: &[(u16, i32)], flags: u32, owner: u32, page: u32) -> ItemPacket {
    let mut fields =
        vec![(flags, 32), (101, 10), (0, 3 + 4 + 4 + 4), (page, 3), (u32::from_le_bytes(*code), 32), (0, 3), (83, 7), (7, 4), (0, 2)];
    if flags & ItemFlags::IDENTIFIED != 0 {
        fields.push((u32::from(row), 12));
        for &(stat, value) in stats {
            fields.push((u32::from(stat), 9));
            fields.push(match stat {
                36 | 37 | 39 | 41 | 43 | 45 => ((value + 200) as u32, 9),
                187 | 189..=193 => (value as u32, 10),
                333..=336 | 358 | 366 => (value as u32, 8),
                _ => panic!("unhandled fixture stat {stat}"),
            });
        }
        fields.push((511, 9));
    }
    let mut bytes = Vec::new();
    let mut pos = 0usize;
    for (value, width) in fields {
        for bit in 0..width {
            if pos % 8 == 0 {
                bytes.push(0u8);
            }
            bytes[pos / 8] |= (((value >> bit) & 1) as u8) << (pos % 8);
            pos += 1;
        }
    }
    owned(ItemAction::PutInContainer, 17, (0, owner), decode_item_bits(&bytes))
}

fn snapshot(feed: &ResistanceFeed, live: &LiveItems, level: u32) -> Snapshot {
    let mut s = Snapshot { difficulty: Some(0), expansion: Some(true), ..Default::default() };
    s.hud.class = Some(0);
    s.hud.attributes.extend([(12, level), (39, 10), (43, 10), (41, 10), (45, 10)]);
    s.resistance_totals = feed.totals(&s.hud.attributes, live);
    s.stat_totals = feed.advanced_totals(&s.hud.attributes, live, s.hud.class, &LocalSkills::new());
    s
}

fn sheet(s: &Snapshot, tables: &Tables) -> [Option<i32>; 4] {
    model::character_sheet(s, tables, &(None, None)).resistances
}

#[test]
#[ignore = "requires installed D2R build 95032 (D2R_GAME_FILES) and default Advanced Stats wording"]
fn native_resists_sunder_charm_packets_reach_character_and_advanced_stats() {
    let files = d2r_assets::gamefiles::require();
    assert_eq!(crate::native_profile::installed_profile().unwrap().build, 95032);
    let columns = ServerColumns::read_d2r(files).unwrap();
    let ServerColumns::D2r { itemstatcost, .. } = &columns else { panic!("native columns") };
    let reader = PanelFiles(ClassicFiles::with_view(files, TableView::D2r(Ok(itemstatcost.as_ref()))));
    let tables = Tables::load(&reader);
    let desc = tables.stat_descriptions().unwrap();
    assert_eq!(desc.get(212).unwrap().stat, "passive_mastery_gethit_rate");
    assert_eq!(desc.get(213).unwrap().stat, "passive_mastery_attack_speed");
    let catalog = Arc::new(ItemCatalog::load(&reader.0, "enUS"));
    let mut live = LiveItems::with_server_columns(Some(catalog), &columns);
    live.set_player(ME);
    let mut feed = ResistanceFeed::load_with_columns(files, &columns);
    feed.player_assigned(ME);
    feed.act_loaded();
    let cold = [(187, 300), (43, -70), (335, 6)];
    live.apply(&charm(b"cs2 ", 427, &cold, F, ME, 1));
    let pending = snapshot(&feed, &live, 75);
    assert_eq!(sheet(&pending, &tables), [None; 4]);
    assert!(model::advanced_stats(&pending, &tables).is_empty());

    // A confirmed resistance state adds to the four base values exactly once.
    let stats = [39, 43, 41, 45].into_iter().map(|stat| StateStat { stat, param: 0, value: 25 }).collect();
    let all = StateMessage::All { unit_type: 0, unit_id: ME, states: vec![(8, Some(stats))] };
    let packet = all.to_server_message(|s| feed.send_width(s)).unwrap().encode();
    feed.on_state_message(&packet);

    // Per row group: original, latent, renewed. The extra pierce stat on the
    // renewed fixture is an authored received bonus, not a crafting prediction.
    for (rows, immunity, key, penalty, normal, renewed, bonus, bonus_key) in [
        ([401, 426, 427], 187, "ModItemMonColdSunder", 43, -81, -70, 335, "Moditemenrescoldsk"),
        ([402, 428, 433], 189, "ModItemMonFireSunder", 39, -82, -70, 333, "Moditemenresfiresk"),
        ([403, 429, 434], 190, "ModItemMonLightSunder", 41, -83, -70, 334, "Moditemenresltngsk"),
        ([404, 430, 435], 191, "ModItemMonPoisonSunder", 45, -84, -70, 336, "Moditemenrespoissk"),
        ([405, 431, 436], 192, "ModItemMonPhysicalSunder", 36, -17, -10, 366, "ModStrDamPierce"),
        ([406, 432, 437], 193, "ModItemMonMagicSunder", 37, -53, -45, 358, "ModStrMagPierce"),
    ] {
        assert_eq!(feed.send_width(penalty), Some(SendWidth { bits: 9, param_bits: 0, signed: true }));
        assert_eq!(feed.send_width(immunity), Some(SendWidth { bits: 10, param_bits: 0, signed: false }));
        for (i, row) in rows.into_iter().enumerate() {
            let (code, roll) = if i == 2 { (b"cs2 ", renewed) } else { (b"cm3 ", normal) };
            let mut stats = vec![(immunity, 300), (penalty, roll)];
            if i == 2 {
                stats.push((bonus, 6));
            }
            live.apply(&charm(code, row, &stats, F, ME, 1));
            let mut s = snapshot(&feed, &live, 75);
            let mut expected = [35; 4];
            let mut advanced = vec![(immunity, 300)];
            if let Some(slot) = [39, 43, 41, 45].iter().position(|&id| id == penalty) {
                expected[slot] += roll;
                assert!(s.stat_totals.contains(&(penalty, expected[slot])));
            } else {
                advanced.insert(0, (penalty, roll));
                let (negative, value) = if penalty == 36 { ("ModStr2uPercentNegative", -roll) } else { ("ModStr1m", roll) };
                assert_eq!(desc.line(penalty, roll), format_value(&tables.item_modifier(negative).unwrap(), value));
            }
            if i == 2 {
                advanced.push((bonus, 6));
                assert_eq!(desc.line(bonus, 6).unwrap(), format_value(&tables.item_modifier(bonus_key).unwrap(), 6).unwrap());
            }
            assert_eq!(sheet(&s, &tables), expected.map(Some), "row {row}");
            assert_eq!(model::advanced_stats(&s, &tables), advanced, "row {row}");
            assert_eq!(desc.line(immunity, 300).unwrap(), tables.item_modifier(key).unwrap());
            s.difficulty = Some(2);
            assert_eq!(sheet(&s, &tables), expected.map(|r| Some((r - 100).max(-100))), "Hell row {row}");
            assert_eq!(model::advanced_stats(&s, &tables), advanced);
        }
    }

    // Same id and catalog throughout. Each update must invalidate prior totals.
    for (level, flags, owner, page) in [
        (74, F, ME, 1),
        (75, F | ItemFlags::NO_EQUIP, ME, 1),
        (75, F | ItemFlags::BROKEN, ME, 1),
        (75, F & !ItemFlags::IDENTIFIED, ME, 1),
        (75, F, ME + 1, 1),
        (75, F, ME, 5),
    ] {
        live.apply(&charm(b"cs2 ", 427, &cold, flags, owner, page));
        let inactive = snapshot(&feed, &live, level);
        assert_eq!(sheet(&inactive, &tables), [Some(35); 4]);
        assert!(model::advanced_stats(&inactive, &tables).is_empty());
    }
    live.apply(&charm(b"cs2 ", 427, &cold, F, ME, 1));
    let restored = snapshot(&feed, &live, 75);
    assert_eq!(sheet(&restored, &tables), [Some(35), Some(-35), Some(35), Some(35)]);
    assert_eq!(model::advanced_stats(&restored, &tables), [(187, 300), (335, 6)]);
    // A replacement state list uses signed Send Bits, independent of the item
    // save bias. Lost player data must blank both views until the next snapshot.
    let replacement =
        StateMessage::All { unit_type: 0, unit_id: ME, states: vec![(61, Some(vec![StateStat { stat: 43, param: 0, value: -9 }]))] };
    let debuff = replacement.to_server_message(|s| feed.send_width(s)).unwrap().encode();
    feed.on_state_message(&debuff);
    let debuffed = snapshot(&feed, &live, 75);
    assert_eq!(sheet(&debuffed, &tables), [Some(10), Some(-69), Some(10), Some(10)]);
    assert_eq!(model::advanced_stats(&debuffed, &tables), [(187, 300), (335, 6)]);
    feed.on_state_message(&debuff[..debuff.len() - 1]);
    let lost = snapshot(&feed, &live, 75);
    assert_eq!(sheet(&lost, &tables), [None; 4]);
    assert!(model::advanced_stats(&lost, &tables).is_empty());
    feed.on_state_message(&packet);
    assert_eq!(sheet(&snapshot(&feed, &live, 75), &tables), sheet(&restored, &tables));
    live.apply(&charm(b"cs2 ", 427, &[], F, ME, 1));
    let empty = snapshot(&feed, &live, 75);
    assert_eq!(sheet(&empty, &tables), [Some(35); 4]);
    assert!(model::advanced_stats(&empty, &tables).is_empty());
}

// The observer tests need the same native projection for the inventory,
// resistance feed and window, without changing the process-wide ruleset.
impl crate::world::ClientWorld {
    pub(crate) fn install_sunder_test_tables(&mut self, files: &d2r_assets::gamefiles::GameFiles) -> Tables {
        let columns = ServerColumns::read_d2r(files).unwrap();
        let ServerColumns::D2r { itemstatcost, .. } = &columns else { panic!("native columns") };
        let reader = PanelFiles(ClassicFiles::with_view(files, TableView::D2r(Ok(itemstatcost.as_ref()))));
        let catalog = Arc::new(ItemCatalog::load(&reader.0, "enUS"));
        self.items = LiveItems::with_server_columns(Some(catalog), &columns);
        self.resistance = ResistanceFeed::load_with_columns(files, &columns);
        Tables::load(&reader)
    }
}
