//! The open merchant store, seen from the game state: builds the vendor panel's read-only stock
//! (`d2r_ui::vendor_panel::StoreItem`) from state the client already decodes. Nothing here buys, sells, prices or
//! sends anything.
//!
//! Inputs, all existing decoded state:
//! - the store session and its confirmed stock (`d2_gs::merchant::MerchantStock`: NPC, mode, store page and
//!   cell per item, from 0x9C `AddToShop`);
//! - the item itself (`live_items::LiveItems`, which keeps every item packet: `Holder::Vendor`, `Place::Shop`). Name,
//!   original HD inventory picture, size and hover facts come from the bag view's catalog rules
//!   ([`LiveItems::resolve_view`]: installed item tables, strings and `items.json` art), so a store item looks like
//!   the same item in the bag.
//!
//! D2R parity of the `d2_gs::merchant` store layout remains unverified.
//! The store page grid is inventory.txt "Monster", 10 x 10 (`vendor_panel::SERVER_GRID`).
//!
//! Behaviour:
//! - An item is drawn only when both owners agree: confirmed stock, and a live vendor item in the shop at the same
//!   cell. An item the catalog cannot resolve, or whose footprint leaves the 10 x 10 page, is left out with a note
//!   (no guessed item is drawn).
//! - The view carries no price: every price is UNRESOLVED (npc.txt multipliers and the item tables, not ported).
//!
//! UNRESOLVED: the store title (probably the NPC's monstats name), prices, purchases, sales, repair, gamble pages.

use std::sync::Arc;

use d2r_ui::inventory::Location;
use d2r_ui::vendor_panel::SERVER_GRID;
use d2_gs::merchant::{MerchantStock, StoreMode};

use crate::live_items::{Holder, LiveItems, Place};
use crate::presentation::ItemView;

/// One store item: its store page (= vendor panel tab) and the item as the bag view resolves it, at its page cell
/// (`Location::Bag`).
#[derive(Clone, Debug)]
pub struct MerchantItem {
    pub page: u8,
    pub item: ItemView,
}

/// The open store as the game state owner publishes it.
#[derive(Clone, Debug)]
pub struct MerchantView {
    /// The store's NPC (server GUID).
    pub npc: u32,
    pub mode: StoreMode,
    /// `MerchantStock::opens`: a change is a new store open.
    pub opened: u32,
    /// The server's store page grid (10 x 10).
    pub grid: [u8; 2],
    /// Confirmed stock, by item id. No prices.
    pub items: Vec<MerchantItem>,
}

/// The view of the open store right now (no cache); None while closed.
pub fn build(stock: &MerchantStock, items: &mut LiveItems) -> Option<MerchantView> {
    let (npc, mode) = (stock.npc()?, stock.mode()?);
    let grid = SERVER_GRID;
    let mut notes = Vec::new();
    let mut found = Vec::new();
    for entry in stock.stock() {
        let id = entry.item;
        let Some(item) = items.get(id) else {
            notes.push(format!("store item {id}: confirmed stock, but no live item; not drawn"));
            continue;
        };
        if item.holder != Holder::Vendor || item.place != (Place::Shop { x: entry.x, y: entry.y }) {
            notes.push(format!("store item {id}: live item is {:?} / {:?}, stock says page {} ({}, {}); not drawn", item.holder, item.place, entry.page, entry.x, entry.y));
            continue;
        }
        let Some(view) = items.resolve_view(item, Location::Bag { column: entry.x, row: entry.y }, &mut notes) else { continue };
        let inside = u16::from(entry.x) + u16::from(view.size[0]) <= u16::from(grid[0]) && u16::from(entry.y) + u16::from(view.size[1]) <= u16::from(grid[1]);
        if !inside {
            notes.push(format!("store item {id}: {}x{} at ({}, {}) leaves the {}x{} store page, not drawn", view.size[0], view.size[1], entry.x, entry.y, grid[0], grid[1]));
            continue;
        }
        found.push(MerchantItem { page: entry.page, item: view });
    }
    for note in notes {
        items.note(note);
    }
    Some(MerchantView { npc, mode, opened: stock.opens(), grid, items: found })
}

/// One cached view per stock and item revision.
#[derive(Default)]
pub struct MerchantViews {
    cache: Option<((u64, u64, u32), Arc<MerchantView>)>,
}

