//! Synthetic trades pair 0x19 with a cursor 0x9D and 0x18 page 2 with 0x9C page field 3.
//! The fixture catalog uses `hax` 1 x 3 and `cap` 2 x 2.

use super::*;
use crate::inventory_actions::Ended;
use d2r_assets::item_catalog::{ARMOR, CatalogFiles, ITEMS_JSON, ItemCatalog, MISC, STRING_FILES, WEAPONS};
use d2_gs::d2gs::WorldEvent;
use d2_gs::item_commands::Cursor;
use d2_items::items::{
    BodyLoc as WireLoc, InvPage, ItemAction, ItemBase, ItemBits, ItemCode as WireCode, ItemFlags, ItemLocation, ItemMode, ItemOwner, ItemPacket,
    ItemStop,
};
use std::collections::HashMap;
use std::sync::Arc;

struct Files(HashMap<&'static str, String>);

impl CatalogFiles for Files {
    fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
        self.0.get(rel).map(|s| s.as_bytes().to_vec()).ok_or_else(|| format!("{rel}: not found"))
    }
    fn contains(&self, _: &str) -> bool {
        false
    }
}

const ME: u32 = 1;
const CAP: u32 = 11; // 2 x 2, bag 0,0
const AXE: u32 = 12; // 1 x 3, bag 4,0
const THEIRS: u32 = 13; // the partner's offer (page field 2)

#[allow(clippy::too_many_arguments)]
fn packet(opcode: u8, action: ItemAction, id: u32, code: &[u8; 4], mode: ItemMode, x: u8, y: u8, page: InvPage) -> ItemPacket {
    let owner = (opcode == 0x9d).then_some(ItemOwner { unit_type: 0, unit_id: ME });
    let item = ItemBits {
        flags: Some(ItemFlags(ItemFlags::IDENTIFIED | ItemFlags::ITEM)),
        format: Some(101),
        mode: Some(mode),
        location: Some(ItemLocation::Stored { body_loc: WireLoc::None, x, y, page: Some(page) }),
        base: Some(ItemBase::Code(WireCode(*code))),
        stop: Some(ItemStop::Tables),
        ..ItemBits::default()
    };
    ItemPacket { opcode, action, length: 0, component: 0, item_id: id, owner, item }
}

struct Game {
    items: LiveItems,
    actions: InventoryActions,
    open: bool,
}

