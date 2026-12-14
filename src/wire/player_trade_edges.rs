//! The player trade edge cases the two-client run did not reach, as CPU tests. Each test drives `Wire`
//! (`session_step`) and the item registry (`ClientWorld::apply`) with the 1.14d server's packet sequences (public
//! D2MOO reconstruction `PlrTrade.cpp`, described in the module note of `player_trade.rs`) and checks the trade view,
//! the 0x4F replies, the published trade grids and that no item the client does not own stays visible.

use d2_gs::d2gs::{decode_world_typed, Position, WorldEvent};
use d2_gs::d2gs_messages::{s2c, ServerMessage};
use d2_items::items::{BodyLoc, InvPage, ItemAction, ItemFlags, ItemMode, ItemPacket};

use super::{NoRoomCue, TradeButton, TradeReply, TradeView};
use crate::live_items::tests::{bits, code, equip, live, owned, stored, F, ME};
use crate::live_items::Place;
use crate::wire::Wire;
use crate::world::ClientWorld;

const PARTNER: u32 = 2;
const JOIN: &[u8] = b"\x5b\x24\0\x02\0\0\0\x03TestTradeUserB\0\0\x01\0\xff\xff\0\0\0\0\0\0\0\0";
const NAME: &[u8] = b"\x78TestTradeUserB\0\0\x02\0\0\0";

/// One client of the trade: its session wire and world, fed in session order.
struct Side {
    wire: Wire,
    world: ClientWorld,
}

impl Side {
    fn new() -> Self {
        let mut world = ClientWorld::new("TestTradeUserA");
        world.items = live();
        world.apply(&WorldEvent::PlayerAssigned {
            id: ME, class: 3, name: b"TestTradeUserA\0".as_slice().into(), position: Position { x: 5000, y: 5000 },
        });
        let mut side = Side { wire: Wire::new(), world };
        side.frame(JOIN);
        side
    }

    fn frame(&mut self, raw: &[u8]) {
        let (event, used) = decode_world_typed(raw).unwrap().unwrap();
        assert_eq!(used, raw.len(), "{raw:02x?}");
        self.world.apply(&event);
        assert!(self.wire.session_step(&mut self.world, &event, raw, 0).is_none());
    }

    fn action(&mut self, action: u8) {
        self.frame(&[0x77, action]);
    }

    /// 0x79: `own` 1 is the local offer, 0 the partner's.
    fn gold(&mut self, own: u8, gold: u32) {
        let mut raw = vec![0x79, own];
        raw.extend(gold.to_le_bytes());
        self.frame(&raw);
    }

    /// 0x92: the server frees the named unit's inventory before it restores it.
    fn unsocket(&mut self, unit_id: u32) {
        self.frame(&ServerMessage::TradeUnit(s2c::TradeUnit { unit_type: 0, unit_id }).encode());
    }

    fn item(&mut self, packet: ItemPacket) {
        let event = WorldEvent::Item(packet);
        self.world.apply(&event);
        assert!(self.wire.session_step(&mut self.world, &event, &[], 0).is_none());
    }

    /// A 0x9C item of ours on a page (`Trade`: our offer, `TradeOffer`: the partner's clone, `Inventory`).
    fn put(&mut self, id: u32, c: &[u8; 4], x: u8, y: u8, page: InvPage) {
        self.item(ItemPacket {
            opcode: 0x9c, action: ItemAction::PutInContainer, length: 0, component: 0, item_id: id, owner: None,
            item: bits(F, ItemMode::Stored, stored(x, y, Some(page)), code(c)),
        });
    }

    /// The partner's worn item, as every player in the game sees it (0x9D with the partner as owner).
    fn partner_worn(&mut self, id: u32) {
        self.item(owned(ItemAction::Equip, id, (0, PARTNER), bits(F, ItemMode::Equip, equip(BodyLoc::Head), code(b"crn "))));
    }

    /// The server takes an item off a trade grid (flagged 0x9D removal, as live7 recorded on both sides).
    fn remove_from(&mut self, page: InvPage, id: u32, c: &[u8; 4], x: u8, y: u8) {
        let removal = bits(F | ItemFlags::REMOVED_FROM_CONTAINER, ItemMode::Stored, stored(x, y, Some(page)), code(c));
        self.item(owned(ItemAction::RemoveFromContainer, id, (0, ME), removal));
    }