impl MerchantViews {
    /// The published store while `stock` is open; None while closed.
    pub fn publish(&mut self, stock: &MerchantStock, items: &mut LiveItems) -> Option<Arc<MerchantView>> {
        if !stock.is_open() {
            self.cache = None;
            return None;
        }
        let key = (stock.revision(), items.revision(), stock.opens());
        if let Some((k, view)) = &self.cache
            && *k == key
        {
            return Some(view.clone());
        }
        let view = Arc::new(build(stock, items)?);
        self.cache = Some((key, view.clone()));
        Some(view)
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic packets and catalog rows use the installed column layout and placeholder GUIDs.
    use super::*;
    use d2r_assets::item_catalog::{ARMOR, CatalogFiles, ITEMS_JSON, ItemCatalog, MISC, STRING_FILES, WEAPONS};
    use d2_items::items::{BodyLoc, InvPage, ItemAction, ItemBase, ItemBits, ItemCode as WireCode, ItemFlags, ItemLocation, ItemMode, ItemPacket, ItemStop};
    use std::collections::HashMap;

    struct Files(HashMap<&'static str, String>);

    impl CatalogFiles for Files {
        fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
            self.0.get(rel).map(|s| s.as_bytes().to_vec()).ok_or_else(|| format!("{rel}: not found"))
        }
        fn contains(&self, _: &str) -> bool {
            false
        }
    }

    fn live() -> LiveItems {
        let mut f = HashMap::new();
        f.insert(WEAPONS, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\nHand Axe\taxe\thax\thax\t1\t3\tinvhax\n".to_owned());
        f.insert(ARMOR, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\nCap\thelm\tcap\tcap\t2\t2\tinvcap\n".to_owned());
        f.insert(MISC, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\n".to_owned());
        f.insert(ITEMS_JSON, "[]".to_owned());
        f.insert(STRING_FILES[0], r#"[{"Key":"hax","enUS":"Hand Axe"},{"Key":"cap","enUS":"Cap"}]"#.to_owned());
        let mut l = LiveItems::new(Some(Arc::new(ItemCatalog::load(&Files(f), "enUS"))));
        l.set_player(1);
        l
    }

    const NPC: u32 = 0x40;

    fn packet(action: ItemAction, id: u32, c: &[u8; 4], page: InvPage, x: u8, y: u8) -> ItemPacket {
        ItemPacket {
            opcode: 0x9c,
            action,
            length: 0,
            component: 0,
            item_id: id,
            owner: None,
            item: ItemBits {
                flags: Some(ItemFlags(ItemFlags::IDENTIFIED | ItemFlags::ITEM | ItemFlags::IN_STORE)),
                format: Some(101),
                mode: Some(ItemMode::Stored),
                location: Some(ItemLocation::Stored { body_loc: BodyLoc::None, x, y, page: Some(page) }),
                base: Some(ItemBase::Code(WireCode(*c))),
                stop: Some(ItemStop::Tables),
                ..ItemBits::default()
            },
        }
    }

    /// Both owners see every packet, as play.rs feeds them.
    fn feed(l: &mut LiveItems, s: &mut MerchantStock, p: ItemPacket) {
        l.apply(&p);
        s.on_item(&p);
    }

    #[test]
    fn confirmed_stock_with_catalog_names_pages_and_cells() {
        let (mut l, mut s, mut views) = (live(), MerchantStock::new(), MerchantViews::default());
        feed(&mut l, &mut s, packet(ItemAction::AddToShop, 9, b"cap ", InvPage::Inventory, 0, 0)); // before any open
        assert!(views.publish(&s, &mut l).is_none(), "closed: no view");

        s.open(NPC, StoreMode::Trade);
        feed(&mut l, &mut s, packet(ItemAction::AddToShop, 10, b"cap ", InvPage::Inventory, 0, 0)); // armo
        feed(&mut l, &mut s, packet(ItemAction::AddToShop, 11, b"hax ", InvPage::TradeOffer, 9, 7)); // weap, 1x3 at the edge
        feed(&mut l, &mut s, packet(ItemAction::AddToShop, 12, b"hax ", InvPage::Trade, 4, 8)); // 3 tall from row 8: out
        feed(&mut l, &mut s, packet(ItemAction::AddToShop, 13, b"zzz ", InvPage::Cube, 0, 0)); // no catalog row
        let v = views.publish(&s, &mut l).expect("open");
        assert_eq!((v.npc, v.mode, v.opened, v.grid), (NPC, StoreMode::Trade, 1, [10, 10]));
        let got: Vec<(u8, u32, Location, [u8; 2], &str)> =
            v.items.iter().map(|i| (i.page, i.item.id, i.item.location, i.item.size, i.item.label.as_str())).collect();
        assert_eq!(
            got,
            [(0, 10, Location::Bag { column: 0, row: 0 }, [2, 2], "Cap"), (1, 11, Location::Bag { column: 9, row: 7 }, [1, 3], "Hand Axe")],
            "unattributed, out-of-page and unresolved items are left out"
        );
        let notes = l.take_notes();
        assert!(notes.iter().any(|n| n.contains("store item 12") && n.contains("leaves the 10x10")), "{notes:?}");
        assert!(views.publish(&s, &mut l).is_some_and(|w| Arc::ptr_eq(&w, &v)), "unchanged: the same Arc");

        // Removed from the shop: gone from both; the close drops the view.
        feed(&mut l, &mut s, packet(ItemAction::RemoveFromShop, 10, b"cap ", InvPage::Inventory, 0, 0));
        let w = views.publish(&s, &mut l).expect("open");
        assert_eq!(w.items.iter().map(|i| i.item.id).collect::<Vec<_>>(), [11]);
        assert_eq!(s.close(), Some(NPC));
        assert!(views.publish(&s, &mut l).is_none());
    }

    #[test]
    fn a_stock_entry_without_the_same_live_vendor_item_is_not_drawn() {
        let (mut l, mut s) = (live(), MerchantStock::new());
        s.open(NPC, StoreMode::Gamble);
        // Stock only (the live item owner never saw it), then a live item that moved since.
        s.on_item(&packet(ItemAction::AddToShop, 20, b"cap ", InvPage::Inventory, 0, 0));
        feed(&mut l, &mut s, packet(ItemAction::AddToShop, 21, b"cap ", InvPage::Inventory, 2, 0));
        l.apply(&packet(ItemAction::AddToShop, 21, b"cap ", InvPage::Inventory, 4, 0));
        let v = build(&s, &mut l).expect("open");
        assert!(v.items.is_empty());
        let notes = l.take_notes();
        assert!(notes.iter().any(|n| n.contains("store item 20") && n.contains("no live item")), "{notes:?}");
        assert!(notes.iter().any(|n| n.contains("store item 21") && n.contains("stock says")), "{notes:?}");
    }
}
