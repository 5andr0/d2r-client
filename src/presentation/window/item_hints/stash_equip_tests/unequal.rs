//! Full bag, one free 2x2 stash rectangle, and unequal shields. Every item
//! receipt goes through both LiveItems and the request guard before the frame.
use super::*;
use crate::inventory_actions::Request;
use d2_gs::item_commands::EVENT_CANT_DO_THAT;

const BUCKLER: [u8; 2] = [2, 2];
const TOWER: [u8; 2] = [2, 3];
const ARM: StashPlace = StashPlace::Inventory(HAND);

fn tower_equipped(id: u32) -> ItemPacket {
    let at = ItemLocation::Stored { body_loc: WireLoc::LeftArm, x: 0, y: 0, page: None };
    packet(id, b"tow ", ItemAction::Equip, ItemMode::Equip, at)
}

// Check both views together so a stale copy in the other panel also fails.
fn assert_shield(s: &Snapshot, id: u32, size: [u8; 2], at: StashPlace) {
    let inventory = s.inventory.as_ref().unwrap().items.iter().map(|i| (i, StashPlace::Inventory(i.location)));
    let stash = s.stash.as_ref().unwrap().items.iter().map(|i| {
        let Location::Bag { column, row } = i.location else { panic!("equipment in stash") };
        (i, StashPlace::Stash { column, row })
    });
    let mut found = inventory.chain(stash).filter(|(i, _)| i.id == id).map(|(i, place)| (i.size, place));
    assert_eq!(found.next(), Some((size, at)), "shield {id}");
    assert_eq!(found.next(), None, "duplicate shield {id}");
}

fn setup(tower_in_stash: bool) -> Game {
    let mut g = Game::new();
    if tower_in_stash {
        // The extra row now belongs to the Tower Shield.
        g.items.remove(POTION);
        g.items.remove(NEW);
        let _ = g.receive(put(NEW, b"tow ", 0, 0, InvPage::Stash));
    } else {
        g.items.remove(WORN);
        let _ = g.receive(tower_equipped(WORN));
    }
    let before = g.snapshot();
    let inv = before.inventory.as_deref().unwrap();
    let stash = before.stash.as_deref().unwrap();
    assert_eq!(bag_cell_for(inv, [1, 1], &[], None), None);
    assert_eq!(stash_cell_for(stash, BUCKLER), Some([2, 4]));
    assert_eq!(stash_cell_for(stash, TOWER), None);
    assert_shield(&before, WORN, if tower_in_stash { BUCKLER } else { TOWER }, ARM);
    assert_shield(&before, NEW, if tower_in_stash { TOWER } else { BUCKLER }, SOURCE);
    let incoming = stash.items.iter().find(|i| i.id == NEW).unwrap();
    assert_eq!(equip_target(incoming, inv, &g.app.ui.as_ref().unwrap().tables), Some((body_loc::LEFT_ARM, Some(WORN))));
    g.hover(&before, tower_in_stash);
    g
}

fn assert_held(g: &mut Game, id: u32, size: [u8; 2], step: Step, expected: ItemCommand) {
    assert_eq!((step.send, step.report), (Some(expected), None));
    assert!(g.guard.busy());
    assert_eq!(g.guard.cursor(), Cursor::Holding(ItemGuid(id)));
    let held = g.snapshot();
    let cursor = held.cursor_item.as_ref().unwrap();
    assert_eq!((cursor.id, cursor.size), (id, Some(size)));
    assert!(!held.bag_belt_cursor_empty);
    let inv = held.inventory.as_ref().unwrap();
    assert!(!inv.items.iter().any(|i| i.location == HAND || i.id == id));
    assert!(!held.stash.as_ref().unwrap().items.iter().any(|i| i.id == id));
    if id == WORN {
        assert_shield(&held, NEW, TOWER, SOURCE);
    } else {
        assert_shield(&held, WORN, BUCKLER, SPACE);
    }
    g.accept(held);
    assert_eq!(g.draw(), [], "waiting for a placement receipt");
}

