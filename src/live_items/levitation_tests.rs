//! Installed rules and synthetic decoded owner events. No item commands.
use super::tests::{F, bag_item, bits, code, equip, owned, stored};
use super::*;
use crate::inventory_actions::{EquipRefusal, ItemRules, PlayerStats};
use crate::item_requirements::{LEVITATE, RequirementViews, StatTotals};
use crate::skill_requirements::SkillSession;
use crate::world::ClientWorld;
use d2_gs::d2gs::{Position, WorldEvent};
use d2_gs::d2r::{ALL_CAPABILITIES, REQUIRED_CAPABILITIES};
use d2_gs::skill_packets::{SkillEntry, SkillPacket};
use d2_items::item_stats::StatList;
use d2_items::items::BodyLoc;
use d2r_ui::item_tooltip::ItemFacts;

const ME: u32 = 7;
const SWORD: u32 = 100;
const TOTALS: [(u16, i32); 2] = [(0, 50), (2, 36)];

fn fixture() -> (ClientWorld, ItemRules, RequirementViews) {
    let files = d2r_assets::gamefiles::require();
    let columns = crate::server_stats::ServerColumns::read_d2r(files).unwrap();
    let mut w = ClientWorld::new("Sage");
    w.items = LiveItems::with_server_columns(Some(Arc::new(ItemCatalog::load(files, "enUS"))), &columns);
    w.resistance = crate::resistance_feed::ResistanceFeed::load_with_columns(files, &columns);
    w.apply(&WorldEvent::PlayerAssigned {
        id: ME,
        class: 7,
        name: b"Sage".to_vec(),
        position: Position { x: 180, y: 200 },
    });
    for (id, raw) in [(12, 40), (0, 50), (2, 36), (6, 105 << 8), (8, 63 << 8)] {
        w.apply(&WorldEvent::Attribute { id, raw });
    }
    w.resistance.act_loaded();
    w.resistance.on_state_message(&[0xaa, 0, 7, 0, 0, 0, 8, 0xff]);
    bag_item(&mut w.items, SWORD, b"lsd ", 0, 0);
    plain_sword(w.items.items.get_mut(&SWORD).unwrap());
    w.items.revision += 1;
    (w, ItemRules::load(files), RequirementViews::load())
}

fn list(w: &mut ClientWorld, ranks: &[u8]) {
    w.apply(&WorldEvent::Skill(SkillPacket::List {
        unit_id: ME,
        entries: ranks.iter().map(|&hard| SkillEntry { skill: LEVITATE, hard }).collect(),
    }));
}

fn report(w: &mut ClientWorld, unit_id: u32, hard: u8, bonus: u8, remove: bool) {
    w.apply(&WorldEvent::Skill(SkillPacket::Update {
        unit_type: 0,
        unit_id,
        skill: LEVITATE,
        hard,
        bonus,
        remove,
    }));
}

fn cap(w: &mut ClientWorld, worn: bool, id: u16, value: i64) {
    let param = if id == 127 { 0 } else { u32::from(LEVITATE) };
    let (action, mode, location) = if worn {
        (ItemAction::Equip, ItemMode::Equip, equip(BodyLoc::Head))
    } else {
        (ItemAction::Unequip, ItemMode::OnCursor, stored(0, 0, None))
    };
    w.apply(&WorldEvent::Item(owned(
        action,
        101,
        (0, ME),
        bits(F, mode, location, code(b"cap ")),
    )));
    let item = w.items.items.get_mut(&101).unwrap();
    item.quality = Some(ItemQuality::Magic);
    item.tail = InstanceTail::Decoded {
        item_level: 30,
        sockets_filled: 0,
        tail: ItemTail {
            stat_lists: StatLists::Present,
            ..Default::default()
        },
        stats: ItemStats {
            lists: vec![StatList {
                kind: StatListKind::Base,
                complete: true,
                stats: vec![ItemStat {
                    id,
                    param,
                    value,
                    val_shift: 0,
                }],
            }],
            stop: None,
            end_bit: Some(100),
            trailing_bits: Some(3),
        },
    };
    w.items.revision += 1;
}

fn plain_sword(sword: &mut LiveItem) {
    sword.quality = Some(ItemQuality::Normal);
    sword.tail = InstanceTail::Decoded {
        item_level: 30,
        sockets_filled: 0,
        tail: ItemTail {
            stat_lists: StatLists::Empty,
            ..Default::default()
        },
        stats: ItemStats::default(),
    };
}

fn native() -> SkillSession {
    SkillSession::new(true, ALL_CAPABILITIES)
}

