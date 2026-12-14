//! NET.client-wiring.c2s.63.slot-confirmation: the typed receipt of an owned `StoredToBelt` (client 0x63).
//!
//! 0x63 names only the bag item; the server chooses the belt slot. Classic `SCMD_0x63_ItemToBeltAuto` answers a
//! success with the owner-bearing 0x9D/05 container removal and then 0x9C/0E into the chosen slot. d2-proto's
//! `BeltGuard` settles the request on any owned `PutInBelt` of the same GUID, whether or not the packet decoded a
//! destination. The client settles it only on the server's decoded destination:
//! - Confirmed: the pending item's `PutInBelt` with mode InBelt and a decoded slot, and the item registry (applied
//!   before the guard) holds that same local item in exactly that belt slot. Only then the place cue plays.
//! - A same-GUID `PutInBelt` without a decoded destination, or one the registry does not hold in that slot, ends the
//!   request `NotUsed` without a cue: no placement is claimed.
//! - Source retirement: the pending item removed (unit type 4) or reassigned to another holder before its belt
//!   receipt ends the request `OwnershipLost` at once instead of keeping the belt busy until the timeout.
//!
//! Refusals stay the guard's (0x5A event 14 or the silent timeout). Other belt commands pass unchanged. No server or
//! protocol change (1.14d wire).

use d2_gs::belt_commands::{BeltCommand, BeltCompletion, BeltGuard, BeltItemEvent};
use d2_gs::item_commands::{ItemAction, ItemGuid, ItemMode, Outcome};

use crate::live_items::{LiveItems, Place};

/// Feed one decoded item packet to `guard` after `items` applied it; qualifies a pending `StoredToBelt`.
pub fn on_item_packet(guard: &mut BeltGuard, event: &BeltItemEvent, items: &LiveItems) -> Option<BeltCompletion> {
    let pending = guard.pending();
    let done = guard.on_item_packet(event);
    let Some(command @ BeltCommand::StoredToBelt { item }) = pending else { return done };
    if event.header.item != item {
        return done;
    }
    match done {
        Some(d) if d.command == command && d.outcome == Outcome::Confirmed => {
            if destination(event, items, item) {
                Some(d)
            } else {
                Some(BeltCompletion { command, outcome: Outcome::NotUsed, cue: None })
            }
        }
        Some(d) => Some(d),
        None if guard.pending() == pending && items.get(item.0).is_some_and(|i| !items.is_local(i)) => {
            guard.cancel();
            Some(BeltCompletion { command, outcome: Outcome::OwnershipLost, cue: None })
        }
        None => None,
    }
}

/// Feed the server's removal of an item unit (unit type 4); retires a pending `StoredToBelt` of that item.
pub fn on_unit_removed(guard: &mut BeltGuard, item: ItemGuid) -> Option<BeltCompletion> {
    let pending = guard.pending();
    let done = guard.on_unit_removed(item);
    match pending {
        Some(command @ BeltCommand::StoredToBelt { item: wanted }) if done.is_none() && wanted == item && guard.pending() == pending => {
            guard.cancel();
            Some(BeltCompletion { command, outcome: Outcome::OwnershipLost, cue: None })
        }
        _ => done,
    }
}