    /// The partner asked, we agreed: 0x77 01, Agree (0x4F 3), 0x77 06 (0x4F 8 with gold 0) and the 0x78 label.
    fn open(&mut self) {
        self.action(0x01);
        assert_eq!(self.wire.trade.button(TradeButton::Agree, None), Ok(TradeReply { action: 3, gold: 0 }));
        self.action(0x06);
        self.frame(NAME);
        assert_eq!(self.wire.trade.take_replies(), [TradeReply { action: 8, gold: 0 }]);
        let view = self.view();
        assert_eq!((view.window_state, view.partner_unit), (3, Some(PARTNER)));
    }

    fn view(&self) -> TradeView {
        self.wire.trade.view().unwrap_or_default()
    }

    /// The published grids (ours, theirs) by item id; None while no trade page is open.
    fn grids(&mut self) -> Option<(Vec<u32>, Vec<u32>)> {
        let view = self.wire.publish_with_items(&mut self.world.items);
        let ids = |v: &[crate::presentation::ItemView]| v.iter().map(|i| i.id).collect::<Vec<_>>();
        view.trade_items.as_ref().map(|g| (ids(&g.ours), ids(&g.theirs)))
    }

    /// Item ids on a trade page of the registry, whether published or not.
    fn on_trade_pages(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.world.items.items()
            .filter(|i| matches!(i.place, Place::Trade { .. } | Place::TradeOffer { .. }))
            .map(|i| i.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    fn absent(&self, ids: &[u32]) {
        for id in ids {
            assert!(self.world.items.get(*id).is_none(), "item {id} outlived the trade: {:?}", self.world.items.get(*id).map(|i| i.place));
        }
    }

    fn in_bag(&self, id: u32) -> bool {
        self.world.items.get(id).is_some_and(|i| matches!(i.place, Place::Bag { .. }))
    }
}

/// The standard offer: our cap 31 on our grid, our potion 30 in the bag, the partner's axe clone 54 and worn crown 50.
fn offered() -> Side {
    let mut side = Side::new();
    side.partner_worn(50);
    side.put(30, b"hp1 ", 9, 3, InvPage::Inventory);
    side.open();
    side.put(31, b"cap ", 0, 0, InvPage::Trade);
    side.put(54, b"hax ", 3, 1, InvPage::TradeOffer);
    assert_eq!(side.grids(), Some((vec![31], vec![54])));
    assert_eq!(side.wire.trade.button(TradeButton::Gold(300), Some(1000)), Ok(TradeReply { action: 8, gold: 300 }));
    side.gold(1, 300);
    side.gold(0, 120);
    assert_eq!((side.view().gold_amount, side.view().partner_gold), (Some(300), Some(120)));
    side
}

/// Row 2: either side changes its offer after an accept. The server zeroes both gold offers (0x79), resets the window
/// with 0x77 06 and, for a removal, locks accepting with 0x77 0x0E until 0x0F.
#[test]
fn trade_edge_an_offer_change_after_an_accept_resets_both_sides() {
    // We accepted, then the partner adds an item.
    let mut side = offered();
    assert_eq!(side.wire.trade.button(TradeButton::Accept, Some(1000)), Ok(TradeReply { action: 4, gold: 300 }));
    assert_eq!((side.view().window_state, side.view().local_accepted), (7, true));
    side.put(55, b"cap ", 5, 0, InvPage::TradeOffer);
    side.gold(0, 0);
    side.gold(1, 0);
    side.action(0x06);
    let view = side.view();
    assert_eq!((view.window_state, view.local_accepted, view.partner_accepted), (3, false, false));
    assert_eq!((view.gold_amount, view.partner_gold), (Some(0), Some(0)));
    assert_eq!(side.wire.trade.take_replies(), [TradeReply { action: 8, gold: 0 }], "the reset offer is not sent again");
    assert_eq!(side.grids(), Some((vec![31], vec![54, 55])));
    // Accepting again offers the reset gold.
    assert_eq!(side.wire.trade.button(TradeButton::Accept, Some(1000)), Ok(TradeReply { action: 4, gold: 0 }));

    // The partner accepted, then removes its item: the clone leaves our view and the lock holds until 0x0F.
    let mut side = offered();
    side.action(0x05);
    assert_eq!((side.view().window_state, side.view().partner_accepted), (5, true));
    side.remove_from(InvPage::TradeOffer, 54, b"hax ", 3, 1);
    side.action(0x0E);
    side.gold(0, 0);
    side.gold(1, 0);
    side.action(0x06);
    let view = side.view();
    assert_eq!((view.window_state, view.partner_accepted, view.item_desc_pending), (3, false, true));
    assert_eq!(side.wire.trade.take_replies(), [TradeReply { action: 8, gold: 0 }]);
    assert_eq!(side.grids(), Some((vec![31], vec![])));
    side.absent(&[54]);
    side.action(0x0F);
    assert!(!side.view().item_desc_pending);

    // We removed our item after both had seen the partner's accept: our grid empties, the item is back in the bag.
    let mut side = offered();
    side.action(0x05);
    side.put(31, b"cap ", 0, 0, InvPage::Inventory);
    side.action(0x0E);
    side.gold(0, 0);
    side.gold(1, 0);
    side.action(0x06);
    assert_eq!(side.grids(), Some((vec![], vec![54])));
    assert!(side.in_bag(31));
    assert_eq!(side.wire.trade.take_replies(), [TradeReply { action: 8, gold: 0 }]);

    // Without a bound label (0x78 never matched the roster) a confirmed own-gold zero still clears the resent offer.
    let mut side = Side::new();
    side.action(0x01);
    side.wire.trade.button(TradeButton::Agree, None).unwrap();
    side.action(0x06);
    side.wire.trade.take_replies();
    side.wire.trade.button(TradeButton::Gold(300), Some(1000)).unwrap();
    side.gold(1, 0);
    side.action(0x06);
    assert_eq!(side.wire.trade.take_replies(), [TradeReply { action: 8, gold: 0 }]);
}

/// Row 3: a full bag on receive. The side without room gets 0x77 09 (its can't-carry voice), the other 0x0A (the voice
/// on the partner). The server restores both inventories (0x92 for both units, the items as new units), zeroes the
/// gold and reopens the grids empty with 0x77 06.
#[test]
fn trade_edge_a_full_bag_refusal_restores_both_inventories_and_shows_no_foreign_item() {
    for local_full in [true, false] {
        let mut side = offered();
        side.wire.trade.button(TradeButton::Accept, Some(1000)).unwrap();
        side.action(0x05);
        side.action(if local_full { 0x09 } else { 0x0A });
        let cue = if local_full { NoRoomCue::Local } else { NoRoomCue::Partner(PARTNER) };
        assert_eq!(side.wire.trade.take_no_room_cues(), [cue]);
        assert_eq!(side.view().no_room, Some(local_full));
        // ResetTrade: RestoreInventory for both players, each with its 0x92 to every player.
        side.unsocket(ME);
        side.put(130, b"hp1 ", 9, 3, InvPage::Inventory);
        side.put(131, b"cap ", 0, 0, InvPage::Inventory);
        side.unsocket(PARTNER);
        side.partner_worn(150);
        side.absent(&[30, 31, 50, 54]);
        assert!(side.on_trade_pages().is_empty(), "{:?}", side.on_trade_pages());
        side.gold(0, 0);
        side.gold(1, 0);
        side.action(0x06);
        let view = side.view();
        assert_eq!((view.window_state, view.local_accepted, view.partner_accepted), (3, false, false));
        assert_eq!((view.gold_amount, view.partner_gold, view.partner_unit), (Some(0), Some(0), Some(PARTNER)));
        assert_eq!(side.wire.trade.take_replies(), [TradeReply { action: 8, gold: 0 }]);
        assert_eq!(side.grids(), Some((vec![], vec![])));
        assert!(side.in_bag(130) && side.in_bag(131));
        assert!(side.world.items.get(150).is_some(), "the partner's restored worn item");
        assert!(side.wire.trade.take_no_room_cues().is_empty(), "one cue per 0x77 09 / 0x0A");
        // The next trade starts without the old refusal.
        side.action(0x0C);
        side.action(0x01);
        assert_eq!(side.view().no_room, None);
    }

    // 0x0A without a partner GUID from 0x78 plays nothing (the original finds no unit).
    let mut side = Side::new();
    side.action(0x0A);
    assert!(side.wire.trade.take_no_room_cues().is_empty());
    // 0x09 plays in any window state.
    side.action(0x09);
    assert_eq!(side.wire.trade.take_no_room_cues(), [NoRoomCue::Local]);
}

/// Row 4: the partner leaves mid-trade. The server restores both inventories (0x92 for the partner and for us, our
/// items as new units), cancels with 0x77 0x0C, then the partner leaves the roster and the area. An own close
/// crossing the departure ends the same way.
#[test]
fn trade_edge_a_partner_departure_cancels_and_restores_only_our_items() {
    for (accepted, closing, left_first) in [(true, false, false), (false, true, false), (false, false, true)] {
        let mut side = offered();
        if accepted {
            side.wire.trade.button(TradeButton::Accept, Some(1000)).unwrap();
        }
        if closing {
            assert_eq!(side.wire.trade.button(TradeButton::Close, None), Ok(TradeReply { action: 2, gold: 0 }));
        }
        if left_first {
            // An order the server does not use: the label goes, the page stays until the cancel.
            side.frame(&[0x5C, 2, 0, 0, 0]);
            assert_eq!(side.view().partner_unit, None);
            assert_eq!(side.grids(), Some((vec![31], vec![54])));
        }
        side.unsocket(PARTNER);
        side.unsocket(ME);
        side.put(130, b"hp1 ", 9, 3, InvPage::Inventory);
        side.put(131, b"cap ", 0, 0, InvPage::Inventory);
        if !closing {
            assert_eq!(side.grids(), Some((vec![], vec![])), "the page is still up until the cancel");
        }
        side.action(0x0C);
        if !left_first {
            side.frame(&[0x5C, 2, 0, 0, 0]);
            side.frame(&[0x0A, 0, 2, 0, 0, 0]);
        }
        let view = side.view();
        assert_eq!((view.window_state, view.closed, view.partner_unit), (0, Some(0x0C), None));
        assert_eq!((view.local_accepted, view.partner_accepted, view.gold_amount, view.partner_gold), (false, false, None, None));
        assert_eq!(side.grids(), None);
        side.absent(&[30, 31, 50, 54]);
        assert!(side.on_trade_pages().is_empty());
        assert!(side.in_bag(130) && side.in_bag(131));
        assert_eq!(side.wire.trade.button(TradeButton::Accept, Some(1000)), Err(super::TradeRefusal::WindowState(0)));
        assert!(side.wire.trade.take_replies().is_empty());
        // A stale reset after the cancel opens nothing.
        side.action(0x06);
        assert_eq!(side.view().window_state, 0);
        assert!(side.wire.trade.take_replies().is_empty());
    }
}

/// A completed trade for contrast (the two-client run's order): flagged removals of both grids' units, the received
/// item as a new unit in the bag, then 0x77 0x0D; nothing of the old grids remains and our bag item stays.
#[test]
fn trade_edge_a_completed_trade_leaves_no_grid_item() {
    let mut side = offered();
    side.wire.trade.button(TradeButton::Accept, Some(1000)).unwrap();
    side.remove_from(InvPage::Trade, 31, b"cap ", 0, 0);
    side.remove_from(InvPage::TradeOffer, 54, b"hax ", 3, 1);
    side.put(132, b"hax ", 0, 0, InvPage::Inventory);
    side.action(0x0D);
    assert_eq!(side.grids(), None);
    assert_eq!((side.view().window_state, side.view().closed), (0, Some(0x0D)));
    side.absent(&[31, 54]);
    assert!(side.in_bag(30) && side.in_bag(132));
    assert!(side.on_trade_pages().is_empty());
}

/// Clicking Agree enters local state 3 before the server confirms the open window with `0x77 0x06`
/// and `0x78`. Outgoing trade offers stay refused until `0x78` arrives, while any server-confirmed
/// trade-grid item update (including newly created items carrying `ItemFlags::IN_STORE` / `0x2000`)
/// is preserved in `LiveItems` and stays visible in `ours` / `theirs` across `0x77 0x06`, `0x78`,
/// and `0x79`.
#[test]
fn trade_edge_offer_gated_until_0x78_and_server_updates_before_0x78_stay_visible() {
    use crate::inventory_actions::{Ended, InventoryActions, Rejected};
    use crate::presentation::Location;
    use crate::trade_actions::{self, TradeItemMove, TradeMoveRejected};
    use d2_gs::item_commands::{GridCell, ItemCommand, ItemGuid, StoragePage};

    let new_flags = F | ItemFlags::JUST_SAVED | ItemFlags::IN_STORE;
    let mut side = Side::new();
    let mut actions = InventoryActions::new();
    actions.set_player(ME);

    // Starter / newly created bag items carrying 0x2000 (ITEMFLAG_NEW / IN_STORE).
    let put_flagged = |side: &mut Side, actions: &mut InventoryActions, id: u32, c: &[u8; 4], x: u8, y: u8, page: InvPage| {
        let pkt = ItemPacket {
            opcode: 0x9c,
            action: ItemAction::PutInContainer,
            length: 0,
            component: 0,
            item_id: id,
            owner: None,
            item: bits(new_flags, ItemMode::Stored, stored(x, y, Some(page)), code(c)),
        };
        let event = WorldEvent::Item(pkt.clone());
        side.item(pkt);
        actions.on_world_event(&event, &side.world.items, 0)
    };
    let _ = put_flagged(&mut side, &mut actions, 24, b"hp1 ", 9, 2, InvPage::Inventory);
    let _ = put_flagged(&mut side, &mut actions, 31, b"cap ", 0, 0, InvPage::Inventory);

    // Partner invites (0x77 0x01 -> state 2), we agree (0x4F 3 -> local state 3 before 0x77 0x06 / 0x78).
    side.action(0x01);
    assert!(!side.wire.trade_page_open());
    assert_eq!(side.wire.trade.button(TradeButton::Agree, None), Ok(TradeReply { action: 3, gold: 0 }));
    assert_eq!(side.view().window_state, 3);
    assert!(!side.wire.trade_page_open(), "trade grid stays closed for outgoing offers until 0x78");

    let premature_offer = TradeItemMove::Offer { item_id: 31, from: Location::Bag { column: 0, row: 0 }, column: 2, row: 0 };
    assert_eq!(
        trade_actions::start(&mut actions, premature_offer, side.wire.trade_page_open(), &side.world.items, 0).err(),
        Some(Rejected::Trade(TradeMoveRejected::TradeClosed)),
    );

    // Even if a server-confirmed trade-buffer update arrives before 0x78 with 0x2000 set, keep it on our grid.
    let _ = put_flagged(&mut side, &mut actions, 24, b"hp1 ", 0, 0, InvPage::Trade);
    assert_eq!(side.world.items.get(24).map(|i| i.place), Some(Place::Trade { x: 0, y: 0 }));
    assert_eq!(side.grids(), Some((vec![24], vec![])));

    // 0x77 0x06 arrives before 0x78: outgoing offers still wait for 0x78, and item 24 stays visible.
    side.action(0x06);
    assert!(!side.wire.trade_page_open());
    assert_eq!(
        trade_actions::start(&mut actions, premature_offer, side.wire.trade_page_open(), &side.world.items, 0).err(),
        Some(Rejected::Trade(TradeMoveRejected::TradeClosed)),
    );
    assert_eq!(side.grids(), Some((vec![24], vec![])));

    // 0x78 TradeAccepted, follow-on 0x77 0x06, and 0x79 zero gold updates open our grid without losing item 24.
    side.frame(NAME);
    side.action(0x06);
    side.gold(0, 0);
    side.gold(1, 0);
    assert!(side.wire.trade_page_open());
    assert_eq!(side.grids(), Some((vec![24], vec![])));

    // Once open, a full TradeItemMove::Offer for another 0x2000-flagged item succeeds and appears in ours.
    actions.set_open_page(trade_actions::open_page(side.wire.trade_page_open()));
    let step1 = trade_actions::start(&mut actions, premature_offer, side.wire.trade_page_open(), &side.world.items, 0).unwrap();
    assert_eq!(step1.send, Some(ItemCommand::PickUpStoredItem { item: ItemGuid(31) }));
    let to_cursor = owned(ItemAction::RemoveFromContainer, 31, (0, ME), bits(new_flags, ItemMode::OnCursor, stored(0, 0, Some(InvPage::Inventory)), code(b"cap ")));
    let cursor_event = WorldEvent::Item(to_cursor.clone());
    side.item(to_cursor);
    let step2 = actions.on_world_event(&cursor_event, &side.world.items, 0);
    assert_eq!(step2.send, Some(ItemCommand::PlaceCursorItem { item: ItemGuid(31), cell: GridCell { x: 2, y: 0 }, page: StoragePage::Trade }));
    let step3 = put_flagged(&mut side, &mut actions, 31, b"cap ", 2, 0, InvPage::Trade);
    assert_eq!(step3.report.map(|r| r.ended), Some(Ended::Done));
    assert_eq!(side.world.items.get(31).map(|i| i.place), Some(Place::Trade { x: 2, y: 0 }));

    // A partner offer carrying 0x2000 also stays on TradeOffer rather than being misfiled as shop stock.
    let _ = put_flagged(&mut side, &mut actions, 54, b"hax ", 3, 1, InvPage::TradeOffer);
    assert_eq!(side.grids(), Some((vec![24, 31], vec![54])));

    // Local Close immediately closes the outgoing trade grid before 0x77 0x0C arrives.
    assert_eq!(side.wire.trade.button(TradeButton::Close, None), Ok(TradeReply { action: 2, gold: 0 }));
    assert!(!side.wire.trade_page_open());
}
