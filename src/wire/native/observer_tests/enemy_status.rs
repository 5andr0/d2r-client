//! Exercise the handoff from observer packets to the exact actor picked for the title.
//! Keep the process in classic mode so the same title also carries a conflicting table estimate.
use super::{ASSIGN, ID, Observer, REMOVE};
use crate::monster_view::{ActorKey, ActorSync, native_hover_status, native_hover_target};
use crate::monsters::MonsterRegistry;
use crate::npc_pick::TownNpcList;
use crate::presentation::{TargetRank, TargetView, WorldPicks, model};
use crate::stash_pick::{StashBinding, WorldFacts};
use crate::wire::WireView;
use crate::world_pointer::PointerSnapshot;
use d2_gs::d2gs::decode_world_typed;
use d2_gs::d2r::{ALL_CAPABILITIES, Event};
use d2_gs::monsters::ServerUnitId;
use d2r_assets::monster_catalog::{self as cat, MonsterCatalog, MonsterFiles};
use d2r_ui::draw::Rect;
use d2r_ui::monster_target::{
    PickCandidate, format_immunities_line, monster_immunities_on, selection_table,
};
use std::sync::Arc;

const MONSTATS: &str = "Id\t*hcIdx\tBaseId\tNameStr\tMonStatsEx\tCode\tenabled\tResFi(H)\tResLi(H)\n\
    fallen1\t0\tfallen1\tFallen\tfallen1\tFA\t1\t100\t40\n";
const MONSTATS2: &str = "Id\tisSel\tcorpseSel\nfallen1\t1\t1\n";

struct Catalog;

impl MonsterFiles for Catalog {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let text = match path {
            cat::MONSTATS => MONSTATS,
            cat::MONSTATS2 => MONSTATS2,
            cat::HD_MONSTERS => r#"{"fallen1":"fallen1"}"#,
            p if p == cat::STRING_FILES[0] => concat!(
                r#"[{"Key":"Fallen","enUS":"Fallen"},"#,
                r#"{"id":3211,"Key":"monsteruniqueprop2","enUS":"Lightning Enchanted"}]"#,
            ),
            p if p == cat::STRING_FILES[4] => r#"[{"id":11072,"Key":"strChampionFormatXp","enUS":"%0 %1"}]"#,
            p if p == cat::titles::TITLE_STRING_FILES[0] => r#"[{"id":3220,"Key":"Champion","enUS":"Champion"}]"#,
            _ => return Err(format!("unused table {path}")),
        };
        Ok(text.as_bytes().to_vec())
    }

    fn contains(&self, path: &str) -> bool {
        path == cat::entity_path(cat::EntityFolder::Enemy, "fallen1")
    }
}

fn assigned() -> Observer {
    let mut observer = Observer::new("Ash", 93847);
    let catalog = MonsterCatalog::load(&Catalog, cat::DEFAULT_LANGUAGE);
    observer.world.monsters = MonsterRegistry::new(Some(Arc::new(catalog)));
    observer.receive_frame(&ASSIGN);
    observer
}

fn status(observer: &mut Observer, level: u8, immunities: u8) {
    let bytes = Event::MonsterStatus { unit_id: ID, level, immunities }.encode().unwrap();
    observer.receive_frame(&bytes);
}

// Unlike the observer-only framing controls, also process ordinary session effects.
// A7 changes the actor's body tint. 57 changes the name, rank and classic resistances.
fn ordinary(observer: &mut Observer, frame: &[u8]) {
    let (event, len) = decode_world_typed(frame).unwrap().unwrap();
    assert_eq!(frame.len(), len);
    observer.wire.before_world(&observer.world, &event);
    observer.world.apply(&event);
    observer.wire.observe_native(&event, frame, observer.profile.capabilities, &observer.world.monsters, |_| panic!());
    assert!(observer.wire.session_step(&mut observer.world, &event, frame, 0).is_none());
}

fn pick(observer: &Observer, actors: &mut ActorSync, drawn: ActorKey) -> Option<(ActorKey, TargetView)> {
    actors.sync(&observer.world.monsters, 0);
    let pointer = PointerSnapshot::build(
        observer.world.position,
        actors,
        &selection_table(MONSTATS, MONSTATS2),
        &TownNpcList::default(),
        &StashBinding::new(None),
        WorldFacts::of(&observer.world),
        0,
    );
    let picks = WorldPicks {
        monsters: vec![PickCandidate { key: drawn, rect: Rect::new(0., 0., 20., 20.), depth: 1., selectable: true }],
        objects: vec![],
    };
    native_hover_target(&pointer, Some(&picks), Some([10., 10.]), &[], true)
}