impl Game {
    fn new() -> Self {
        let mut f = HashMap::new();
        f.insert(WEAPONS, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\nHand Axe\taxe\thax\thax\t1\t3\tinvhax\n".to_owned());
        f.insert(ARMOR, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\nCap\thelm\tcap\tcap\t2\t2\tinvcap\n".to_owned());
        f.insert(MISC, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\n".to_owned());
        f.insert(ITEMS_JSON, "[]".to_owned());
        f.insert(STRING_FILES[0], r#"[{"Key":"hax","enUS":"Hand Axe"},{"Key":"cap","enUS":"Cap"}]"#.to_owned());
        let mut items = LiveItems::new(Some(Arc::new(ItemCatalog::load(&Files(f), "enUS"))));
        items.set_player(ME);
        items.set_bag_size([10, 4]);
        let mut actions = InventoryActions::new();
        actions.set_player(ME);
        let mut g = Game { items, actions, open: false };
        g.server(packet(0x9c, ItemAction::PutInContainer, CAP, b"cap ", ItemMode::Stored, 0, 0, InvPage::Inventory));
        g.server(packet(0x9c, ItemAction::PutInContainer, AXE, b"hax ", ItemMode::Stored, 4, 0, InvPage::Inventory));
        g
    }
    fn server(&mut self, p: ItemPacket) -> Step {
        self.items.apply(&p);
        self.actions.on_world_event(&WorldEvent::Item(p), &self.items, 0)
    }
    /// play.rs `sync_stash_page` with the trade page HOOK.
    fn page(&mut self, open: bool) {
        self.open = open;
        self.actions.set_open_page(open_page(open));
    }
    fn ask(&mut self, m: TradeItemMove) -> Result<Step, Rejected> {
        start(&mut self.actions, m, self.open, &self.items, 0)
    }
    fn to_cursor(&mut self, id: u32, code: &[u8; 4], x: u8, y: u8, page: InvPage) -> Step {
        self.server(packet(0x9d, ItemAction::RemoveFromContainer, id, code, ItemMode::OnCursor, x, y, page))
    }
    fn to_trade(&mut self, id: u32, code: &[u8; 4], x: u8, y: u8) -> Step {
        self.server(packet(0x9c, ItemAction::PutInContainer, id, code, ItemMode::Stored, x, y, InvPage::Trade))
    }
}

fn pick(id: u32) -> ItemCommand {
    ItemCommand::PickUpStoredItem { item: ItemGuid(id) }
}

fn offer(item_id: u32, from: Location, column: u8, row: u8) -> TradeItemMove {
    TradeItemMove::Offer { item_id, from, column, row }
}

const fn bag(column: u8, row: u8) -> Location {
    Location::Bag { column, row }
}

#[test]
fn wire_trade_grid_moves_follow_the_classic_cursor_flow() {
    use TradeMoveRejected as R;
    let mut g = Game::new();
    assert_eq!(g.ask(offer(CAP, bag(0, 0), 0, 0)).err(), Some(Rejected::Trade(R::TradeClosed)), "only while the trade screen shows the grids");
    g.page(true);
    assert_eq!(g.ask(offer(CAP, bag(0, 0), 9, 0)).err(), Some(Rejected::Trade(R::OutOfGrid)), "2 wide at column 9 of 10");
    assert_eq!(g.ask(offer(CAP, bag(1, 0), 0, 0)).err(), Some(Rejected::Trade(R::Stale)));

    // Bag -> our grid: 0x19, then 0x18 page 2 after the cursor answer; 0x9C page field 3 ends it.
    let s = g.ask(offer(CAP, bag(0, 0), 0, 0)).unwrap();
    assert_eq!(s.send, Some(pick(CAP)));
    assert_eq!(g.ask(offer(AXE, bag(4, 0), 3, 0)).err(), Some(Rejected::Busy));
    let s = g.to_cursor(CAP, b"cap ", 0, 0, InvPage::Inventory);
    assert_eq!(s.send, Some(trade_place(ItemGuid(CAP), 0, 0)));
    let s = g.to_trade(CAP, b"cap ", 0, 0);
    assert_eq!(s.report.map(|r| (r.request, r.ended)), Some((Request::Trade(offer(CAP, bag(0, 0), 0, 0)), Ended::Done)));
    assert_eq!(g.items.get(CAP).unwrap().place, Place::Trade { x: 0, y: 0 });
    assert_eq!(g.ask(offer(AXE, bag(4, 0), 1, 0)).err(), Some(Rejected::Trade(R::Overlaps(CAP))));

    // Our grid -> the cursor: one 0x19 from page 2; then the cursor item onto another cell: one 0x18 page 2.
    let s = g.ask(TradeItemMove::PickUp { item_id: CAP }).unwrap();
    assert_eq!(s.send, Some(pick(CAP)));
    let s = g.to_cursor(CAP, b"cap ", 0, 0, InvPage::Trade);
    assert_eq!(s.report.map(|r| r.ended), Some(Ended::Done));
    assert_eq!(g.actions.cursor(), Cursor::Holding(ItemGuid(CAP)));
    assert_eq!(g.ask(offer(AXE, bag(4, 0), 3, 0)).err(), Some(Rejected::Trade(R::CursorBusy(CAP))), "one cursor");
    assert_eq!(g.ask(TradeItemMove::PlaceCursor { item_id: AXE, column: 5, row: 1 }).err(), Some(Rejected::Trade(R::NotOnCursor)));
    assert_eq!(g.ask(TradeItemMove::PlaceCursor { item_id: CAP, column: 9, row: 1 }).err(), Some(Rejected::Trade(R::OutOfGrid)));
    let s = g.ask(TradeItemMove::PlaceCursor { item_id: CAP, column: 5, row: 1 }).unwrap();
    assert_eq!(s.send, Some(trade_place(ItemGuid(CAP), 5, 1)));
    let s = g.to_trade(CAP, b"cap ", 5, 1);
    assert_eq!(s.report.map(|r| r.ended), Some(Ended::Done));
    assert_eq!(g.items.get(CAP).unwrap().place, Place::Trade { x: 5, y: 1 });

    // The partner's offer (page field 2) is display only: never picked up.
    g.server(packet(0x9c, ItemAction::PutInContainer, THEIRS, b"hax ", ItemMode::Stored, 0, 0, InvPage::TradeOffer));
    assert_eq!(g.ask(TradeItemMove::PickUp { item_id: THEIRS }).err(), Some(Rejected::Trade(R::Stale)));
    // The page closes: nothing more is planned.
    g.page(false);
    assert_eq!(g.ask(TradeItemMove::PickUp { item_id: CAP }).err(), Some(Rejected::Trade(R::TradeClosed)));
}

#[test]
fn wire_trade_grid_footprint_follows_the_inventory_rule() {
    // A 2 x 2 item over cell (9, 3), pointer in the right half: kept inside the 10 x 4 grid.
    assert_eq!(footprint_from_hit([95., 35.], (9, 3), [90., 30.], [2, 2]), (8, 2));
    assert_eq!(footprint_from_hit([1., 1.], (0, 0), [5., 5.], [1, 3]), (0, 0));
    assert_eq!(footprint_from_hit([46., 6.], (4, 0), [45., 5.], [2, 2]), (4, 0), "even width, right half: the hit cell starts it");
}