/// The packet decoded the server-chosen belt slot and the registry holds the same local item there.
fn destination(event: &BeltItemEvent, items: &LiveItems, item: ItemGuid) -> bool {
    event.header.action == ItemAction::PutInBelt
        && event.mode == Some(ItemMode::InBelt)
        && event.slot.is_some_and(|slot| {
            items.get(item.0).is_some_and(|i| items.is_local(i) && i.place == Place::Belt(slot.get()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_items::tests::{bits, code, live, owned, stored, F, ME};
    use d2_gs::belt_commands::{BeltContext, BeltInput, ItemFacts};
    use d2_gs::item_commands::{Cursor, SoundCue};
    use d2_items::items::{InvPage, ItemAction as WireAction, ItemMode as WireMode, ItemPacket};

    const POT: u32 = 0x50;
    const UNIT_PLAYER: u8 = 0;

    fn put_in_bag(id: u32) -> ItemPacket {
        owned(WireAction::PutInContainer, id, (UNIT_PLAYER, ME), bits(F, WireMode::Stored, stored(2, 1, Some(InvPage::Inventory)), code(b"hp1 ")))
    }

    fn leave_bag(id: u32) -> ItemPacket {
        owned(WireAction::RemoveFromContainer, id, (UNIT_PLAYER, ME), bits(F, WireMode::Stored, stored(2, 1, Some(InvPage::Inventory)), code(b"hp1 ")))
    }

    /// 0x9C/0E into belt slot `x`: the classic success receipt.
    fn into_belt(id: u32, x: u8) -> ItemPacket {
        let mut p = owned(WireAction::PutInBelt, id, (UNIT_PLAYER, ME), bits(F, WireMode::InBelt, stored(x, 0, None), code(b"hp1 ")));
        p.opcode = 0x9c;
        p.owner = None;
        p
    }

    struct Session {
        items: LiveItems,
        guard: BeltGuard,
    }

    impl Session {
        fn new() -> Self {
            let mut items = live();
            items.set_player(ME);
            let mut guard = BeltGuard::new();
            guard.set_player(ME);
            let mut s = Self { items, guard };
            assert_eq!(s.feed(put_in_bag(POT)), None);
            s
        }

        fn feed(&mut self, p: ItemPacket) -> Option<BeltCompletion> {
            self.items.apply(&p);
            on_item_packet(&mut self.guard, &BeltItemEvent::from_packet(&p), &self.items)
        }

        fn shift_click(&mut self) {
            let facts = |g: ItemGuid| {
                assert_eq!(g, ItemGuid(POT));
                ItemFacts { beltable: Some(true), size: Some([1, 1]), useable: Some(true), stored_page: Some(0) }
            };
            let ctx = BeltContext { cursor: Cursor::Empty, boxes: Some(4), other_request_pending: false, facts: &facts };
            assert_eq!(self.guard.request(BeltInput::ShiftLeftClickStored { item: ItemGuid(POT) }, &ctx, 0), Ok(STB));
        }
    }

    const STB: BeltCommand = BeltCommand::StoredToBelt { item: ItemGuid(POT) };

    #[test]
    fn stored_to_belt_confirms_only_the_decoded_server_slot_of_the_same_local_item() {
        let mut s = Session::new();
        s.shift_click();
        assert_eq!(s.feed(leave_bag(POT)), None, "the owner-bearing source removal alone settles nothing");
        assert!(s.guard.busy());
        let done = s.feed(into_belt(POT, 5)).expect("the belt receipt settles the request");
        assert_eq!(done, BeltCompletion { command: STB, outcome: Outcome::Confirmed, cue: Some(SoundCue::Place) });
        assert_eq!(s.items.get(POT).map(|i| i.place), Some(Place::Belt(5)), "the server-chosen slot, not a guessed one");
        assert_eq!(s.guard.slot_of(ItemGuid(POT)).map(|b| b.get()), Some(5));
    }

    #[test]
    fn an_action_only_put_in_belt_of_the_same_guid_claims_no_placement() {
        let mut s = Session::new();
        s.shift_click();
        let mut p = into_belt(POT, 5);
        p.item.mode = None;
        p.item.location = None;
        let done = s.feed(p).expect("the guard ends the request");
        assert_eq!(done, BeltCompletion { command: STB, outcome: Outcome::NotUsed, cue: None });
        assert!(!s.guard.busy());
    }

    #[test]
    fn an_unrelated_guid_or_a_delayed_receipt_does_not_settle_the_request() {
        let mut s = Session::new();
        s.shift_click();
        assert_eq!(s.feed(into_belt(POT + 1, 3)), None, "another item's belt receipt");
        assert!(s.guard.busy());
        assert_eq!(s.feed(into_belt(POT, 2)).map(|d| (d.outcome, d.cue)), Some((Outcome::Confirmed, Some(SoundCue::Place))));
        // A duplicate receipt after the request ended is not a second completion.
        assert_eq!(s.feed(into_belt(POT, 2)), None);
    }

    /// belt-actions.cursor-placement-field: a bag potion selected locally (no server cursor yet) and released on an
    /// empty belt slot. The window sends `MoveBagToBelt`; `Play::bag_to_belt` checks the destination, lifts the potion
    /// with 0x19, and after the confirmed cursor of the same birth `belt_after_pickup` asks the belt guard for the
    /// clicked slot (0x23). Only the server's decoded slot receipt ends it with the place cue.
    #[test]
    fn a_selected_bag_potion_reaches_the_clicked_empty_belt_slot_through_the_confirmed_cursor() {
        use crate::inventory_actions::{belt_after_pickup, BagBirth, Ended, InventoryActions, Report, Request};
        use d2_gs::belt_commands::BeltSlot;
        use d2_gs::d2gs::WorldEvent;
        use d2_gs::item_commands::ItemCommand;

        let mut s = Session::new();
        let mut inv = InventoryActions::new();
        inv.set_player(ME);
        assert_eq!(inv.on_world_event(&WorldEvent::Item(put_in_bag(POT)), &s.items, 0).report, None);
        let facts = |g: ItemGuid| {
            assert_eq!(g, ItemGuid(POT));
            ItemFacts { beltable: Some(true), size: Some([1, 1]), useable: Some(true), stored_page: Some(0) }
        };
        let birth = BagBirth::read(ME, s.items.get(POT).unwrap()).expect("a bag potion");
        assert_eq!(birth.cell, [2, 1]);

        // Play::bag_to_belt: the empty destination and the bag item are checked before any write.
        let ctx = BeltContext { cursor: inv.cursor(), boxes: Some(4), other_request_pending: inv.busy(), facts: &facts };
        assert_eq!(s.guard.check_bag_destination(ItemGuid(POT), 3, &ctx), Ok(()));
        assert!(!s.guard.busy(), "the check acquires no belt request");
        let lift = ItemCommand::PickUpStoredItem { item: ItemGuid(POT) };
        let step = inv.on_bag_to_belt(birth, 3, &s.items, 10).expect("the 0x19 lift");
        assert_eq!(step.send, Some(lift));
        inv.bag_pickup_written(lift);

        // The server's cursor receipt of the same birth ends the lift and rejoins the belt lane for slot 3.
        let on_cursor = owned(WireAction::RemoveFromContainer, POT, (UNIT_PLAYER, ME), bits(F, WireMode::OnCursor, stored(2, 1, Some(InvPage::Inventory)), code(b"hp1 ")));
        s.items.apply(&on_cursor);
        let step = inv.on_world_event(&WorldEvent::Item(on_cursor.clone()), &s.items, 20);
        let report = step.report.expect("the lift ended");
        assert_eq!((report.request, report.ended), (Request::PickBagForBelt { birth, slot: 3 }, Ended::Done));
        assert_eq!(on_item_packet(&mut s.guard, &BeltItemEvent::from_packet(&on_cursor), &s.items), None);
        assert_eq!((inv.cursor(), s.items.cursor().map(|c| c.id)), (Cursor::Holding(ItemGuid(POT)), Some(POT)));
        let input = belt_after_pickup(report, Some(ME), inv.cursor(), &s.items);
        assert_eq!(input, Some(BeltInput::LeftClick { slot: 3, shown: None }), "the press was not swallowed");
        // Another lifetime of the GUID on the cursor does not rejoin the belt lane.
        let stale = Report { request: Request::PickBagForBelt { birth: BagBirth { spawn: birth.spawn + 1, ..birth }, slot: 3 }, ..report };
        assert_eq!(belt_after_pickup(stale, Some(ME), inv.cursor(), &s.items), None);

        let ctx = BeltContext { cursor: inv.cursor(), boxes: Some(4), other_request_pending: inv.busy(), facts: &facts };
        let place = BeltCommand::PlaceCursorItem { item: ItemGuid(POT), slot: BeltSlot::new(3).unwrap() };
        assert_eq!(s.guard.request_polished(input.unwrap(), &ctx, 30, true), Ok(place));

        let receipt = into_belt(POT, 3);
        let done = s.feed(receipt.clone()).expect("the decoded slot receipt");
        assert_eq!(done, BeltCompletion { command: place, outcome: Outcome::Confirmed, cue: Some(SoundCue::Place) });
        let _ = inv.on_world_event(&WorldEvent::Item(receipt), &s.items, 40);
        assert_eq!(s.items.get(POT).map(|i| i.place), Some(Place::Belt(3)));
        assert_eq!((inv.cursor(), s.items.cursor().map(|c| c.id)), (Cursor::Empty, None));
        assert_eq!(s.guard.slot_of(ItemGuid(POT)).map(|b| b.get()), Some(3));
    }

    #[test]
    fn source_removal_or_foreign_reassignment_retires_the_pending_request() {
        let mut s = Session::new();
        s.shift_click();
        s.items.remove(POT);
        assert_eq!(
            on_unit_removed(&mut s.guard, ItemGuid(POT)),
            Some(BeltCompletion { command: STB, outcome: Outcome::OwnershipLost, cue: None })
        );
        assert!(!s.guard.busy());

        let mut s = Session::new();
        s.shift_click();
        let foreign = owned(WireAction::PutInContainer, POT, (UNIT_PLAYER, ME + 7), bits(F, WireMode::Stored, stored(0, 0, Some(InvPage::Inventory)), code(b"hp1 ")));
        assert_eq!(s.feed(foreign), Some(BeltCompletion { command: STB, outcome: Outcome::OwnershipLost, cue: None }));
        assert!(!s.guard.busy());
        // A later receipt of the reused GUID settles nothing.
        assert_eq!(s.feed(into_belt(POT, 1)), None);

        // An unrelated removal keeps the request.
        let mut s = Session::new();
        s.shift_click();
        assert_eq!(on_unit_removed(&mut s.guard, ItemGuid(POT + 1)), None);
        assert!(s.guard.busy());
    }
}
