//! Synthetic offline Bank/room stream. The screen box stands for the renderer's same-frame pick output.
use std::sync::Arc;

use d2r_ui::inventory::Variant;
use d2_gs::area_state::TownLevels;
use d2_gs::d2gs::{Position, WorldEvent, decode_world};
use d2_gs::stash_commands::{StashCommand, StashGuard, StashOutcome, StashRefusal};
use d2_gs::ui_commands::ServerUiPacket;
use d2_gs::waypoints::{HISTORY_MARKER, WaypointMenu};
use d2_gs::world_objects::OBJECT_STASH;

use crate::inventory_actions::{InventoryActions, Rejected, StashMoveRejected};
use crate::monster_view::{GameplayView, ViewPan};
use crate::stash_pick::{
    HdObjectDefinition, ObjectKey, ObjectRow, StashBinding, StashGeometry, StashOpenConfirmation, WorldFacts, WorldPick,
    drawn_from_supplier, object_candidates, pick_world,
};
use crate::stash_view::{StashSession, StashViews};
use crate::waypoint_view::WaypointViews;
use crate::world::ClientWorld;
use crate::world_pointer::{HeldInteraction, PointerRefusal, object_target};

fn decode(bytes: &[u8]) -> WorldEvent {
    let (event, n) = decode_world(bytes).unwrap().unwrap();
    assert_eq!(n, bytes.len());
    event
}

fn apply(world: &mut ClientWorld, binding: &mut StashBinding, press: &mut StashOpenConfirmation, event: WorldEvent) {
    world.apply(&event);
    binding.on_event(&event, world);
    press.revalidate(binding, WorldFacts::of(world));
}

fn reply(
    world: &mut ClientWorld,
    binding: &mut StashBinding,
    press: &mut StashOpenConfirmation,
    guard: &mut StashGuard,
    stash: &mut StashSession,
    code: u8,
) -> Option<d2_gs::stash_commands::StashCompletion> {
    let event = decode(&[0x77, code]);
    let WorldEvent::Ui(ServerUiPacket::TradeUi(action)) = event else {
        panic!("expected the normal trade UI byte");
    };
    apply(world, binding, press, event);
    press.on_trade_ui(action, binding, WorldFacts::of(world), guard, stash)
}