fn idle_snapshot(g: &mut Game) -> Snapshot {
    assert!(!g.guard.busy());
    assert_eq!(g.guard.guard().pending(), None);
    assert_eq!(g.guard.cursor(), Cursor::Empty);
    assert!(g.items.cursor().is_none());
    let s = g.snapshot();
    assert!(s.bag_belt_cursor_empty && s.cursor_item.is_none());
    assert_eq!(bag_cell_for(s.inventory.as_deref().unwrap(), [1, 1], &[], None), None);
    s
}

fn finish_move(g: &mut Game, receipt: ItemPacket, action: Action) -> Snapshot {
    let Action::MoveStashItem { request, .. } = action else { panic!("{action:?}") };
    let step = g.receive(receipt);
    assert_eq!(step.send, None);
    let report = step.report.unwrap();
    // A confirmed restore also ends the original request with Done.
    assert_eq!((report.request, report.ended), (Request::Stash(request), Ended::Done));
    idle_snapshot(g)
}

fn assert_quiet(g: &mut Game, s: Snapshot) {
    for frame in [s.clone(), s] {
        g.accept(frame);
        assert_eq!(g.draw(), []);
        let ui = g.app.ui.as_ref().unwrap();
        assert!(ui.quick.follow.is_none() && ui.stash_press.is_none() && !ui.stash.has_selection());
    }
}

fn lift_buckler() -> Game {
    let mut g = setup(true);
    let press = g.shift_click(&[stash_move(WORN, ARM, SPACE)]);
    assert_eq!(g.dispatch(press[0]), ItemCommand::UnequipToCursor { loc: BodyLoc::LeftArm });
    let waiting = g.snapshot();
    assert_shield(&waiting, WORN, BUCKLER, ARM);
    assert_shield(&waiting, NEW, TOWER, SOURCE);
    g.accept(waiting);
    assert_eq!(g.draw(), []);
    let lifted = g.receive(packet(WORN, b"buc ", ItemAction::Unequip, ItemMode::OnCursor, stored(0, 0, None)));
    let place = ItemCommand::PlaceCursorItem { item: ItemGuid(WORN), cell: GridCell { x: 2, y: 4 }, page: StoragePage::Stash };
    assert_held(&mut g, WORN, BUCKLER, lifted, place);
    g
}

fn tower_pickup() -> ItemPacket {
    packet(NEW, b"tow ", ItemAction::RemoveFromContainer, ItemMode::OnCursor, stored(0, 0, Some(InvPage::Stash)))
}