fn actor(observer: &Observer) -> ActorKey {
    ActorKey { id: ServerUnitId(ID), spawn: observer.spawn() }
}

fn badges(mask: u8) -> Option<String> {
    format_immunities_line(mask, &|key| Some(key.to_owned()))
}

#[track_caller]
fn check_live(title: &TargetView, key: ActorKey, wire: &WireView, expected: Option<(u8, u8)>, colors: Option<&str>) {
    assert!(!title.corpse);
    let confirmed = native_hover_status(key, wire, ALL_CAPABILITIES);
    assert_eq!(confirmed, expected);
    let line = confirmed.and_then(|(_, mask)| badges(mask));
    let target = model::monster_target_with_additional(Some(title), line.as_deref()).unwrap();
    assert_eq!(target.additional, colors.filter(|_| monster_immunities_on()));
    assert_eq!(target.rank, title.rank);
    assert_eq!(target.unique_line, title.descriptor.as_deref());
}

#[test]
fn poison_and_champion_updates_neither_create_nor_replace_enemy_status() {
    for with_status in [false, true] {
        let mut observer = assigned();
        let mut actors = ActorSync::new();
        let key = actor(&observer);
        let (_, initial) = pick(&observer, &mut actors, key).unwrap();
        assert_eq!(initial.name, "Fallen");
        assert_eq!(initial.immunity_mask(Some(2)), 1);
        if with_status {
            // Physical and cold. Neither is the table's fire immunity.
            status(&mut observer, 97, 0x11);
        }
        let expected = with_status.then_some((97, 0x12));
        let colors = with_status.then_some("\u{ff}c3strScaryMonDesc2  \u{ff}c4strScaryMonDesc5");
        check_live(&initial, key, &observer.wire.publish_current(), expected, colors);
        let poison = [0xa7, 1, 0x67, 0x45, 0x23, 0xf1, 2];
        let champion = [0x57, 0x67, 0x45, 0x23, 0xf1, 1, 0, 0, 16, 17, 0, 0, 1, 0];
        ordinary(&mut observer, &poison);
        let (picked, poisoned) = pick(&observer, &mut actors, key).unwrap();
        assert_eq!(actors.get(picked).unwrap().color_shift, Some(104));
        check_live(&poisoned, picked, &observer.wire.publish_current(), expected, colors);

        ordinary(&mut observer, &champion);
        let (picked, champion) = pick(&observer, &mut actors, key).unwrap();
        assert_eq!(picked, key);
        assert_eq!(champion.name, "Champion Fallen");
        assert_eq!(champion.rank, TargetRank::Champion);
        assert_eq!(champion.descriptor.as_deref(), Some("Lightning Enchanted"));
        check_live(&champion, picked, &observer.wire.publish_current(), expected, colors);
        // Classic still gains lightning from modifier 17 and never consults the observer.
        assert_eq!(champion.immunity_mask(Some(2)), 5);
        assert_eq!(
            badges(champion.immunity_mask(Some(2))).as_deref(),
            monster_immunities_on().then_some("\u{ff}c1strScaryMonDesc1  \u{ff}c9strScaryMonDesc3")
        );
        status(&mut observer, 0, 0);
        check_live(&champion, picked, &observer.wire.publish_current(), Some((0, 0)), None);
    }
}

#[test]
fn a_retained_actor_or_wire_snapshot_cannot_decorate_a_reused_guid() {
    let mut observer = assigned();
    let mut actors = ActorSync::new();
    let old = actor(&observer);
    status(&mut observer, 88, 0x20);
    let first = observer.wire.publish_current();
    let (_, original) = pick(&observer, &mut actors, old).unwrap();
    check_live(&original, old, &first, Some((88, 8)), Some("\u{ff}c2strScaryMonDesc4"));

    observer.receive_frame(&REMOVE);
    assert!(pick(&observer, &mut actors, old).is_none());
    observer.receive_frame(&ASSIGN);
    let new = actor(&observer);
    assert_ne!(old, new);
    assert!(pick(&observer, &mut actors, old).is_none());
    let (picked, fresh) = pick(&observer, &mut actors, new).unwrap();
    check_live(&fresh, picked, &first, None, None);
    check_live(&fresh, picked, &observer.wire.publish_current(), None, None);
    status(&mut observer, 43, 2);
    let second = observer.wire.publish_current();
    check_live(&original, old, &second, None, None);
    check_live(&fresh, picked, &second, Some((43, 32)), Some("\u{ff}c8strScaryMonDesc6"));

    // A replacement assignment can also arrive without a removal.
    observer.receive_frame(&ASSIGN);
    let replacement = actor(&observer);
    assert_ne!(replacement, new);
    assert!(pick(&observer, &mut actors, new).is_none());
    let (picked, fresh) = pick(&observer, &mut actors, replacement).unwrap();
    check_live(&fresh, picked, &second, None, None);
    check_live(&fresh, picked, &observer.wire.publish_current(), None, None);
    status(&mut observer, 66, 0x20);
    check_live(&fresh, picked, &observer.wire.publish_current(), Some((66, 8)), Some("\u{ff}c2strScaryMonDesc4"));

    observer.receive_frame(&[0x05]);
    status(&mut observer, 99, 0x3f);
    // ClientWorld retains the old registry until LoadAct, so the title can still be picked.
    let (picked, retained) = pick(&observer, &mut actors, replacement).unwrap();
    check_live(&retained, picked, &observer.wire.publish_current(), None, None);
}