#[test]
fn decoded_town_edge_blocks_bank_commands_and_preserves_waypoint_history() {
    let mut world = ClientWorld::new("Sage");
    world.towns = Some(Arc::new(TownLevels::from_tables(
        b"act\ttown\n1\tAct 1 - Town\n2\tAct 2 - Town\n",
        b"Name\tId\nAct 1 - Town\t1\nAct 1 - Wilderness 1\t2\nAct 2 - Town\t40\n",
    ).unwrap()));
    let mut selectable = [false; 8];
    selectable[0] = true;
    let geometry = StashGeometry {
        row: ObjectRow {
            record: OBJECT_STASH, class: "Bank".into(), name: "bank".into(), token: "b6".into(), selectable,
            size: [1, 1], name_offset: -40, operate_fn: 32, operate_ms: None,
        },
        definition: HdObjectDefinition::parse("test/bank.json", "bank", br#"{"entities":[{"components":[{"type":"ModelDefinitionComponent","filename":"bank.model"}]}]}"#).unwrap(),
        models: Vec::new(),
    };
    let mut binding = StashBinding::new(Some(Arc::new(geometry)));
    let mut press = StashOpenConfirmation::default();
    let mut stash = StashSession::default();
    let mut guard = StashGuard::new();
    let mut stash_views = StashViews::default();
    let mut waypoint_views = WaypointViews::default();
    let mut inventory = InventoryActions::new();
    let waypoint = WaypointMenu { object: 91, history: [HISTORY_MARKER, 3, 0, 0, 0, 0, 0, 0] };
    let town_room = [0x07, 10, 0, 7, 0, 1];
    let edge_room = [0x07, 11, 0, 7, 0, 2];
    let remove_edge = [0x08, 11, 0, 7, 0, 2];

    apply(&mut world, &mut binding, &mut press, WorldEvent::ActLoaded { act: 0, area: 1, seed: 3101 });
    apply(&mut world, &mut binding, &mut press, decode(&town_room));
    apply(&mut world, &mut binding, &mut press, decode(&waypoint.encode()));
    let first = waypoint_views.publish(&world.waypoints, world.current_level()).unwrap();
    assert_eq!((first.object, first.current_level), (91, Some(1)));
    apply(&mut world, &mut binding, &mut press, decode(&edge_room));
    let edge = waypoint_views.publish(&world.waypoints, world.current_level()).unwrap();
    assert_eq!((edge.opened, edge.history, edge.current_level), (first.opened, first.history, None));
    assert_eq!(world.waypoints.close(), Some(91));
    assert!(waypoint_views.publish(&world.waypoints, world.current_level()).is_none());
    apply(&mut world, &mut binding, &mut press, decode(&remove_edge));

    // 0x51, original Bank class, placeholder GUID 77 and a deterministic same-frame draw surface.
    let bank = [0x51, 2, 77, 0, 0, 0, 0x0b, 1, 0x0e, 0x16, 0x94, 0x15, 0, 0];
    apply(&mut world, &mut binding, &mut press, decode(&bank));
    let live = binding.pickables(WorldFacts::of(&world));
    let key = live[0].key;
    let screen = [1920., 1080.];
    let view = GameplayView::new(Some(Position { x: 5646, y: 5524 }), screen, ViewPan::Closed).unwrap();
    let drawn = drawn_from_supplier(&[(key.supplier_key().unwrap(), [900., 420., 120., 120.])]);
    assert_eq!(pick_world([], object_candidates(&live, &drawn, &view), [960., 500.]), Some(WorldPick::Object(key)));
    let start = |world: &ClientWorld, key: ObjectKey, binding: &StashBinding, stash: &StashSession, guard: &mut StashGuard, now| {
        let target = object_target(key, binding, WorldFacts::of(world), HeldInteraction::default()).unwrap();
        guard.open(target, &world.stash_facts(stash.is_open(), false), now).unwrap()
    };
    assert_eq!(start(&world, key, &binding, &stash, &mut guard, 0).encode(), [0x13, 2, 0, 0, 0, 77, 0, 0, 0]);
    press.sent(key);
    assert!(!stash.is_open());
    apply(&mut world, &mut binding, &mut press, decode(&edge_room));
    assert_eq!(world.in_town(), None);
    assert_eq!(object_target(key, &binding, WorldFacts::of(&world), HeldInteraction::default()), Err(PointerRefusal::NotEligible));
    assert!(reply(&mut world, &mut binding, &mut press, &mut guard, &mut stash, 16).is_none());
    assert!(!stash.is_open());

    apply(&mut world, &mut binding, &mut press, decode(&remove_edge));
    let sent = start(&world, key, &binding, &stash, &mut guard, 1);
    press.sent(key);
    let done = reply(&mut world, &mut binding, &mut press, &mut guard, &mut stash, 16).unwrap();
    assert_eq!((done.command, done.outcome), (sent, StashOutcome::Confirmed));
    assert!(stash_views.publish(&stash, &mut world.items, &world.hud.attributes, Variant::Expansion).is_some());

    for (id, value) in [(12, 12), (14, 100), (15, 50)] {
        apply(&mut world, &mut binding, &mut press, decode(&[0x1d, id, value]));
    }
    let opened = stash.opened().unwrap();
    let queued = crate::presentation::Action::StashDeposit { opened, amount: 1 };
    let known = world.stash_facts(stash.is_open(), false);
    assert!(queued.matches_stash(stash.opened(), known.in_town));
    assert_eq!(guard.deposit(5, &known, 2).unwrap().encode(), [0x4f, 20, 0, 0, 0, 5, 0]);
    apply(&mut world, &mut binding, &mut press, decode(&[0x1d, 15, 55]));
    assert_eq!(guard.on_attribute(15, world.hud.attributes[&15]).unwrap().outcome, StashOutcome::Confirmed);
    inventory.set_open_page(crate::cube_actions::open_page(stash.is_open(), false));
    inventory.set_in_town(world.in_town() == Some(true));
    assert_eq!(
        inventory.on_stash_cursor_place(7, 0, 0, &world.items, [6, 8], 2),
        Err(Rejected::Stash(StashMoveRejected::UnknownItem)),
    );

    for (room, expected) in [(edge_room, None), ([0x08, 10, 0, 7, 0, 1], Some(false))] {
        if expected == Some(false) {
            apply(&mut world, &mut binding, &mut press, decode(&[0x0a, 2, 77, 0, 0, 0]));
        }
        apply(&mut world, &mut binding, &mut press, decode(&room));
        let facts = world.stash_facts(stash.is_open(), false);
        assert_eq!(facts.in_town, expected);
        assert_eq!(guard.deposit(1, &facts, 3), Err(StashRefusal::NotInTown));
        assert_eq!(guard.withdraw(1, &facts, 3), Err(StashRefusal::NotInTown));
        assert_eq!(guard.pending(), None);
        assert!(!queued.matches_stash(stash.opened(), facts.in_town));
        if expected.is_none() {
            assert_eq!(guard.close(&facts), Ok(StashCommand::Close));
        }
        assert_eq!(stash.leave_town(facts.in_town), expected == Some(false));
        inventory.set_stash_generation(stash.opened());
        inventory.set_open_page(crate::cube_actions::open_page(stash.is_open(), false));
        inventory.set_in_town(world.in_town() == Some(true));
        assert_eq!(
            inventory.on_stash_cursor_place(7, 0, 0, &world.items, [6, 8], 3),
            Err(Rejected::Stash(StashMoveRejected::StashClosed)),
        );
        assert_eq!(world.waypoints.availability().unwrap().is_activated(3), Some(false));
        assert_eq!(world.waypoints.availability().unwrap().is_activated(1), Some(true));
        assert!(waypoint_views.publish(&world.waypoints, world.current_level()).is_none());
    }

    assert!(stash_views.publish(&stash, &mut world.items, &world.hud.attributes, Variant::Expansion).is_none());
    apply(&mut world, &mut binding, &mut press, decode(&town_room));
    apply(&mut world, &mut binding, &mut press, decode(&remove_edge));
    assert_eq!(world.in_town(), Some(true));
    assert!(stash.opened().is_none());
    apply(&mut world, &mut binding, &mut press, decode(&bank));
    let rebound = binding.pickables(WorldFacts::of(&world))[0].key;
    assert_ne!(key, rebound);
    let sent = start(&world, rebound, &binding, &stash, &mut guard, 4);
    press.sent(rebound);
    let done = reply(&mut world, &mut binding, &mut press, &mut guard, &mut stash, 16).unwrap();
    assert_eq!((done.command, done.outcome), (sent, StashOutcome::Confirmed));
    assert_ne!(stash.opened(), Some(opened));
    assert!(!queued.matches_stash(stash.opened(), world.in_town()));
    assert!(crate::presentation::Action::StashDeposit { opened: stash.opened().unwrap(), amount: 1 }
        .matches_stash(stash.opened(), world.in_town()));
    assert_eq!(guard.close(&world.stash_facts(stash.is_open(), false)), Ok(StashCommand::Close));
    stash.close();
    apply(&mut world, &mut binding, &mut press, WorldEvent::ActLoaded { act: 1, area: 40, seed: 3101 });
    assert_eq!(world.in_town(), None);
    assert_eq!(world.waypoints.availability().unwrap().is_activated(1), Some(true));
    assert!(waypoint_views.publish(&world.waypoints, world.current_level()).is_none());
}

#[test]
fn queued_bank_actions_require_the_current_open_and_confirmed_town() {
    use crate::presentation::Action;
    use d2r_ui::inventory::Location;
    use d2r_ui::stash_panel::{StashMove, StashPlace};

    let mut stash = StashSession::default();
    stash.on_trade_ui(16);
    let opened = stash.opened().unwrap();
    let cell = StashPlace::Stash { column: 0, row: 0 };
    let actions = [
        Action::MoveStashItem {
            opened,
            request: StashMove { item_id: 7, from: cell, to: StashPlace::Inventory(Location::Bag { column: 1, row: 1 }) },
        },
        Action::PlaceCursorInStash { opened, item_id: 7, column: 0, row: 0 },
        Action::DropCarriedItem { item_id: 7, from: cell, stash_opened: Some(opened) },
        Action::StashWithdraw { opened, amount: 1 },
        Action::StashDeposit { opened, amount: 1 },
    ];
    let close = Action::CloseStash { opened };
    for action in actions {
        assert!(action.matches_stash(stash.opened(), Some(true)));
        assert!(!action.matches_stash(stash.opened(), None));
        assert!(!action.matches_stash(stash.opened(), Some(false)));
    }
    assert!(!Action::DropCarriedItem { item_id: 7, from: cell, stash_opened: None }.matches_stash(stash.opened(), Some(true)));
    assert!(!stash.leave_town(None));
    assert!(close.matches_stash(stash.opened(), None));
    assert!(stash.leave_town(Some(false)));
    assert!(!stash.leave_town(Some(false)));
    assert_eq!(stash.opened(), None);
    assert!(!close.matches_stash(stash.opened(), Some(true)));

    // Returning to town alone grants no open. The next confirmed reply creates
    // a new generation even when the rendered Bank and item GUIDs are unchanged.
    assert!(actions.into_iter().all(|a| !a.matches_stash(stash.opened(), Some(true))));
    stash.on_trade_ui(16);
    let reopened = stash.opened().unwrap();
    assert_ne!(opened, reopened);
    assert!(actions.into_iter().all(|a| !a.matches_stash(stash.opened(), Some(true))));
    assert!(!close.matches_stash(stash.opened(), Some(true)));
    assert!(Action::StashDeposit { opened: reopened, amount: 1 }.matches_stash(stash.opened(), Some(true)));
    assert!(Action::CloseStash { opened: reopened }.matches_stash(stash.opened(), None));
    stash.on_trade_ui(17);
    stash.on_trade_ui(16);
    assert!(!Action::CloseStash { opened: reopened }.matches_stash(stash.opened(), Some(true)));
    assert!(!Action::StashWithdraw { opened: reopened, amount: 1 }.matches_stash(stash.opened(), Some(true)));
    assert!(Action::DropGold { amount: 1 }.matches_stash(None, None));
}

#[test]
#[ignore = "requires installed town tables and Bank geometry"]
fn installed_town_unload_retires_bank_and_miss_before_replacement_rooms() {
    use d2_gs::combat_results::decode_offline_world;
    use d2_gs::monsters::{Life128, MonsterAssign, MonsterClassId, MonsterPacket, ServerUnitId, mode};

    let files = d2r_assets::gamefiles::require();
    let mut world = ClientWorld::new("Sage");
    let towns = world.towns.as_ref().expect("installed actinfo.txt and levels.txt");
    assert_eq!(towns.ids().collect::<Vec<_>>(), [1, 40, 75, 103, 109]);
    let mut binding = StashBinding::new(Some(StashGeometry::load(files).expect("installed Bank geometry")));
    let mut press = StashOpenConfirmation::default();
    let mut guard = StashGuard::new();
    let mut stash = StashSession::default();

    let act1 = [0x03, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0];
    let act2 = [0x03, 1, 1, 0, 0, 0, 40, 0, 0, 0, 0, 0];
    let camp = [0x07, 10, 0, 7, 0, 1];
    let bank = [0x51, 2, 77, 0, 0, 0, 0x0b, 1, 0x0e, 0x16, 0x94, 0x15, 0, 0];
    let wilderness = [0x07, 12, 0, 7, 0, 41];
    let wilderness_removed = [0x08, 12, 0, 7, 0, 41];
    let replacement_town = [0x07, 20, 0, 7, 0, 40];
    let unload = [0x05];

    for packet in [&act1[..], &camp, &bank] {
        apply(&mut world, &mut binding, &mut press, decode(packet));
    }
    assert_eq!((world.in_town(), world.current_level(), world.town_level()), (Some(true), Some(1), Some(1)));
    let bank_key = binding.pickables(WorldFacts::of(&world))[0].key;
    let target = object_target(bank_key, &binding, WorldFacts::of(&world), HeldInteraction::default()).unwrap();
    let command = guard.open(target, &world.stash_facts(false, false), 0).unwrap();
    assert_eq!(command.encode(), [0x13, 2, 0, 0, 0, 77, 0, 0, 0]);
    press.sent(bank_key);

    // An abbreviated saved stream still contains the old room when its explicit unload arrives.
    apply(&mut world, &mut binding, &mut press, decode(&unload));
    assert_eq!((world.in_town(), world.current_level(), world.town_level()), (None, None, None));
    assert_eq!(
        object_target(bank_key, &binding, WorldFacts::of(&world), HeldInteraction::default()),
        Err(PointerRefusal::NotEligible),
    );
    assert!(reply(&mut world, &mut binding, &mut press, &mut guard, &mut stash, 16).is_none());
    assert!(!stash.is_open());

    apply(&mut world, &mut binding, &mut press, decode(&act2));
    assert_eq!((world.in_town(), world.current_level(), world.town_level()), (None, None, None));
    apply(&mut world, &mut binding, &mut press, decode(&wilderness));
    assert_eq!(world.in_town(), Some(false));

    let local = 0x35;
    let monster = ServerUnitId(0x62);
    let position = Position { x: 6000, y: 6100 };
    for event in [
        WorldEvent::PlayerAssigned { id: local, class: 3, name: b"Sage".to_vec(), position },
        WorldEvent::Monster(MonsterPacket::Assign(MonsterAssign {
            id: monster,
            class: MonsterClassId(0),
            position,
            life: Life128(128),
            bits: vec![mode::NEUTRAL],
        })),
    ] {
        apply(&mut world, &mut binding, &mut press, event);
    }
    let packet = [0xAD, 0x35, 0, 0, 0, 0x62, 0, 0, 0, 0x08, 0, 0xA6];
    let (miss, consumed) = decode_offline_world(&packet).unwrap().unwrap();
    assert_eq!(consumed, packet.len());
    let cue = world.confirmed_attack_miss(&miss, true).expect("known wilderness");
    assert_eq!(cue.target.id, monster);

    for retire in [&wilderness_removed[..], &unload] {
        apply(&mut world, &mut binding, &mut press, decode(retire));
        assert_eq!((world.in_town(), world.current_level()), (None, None));
        assert_eq!(world.player_id, Some(local));
        assert!(world.monsters.get(monster).is_some_and(|unit| unit.alive() && unit.spawn == cue.target_spawn));
        assert!(world.confirmed_attack_miss(&miss, true).is_none(), "the live target alone cannot qualify the miss");
        if retire == wilderness_removed.as_slice() {
            apply(&mut world, &mut binding, &mut press, decode(&wilderness));
            assert_eq!(world.confirmed_attack_miss(&miss, true), Some(cue));
        }
    }
    apply(&mut world, &mut binding, &mut press, decode(&act2));
    assert_eq!((world.in_town(), world.current_level()), (None, None));
    apply(&mut world, &mut binding, &mut press, decode(&replacement_town));
    assert_eq!((world.in_town(), world.current_level(), world.town_level()), (Some(true), Some(40), Some(40)));
    assert!(world.confirmed_attack_miss(&miss, true).is_none());
}