fn lift_tower() -> Game {
    let mut g = lift_buckler();
    let placed = finish_move(&mut g, put(WORN, b"buc ", 2, 4, InvPage::Stash), stash_move(WORN, ARM, SPACE));
    assert_shield(&placed, WORN, BUCKLER, SPACE);
    assert_shield(&placed, NEW, TOWER, SOURCE);
    assert!(!placed.inventory.as_ref().unwrap().items.iter().any(|i| i.location == HAND));
    g.accept(placed.clone());
    let actions = g.draw();
    assert_eq!(actions, [stash_move(NEW, SOURCE, ARM)]);
    assert_eq!(g.dispatch(actions[0]), ItemCommand::PickUpStoredItem { item: ItemGuid(NEW) });
    g.accept(placed);
    assert_eq!(g.draw(), [], "duplicate placement snapshot must not repeat pickup");
    let picked = g.receive(tower_pickup());
    let equip = ItemCommand::EquipCursorItem { item: ItemGuid(NEW), loc: BodyLoc::LeftArm };
    assert_held(&mut g, NEW, TOWER, picked, equip);
    g
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_full_bag_equips_tower_once_after_buckler_lands() {
    let mut g = lift_tower();
    let duplicate = g.receive(tower_pickup());
    assert_eq!((duplicate.send, duplicate.report), (None, None), "duplicate pickup must not repeat equip");
    assert!(g.guard.busy());
    let held = g.snapshot();
    g.accept(held);
    assert_eq!(g.draw(), []);
    let done = finish_move(&mut g, tower_equipped(NEW), stash_move(NEW, SOURCE, ARM));
    assert_shield(&done, WORN, BUCKLER, SPACE);
    assert_shield(&done, NEW, TOWER, ARM);
    assert_quiet(&mut g, done);
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_full_bag_refused_buckler_placement_restores_hand_without_pickup() {
    let mut g = lift_buckler();
    let refused = g.guard.on_event_message(EVENT_CANT_DO_THAT, &g.items, 1);
    let restore = ItemCommand::EquipCursorItem { item: ItemGuid(WORN), loc: BodyLoc::LeftArm };
    assert_held(&mut g, WORN, BUCKLER, refused, restore);
    let done = finish_move(&mut g, equipped(WORN), stash_move(WORN, ARM, SPACE));
    assert_shield(&done, WORN, BUCKLER, ARM);
    assert_shield(&done, NEW, TOWER, SOURCE);
    assert_quiet(&mut g, done);
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_full_bag_refused_tower_equip_restores_source_without_retry() {
    let mut g = lift_tower();
    let refused = g.guard.on_event_message(EVENT_CANT_DO_THAT, &g.items, 1);
    let restore = ItemCommand::PlaceCursorItem { item: ItemGuid(NEW), cell: GridCell { x: 0, y: 0 }, page: StoragePage::Stash };
    assert_held(&mut g, NEW, TOWER, refused, restore);
    let done = finish_move(&mut g, put(NEW, b"tow ", 0, 0, InvPage::Stash), stash_move(NEW, SOURCE, ARM));
    assert_shield(&done, WORN, BUCKLER, SPACE);
    assert_shield(&done, NEW, TOWER, SOURCE);
    assert!(!done.inventory.as_ref().unwrap().items.iter().any(|i| i.location == HAND));
    assert_quiet(&mut g, done);
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_full_bag_worn_tower_refuses_buckler_before_unequip() {
    let mut g = setup(false);
    g.shift_click(&[]);
    let unchanged = idle_snapshot(&mut g);
    assert_shield(&unchanged, WORN, TOWER, ARM);
    assert_shield(&unchanged, NEW, BUCKLER, SOURCE);
    assert_quiet(&mut g, unchanged);
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_full_bag_retries_after_refused_unequip_without_a_lift() {
    use crate::inventory_actions::{Failure, Stage};

    let mut g = setup(true);
    let first = stash_move(WORN, ARM, SPACE);
    let Action::MoveStashItem { request, .. } = first else { unreachable!() };
    let command = ItemCommand::UnequipToCursor { loc: BodyLoc::LeftArm };
    let arrival = g.items.hand_arrival(WORN).unwrap();
    // Two identical refusals require distinct receipts. A repeated publication
    // of the first receipt must not cancel the next in-flight command.
    for serial in 1..=2 {
        let press = g.shift_click(&[first]);
        assert_eq!(g.dispatch(press[0]), command);
        let pending = g.app.ui.as_ref().unwrap().quick.follow.unwrap();
        let waiting = g.snapshot();
        g.accept(waiting);
        assert_eq!(g.app.ui.as_ref().unwrap().quick.follow, Some(pending));

        let refused = g.guard.on_event_message(EVENT_CANT_DO_THAT, &g.items, 2);
        assert_eq!(refused.send, None);
        let report = refused.report.unwrap();
        assert_eq!(report.request, Request::Stash(request));
        assert_eq!(report.ended, Ended::Failed {
            stage: Stage::PickUp, command, failure: Failure::CantDoThat, cursor: Cursor::Empty,
        });
        let done = idle_snapshot(&mut g);
        assert_eq!(done.stash_unequip_refusal, Some((serial, OPEN, request)));
        assert_eq!(g.items.hand_arrival(WORN), Some(arrival));
        assert_shield(&done, WORN, BUCKLER, ARM);
        assert_shield(&done, NEW, TOWER, SOURCE);
        g.publisher.publish(done);
        let latest = g.snapshot();
        g.publisher.publish(latest);
        g.app.read_snapshot();
        assert!(g.app.ui.as_ref().unwrap().quick.follow.is_none(), "retire before timeout polling");
        assert_eq!(g.draw(), [], "only a new press may retry");
        assert!(pending.1.elapsed() < FOLLOW_TIMEOUT);
    }
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_full_bag_retries_after_coalesced_restore_but_waits_before_receipt() {
    let mut g = setup(true);
    let first = stash_move(WORN, ARM, SPACE);
    let unequip = ItemCommand::UnequipToCursor { loc: BodyLoc::LeftArm };
    let lift = || packet(WORN, b"buc ", ItemAction::Unequip, ItemMode::OnCursor, stored(0, 0, None));
    let place = ItemCommand::PlaceCursorItem { item: ItemGuid(WORN), cell: GridCell { x: 2, y: 4 }, page: StoragePage::Stash };
    let original = g.items.hand_arrival(WORN).unwrap();
    let press = g.shift_click(&[first]);
    let pending = g.app.ui.as_ref().unwrap().quick.follow.unwrap();
    assert_eq!(g.dispatch(press[0]), unequip);

    // An unrelated publication while Unequip is outstanding must not enable a second request.
    let mut waiting = g.snapshot();
    waiting.gold = Some(1);
    assert_shield(&waiting, WORN, BUCKLER, ARM);
    assert_shield(&waiting, NEW, TOWER, SOURCE);
    g.accept(waiting);
    g.shift_click(&[]);
    assert_eq!(g.app.ui.as_ref().unwrap().quick.follow, Some(pending));
    assert!(g.guard.busy());
    assert_eq!(g.guard.cursor(), Cursor::Empty);

    // The guard sees every receipt. Publish the lift, but let the restore overtake its wake.
    let lifted = g.receive(lift());
    assert_eq!((lifted.send, lifted.report), (Some(place), None));
    assert_eq!(g.items.hand_arrival(WORN), None);
    let held = g.snapshot();
    assert_eq!(held.cursor_item.as_ref().unwrap().id, WORN);
    g.publisher.publish(held);
    let refused = g.guard.on_event_message(EVENT_CANT_DO_THAT, &g.items, 1);
    let restore = ItemCommand::EquipCursorItem { item: ItemGuid(WORN), loc: BodyLoc::LeftArm };
    assert_eq!((refused.send, refused.report), (Some(restore), None));
    let done = finish_move(&mut g, equipped(WORN), first);
    assert!(g.items.hand_arrival(WORN).unwrap() > original);
    assert_shield(&done, WORN, BUCKLER, ARM);
    assert_shield(&done, NEW, TOWER, SOURCE);
    g.publisher.publish(done.clone());
    g.app.read_snapshot();
    assert!(g.app.shared.take_latest().is_none());
    let ui = g.app.ui.as_ref().unwrap();
    assert!(Arc::ptr_eq(ui.snapshot.inventory.as_ref().unwrap(), done.inventory.as_ref().unwrap()));
    assert!(ui.snapshot.cursor_item.is_none() && ui.snapshot.bag_belt_cursor_empty);
    let retired = ui.quick.follow.is_none();
    assert_eq!(g.draw(), [], "a restore must not pick up the Tower Shield");
    assert!(pending.1.elapsed() < FOLLOW_TIMEOUT, "retry must precede expiry");
    let retry = g.shift_click(&[first]);
    assert!(retired, "the restored hand must retire the original follow-up before polling");
    assert_eq!(g.dispatch(retry[0]), unequip);

    // Coalescing on a successful retry must still allow exactly one pickup.
    assert_eq!(g.receive(lift()).send, Some(place));
    let placed = finish_move(&mut g, put(WORN, b"buc ", 2, 4, InvPage::Stash), first);
    g.accept(placed.clone());
    let second = stash_move(NEW, SOURCE, ARM);
    assert_eq!(g.draw(), [second]);
    g.accept(placed);
    assert_eq!(g.draw(), []);
    assert_eq!(g.dispatch(second), ItemCommand::PickUpStoredItem { item: ItemGuid(NEW) });
    assert_eq!(g.receive(tower_pickup()).send, Some(ItemCommand::EquipCursorItem { item: ItemGuid(NEW), loc: BodyLoc::LeftArm }));
    let equipped = finish_move(&mut g, tower_equipped(NEW), second);
    assert_shield(&equipped, WORN, BUCKLER, SPACE);
    assert_shield(&equipped, NEW, TOWER, ARM);
    assert_quiet(&mut g, equipped);
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_full_bag_helmet_retries_after_coalesced_restore() {
    const HEAD_LOC: Location = Location::Equipment(body_loc::HEAD);
    const HEAD: StashPlace = StashPlace::Inventory(HEAD_LOC);
    let head_equipped = |id: u32| {
        packet(
            id,
            b"cap ",
            ItemAction::Equip,
            ItemMode::Equip,
            ItemLocation::Stored { body_loc: WireLoc::Head, x: 0, y: 0, page: None },
        )
    };
    let mut g = Game::with_pair(head_equipped(WORN), put(NEW, b"cap ", 0, 0, InvPage::Stash));
    let before = g.snapshot();
    assert_eq!(bag_cell_for(before.inventory.as_deref().unwrap(), [1, 1], &[], None), None);
    assert_eq!(stash_cell_for(before.stash.as_deref().unwrap(), BUCKLER), Some([2, 4]));
    g.hover(&before, true);

    let first = stash_move(WORN, HEAD, SPACE);
    let unequip = ItemCommand::UnequipToCursor { loc: BodyLoc::Head };
    let lift = || packet(WORN, b"cap ", ItemAction::Unequip, ItemMode::OnCursor, stored(0, 0, None));
    let place = ItemCommand::PlaceCursorItem { item: ItemGuid(WORN), cell: GridCell { x: 2, y: 4 }, page: StoragePage::Stash };
    let original = g.items.equip_arrival(WORN).unwrap();

    let press = g.shift_click(&[first]);
    let pending = g.app.ui.as_ref().unwrap().quick.follow.unwrap();
    assert_eq!(g.dispatch(press[0]), unequip);

    // Coalesced restore on the Head slot: cursor lift + refusal + restore back onto Head before window reads snapshot.
    let lifted = g.receive(lift());
    assert_eq!((lifted.send, lifted.report), (Some(place), None));
    assert_eq!(g.items.equip_arrival(WORN), None);
    let held = g.snapshot();
    g.publisher.publish(held);
    let refused = g.guard.on_event_message(EVENT_CANT_DO_THAT, &g.items, 1);
    let restore = ItemCommand::EquipCursorItem { item: ItemGuid(WORN), loc: BodyLoc::Head };
    assert_eq!((refused.send, refused.report), (Some(restore), None));
    let done = finish_move(&mut g, head_equipped(WORN), first);
    assert!(g.items.equip_arrival(WORN).unwrap() > original);
    g.publisher.publish(done);
    g.app.read_snapshot();
    assert!(g.app.ui.as_ref().unwrap().quick.follow.is_none(), "restored helmet must retire follow-up before polling");
    assert_eq!(g.draw(), []);
    assert!(pending.1.elapsed() < FOLLOW_TIMEOUT);

    // Immediate Shift retry must emit MoveStashItem for the helmet from Equipment(1) to stash (2, 4) and finish the swap.
    let retry = g.shift_click(&[first]);
    assert_eq!(g.dispatch(retry[0]), unequip);
    assert_eq!(g.receive(lift()).send, Some(place));
    let placed = finish_move(&mut g, put(WORN, b"cap ", 2, 4, InvPage::Stash), first);
    g.accept(placed);
    let second = stash_move(NEW, SOURCE, HEAD);
    assert_eq!(g.draw(), [second]);
    assert_eq!(g.dispatch(second), ItemCommand::PickUpStoredItem { item: ItemGuid(NEW) });
    let picked = g.receive(packet(NEW, b"cap ", ItemAction::RemoveFromContainer, ItemMode::OnCursor, stored(0, 0, Some(InvPage::Stash))));
    assert_eq!(picked.send, Some(ItemCommand::EquipCursorItem { item: ItemGuid(NEW), loc: BodyLoc::Head }));
    let swapped = finish_move(&mut g, head_equipped(NEW), second);
    assert!(swapped.inventory.as_ref().unwrap().items.iter().any(|i| i.id == NEW && i.location == HEAD_LOC));
    assert!(swapped.stash.as_ref().unwrap().items.iter().any(|i| i.id == WORN && i.location == (Location::Bag { column: 2, row: 4 })));
    assert_quiet(&mut g, swapped);
}