#[test]
fn death_removes_the_live_pick_before_a_corpse_title_can_be_built() {
    let mut observer = assigned();
    let mut actors = ActorSync::new();
    let key = actor(&observer);
    status(&mut observer, 72, 0x04);
    let (_, living) = pick(&observer, &mut actors, key).unwrap();
    check_live(&living, key, &observer.wire.publish_current(), Some((72, 1)), Some("\u{ff}c1strScaryMonDesc1"));
    let action = |mode| [0x69, 0x67, 0x45, 0x23, 0xf1, mode, 121, 0, 133, 0, 0, 0];
    ordinary(&mut observer, &action(8));
    assert!(pick(&observer, &mut actors, key).is_none());
    assert!(actors.get(key).unwrap().dying());
    ordinary(&mut observer, &action(9));
    let (picked, corpse) = pick(&observer, &mut actors, key).unwrap();
    assert_eq!(picked, key);
    assert!(corpse.corpse);
    assert_eq!(corpse.life, 0.);
    assert_eq!(corpse.immunity_mask(Some(2)), 0);
    // The window's monster_hover_line checks this corpse flag before looking up E3.
    let target = model::monster_target_with_additional(Some(&corpse), None).unwrap();
    assert!(target.corpse);
    assert_eq!(target.name, "Fallen");
    assert_eq!(target.additional, None);
}

#[test]
fn sunder_charm_clears_immunity_live_and_overlay_occlusion_clears_hover_target() {
    let mut observer = assigned();
    let mut actors = ActorSync::new();
    let key = actor(&observer);
    // Initial Hell Terrorized Fallen: level 96, Fire (bit 2 = 0x04) + Cold (bit 4 = 0x10) immune.
    status(&mut observer, 96, 0x14);
    let (_, living) = pick(&observer, &mut actors, key).unwrap();
    check_live(
        &living,
        key,
        &observer.wire.publish_current(),
        Some((96, 0b00_0011)),
        Some("\u{ff}c1strScaryMonDesc1  \u{ff}c3strScaryMonDesc2"),
    );

    // Observer equips a Cold Sunder Charm: server sends updated 0xE3 with Cold bit (0x10) cleared.
    status(&mut observer, 96, 0x04);
    check_live(
        &living,
        key,
        &observer.wire.publish_current(),
        Some((96, 0b00_0001)),
        Some("\u{ff}c1strScaryMonDesc1"),
    );
    assert_eq!(d2r_ui::monster_target::sundered_immunities_mask(0b00_0011, 0b00_0001), 0b00_0010);

    // Second sunder / Conviction breaks remaining Fire immunity -> empty mask, level stays 96.
    status(&mut observer, 96, 0x00);
    check_live(&living, key, &observer.wire.publish_current(), Some((96, 0)), None);

    // Moving pointer away or covering cursor with a full-screen overlay cleanly clears hover target.
    actors.sync(&observer.world.monsters, 0);
    let pointer = PointerSnapshot::build(
        observer.world.position,
        &actors,
        &selection_table(MONSTATS, MONSTATS2),
        &TownNpcList::default(),
        &StashBinding::new(None),
        WorldFacts::of(&observer.world),
        0,
    );
    let picks = WorldPicks {
        monsters: vec![PickCandidate { key, rect: Rect::new(0., 0., 20., 20.), depth: 1., selectable: true }],
        objects: vec![],
    };
    assert!(native_hover_target(&pointer, Some(&picks), Some([10., 10.]), &[], true).is_some());
    assert!(native_hover_target(&pointer, Some(&picks), Some([99., 99.]), &[], true).is_none(), "hovering away clears");
    let full_overlay = [Rect::new(0., 0., 1920., 1080.)];
    assert!(
        native_hover_target(&pointer, Some(&picks), Some([10., 10.]), &full_overlay, true).is_none(),
        "full-screen overlay clears hover target"
    );
}