fn check(
    w: &ClientWorld,
    rules: &ItemRules,
    views: &mut RequirementViews,
    session: SkillSession,
    expansion: bool,
    expected: Option<(u32, u32)>,
) {
    let item = w.items.get(SWORD).unwrap();
    let stats = PlayerStats {
        class: w.hud.class,
        level: Some(40),
        strength: Some(50),
        dexterity: Some(36),
    };
    assert_eq!(
        rules.equip_check(item, &[], None, stats),
        Err(EquipRefusal::StrengthTooLow { need: 55, have: 50 })
    );
    let totals = StatTotals::for_player(&TOTALS, w, session, expansion);
    let verdict = views.check_equip(rules, &w.items, None, item, stats, totals, Some(expansion), &|_| None);
    assert_eq!(
        verdict,
        match expected {
            None => Err(EquipRefusal::RequirementUnknown),
            Some((need, _)) if need > 50 => Err(EquipRefusal::StrengthTooLow { need, have: 50 }),
            Some((_, need)) if need > 36 => Err(EquipRefusal::DexterityTooLow { need, have: 36 }),
            _ => Ok(()),
        }
    );
    let view = views
        .publish_with_totals(
            Some(rules),
            &w.items,
            Some(ME),
            stats,
            totals,
            Some(expansion),
            None,
            &|_| None,
        )
        .unwrap();
    let mut facts = ItemFacts::default();
    view.fill(SWORD, &mut facts);
    assert_eq!(
        facts.required_strength.map(|r| (r.value, r.met)),
        expected.map(|(s, _)| (i64::from(s), Some(s <= 50)))
    );
    assert_eq!(
        facts.required_dexterity.map(|r| (r.value, r.met)),
        expected.map(|(_, d)| (i64::from(d), Some(d <= 36)))
    );
    assert_eq!(item.place, Place::Bag { x: 0, y: 0 });
    assert_eq!(item.flags, Some(ItemFlags(F)));
    assert_eq!((w.hud.life, w.hud.mana), (Some(105), Some(63)));
}

#[test]
#[ignore = "requires installed native item and skill tables"]
fn installed_levitation_rank_profile_and_cache() {
    let (mut w, rules, mut views) = fixture();
    assert_eq!(rules.class_code(7), Some("war"));
    assert_eq!(rules.is_weapon("lsd"), Some(true));
    assert_eq!(rules.is_weapon("cap"), Some(false));
    check(&w, &rules, &mut views, native(), true, None);
    list(&mut w, &[4, 5]);
    check(&w, &rules, &mut views, native(), true, None);
    list(&mut w, &[4]);
    let revision = w.items.revision();
    report(&mut w, ME + 1, 5, 0, false);
    check(&w, &rules, &mut views, native(), true, Some((51, 36)));
    for (hard, bonus, need) in [(5, 0, (50, 36)), (20, 5, (28, 20)), (20, 6, (28, 20)), (4, 1, (50, 36))] {
        report(&mut w, ME, hard, bonus, false);
        check(&w, &rules, &mut views, native(), true, Some(need));
    }
    assert_eq!(w.items.revision(), revision);
    for session in [
        SkillSession::new(false, ALL_CAPABILITIES),
        SkillSession::new(true, REQUIRED_CAPABILITIES),
        SkillSession::new(true, u32::MAX),
    ] {
        check(&w, &rules, &mut views, session, true, None);
    }
    check(&w, &rules, &mut views, native(), false, None);
    w.hud.class = Some(0);
    check(&w, &rules, &mut views, native(), true, Some((55, 39)));
    check(
        &w,
        &rules,
        &mut views,
        SkillSession::new(false, 0),
        true,
        Some((55, 39)),
    );
    w.hud.class = Some(7);
    check(&w, &rules, &mut views, native(), true, Some((50, 36)));
    w.items.stat_tables.as_mut().unwrap().server = true;
    check(&w, &rules, &mut views, native(), true, None);
}

#[test]
#[ignore = "requires installed native item and skill tables"]
fn installed_levitation_grant_loss_and_owner_removal() {
    let (mut w, rules, mut views) = fixture();
    let mut expect = |w: &ClientWorld, need| check(w, &rules, &mut views, native(), true, Some(need));
    list(&mut w, &[]);
    expect(&w, (55, 39));
    cap(&mut w, true, 127, 5);
    expect(&w, (55, 39));
    cap(&mut w, false, 127, 5);
    cap(&mut w, true, 107, 1);
    let enabled = w.items.items.get_mut(&101).unwrap();
    enabled.flags = Some(ItemFlags(F | ItemFlags::NO_EQUIP));
    w.items.revision += 1;
    expect(&w, (55, 39));
    w.items.items.get_mut(&101).unwrap().flags = Some(ItemFlags(F));
    w.items.revision += 1;
    expect(&w, (54, 39));
    report(&mut w, ME, 0, 1, false);
    expect(&w, (54, 39));
    cap(&mut w, false, 107, 1);
    cap(&mut w, true, 127, 5);
    expect(&w, (55, 39));
    cap(&mut w, false, 127, 5);
    cap(&mut w, true, 97, 5);
    expect(&w, (52, 37));
    report(&mut w, ME, 0, 0, false);
    expect(&w, (55, 39));
    report(&mut w, ME, 0, 3, false);
    report(&mut w, ME + 1, 0, 3, true);
    expect(&w, (52, 37));
    report(&mut w, ME, 0, 3, true);
    expect(&w, (55, 39));
    report(&mut w, ME, 0, 3, false);
    expect(&w, (52, 37));
    cap(&mut w, false, 97, 5);
    list(&mut w, &[4]);
    for worn in [true, false, true] {
        cap(&mut w, worn, 127, 1);
        expect(&w, if worn { (50, 36) } else { (51, 36) });
    }
    report(&mut w, ME, 0, 0, true);
    expect(&w, (55, 39));
}
