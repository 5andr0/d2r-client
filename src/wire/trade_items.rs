//! The two item grids of the player trade page, from the item packets the client already decodes
//! (`crate::live_items`). Nothing here sends a command or moves an item.
//!
//! - Page numbers are inventory 0, partner trade grid 1, local trade grid 2, cube 3 and stash 4.
//!   The packet field is page + 1 (`InvPage::from_field` calls field 2 `Equip`).
//! - A local offer arrives in 0x9C with page field 3. The partner sees field 2, a new unit id and
//!   no owner. That grid is read-only. After trade, 0x9D removes the offered unit and 0x9C puts
//!   a new unit into the recipient's inventory.
//! - Installed `tradelayouthd.json`: `grid_them` and `grid_us`, 10 x 4 cells each.
//!
//! The partner's items are placed as `live_items::Place::TradeOffer` (clientwire HOOK in `live_items`), ours as
//! `Place::Trade`. An item outside the 10 x 4 grid, of another unit, or unresolved is left out with a note.

use std::sync::Arc;

use d2r_ui::inventory::Location;

use crate::live_items::{LiveItems, Place};
use crate::presentation::ItemView;

/// Columns and rows of each trade grid (installed `tradelayouthd.json` `cellCount`).
pub const TRADE_GRID: [u8; 2] = [10, 4];

/// The two grids' items.
#[derive(Clone, Debug, Default)]
pub struct TradeItems {
    /// Our offer (`INVPAGE_TRADEGRID2`, drawn in `grid_us`).
    pub ours: Vec<ItemView>,
    /// The partner's offer (`INVPAGE_TRADEGRID1`, drawn in `grid_them`).
    pub theirs: Vec<ItemView>,
}

/// Equal when both grids hold the same items at the same cells (`WireView` compares views).
impl PartialEq for TradeItems {
    fn eq(&self, other: &Self) -> bool {
        let key = |v: &[ItemView]| v.iter().map(|i| (i.id, i.location, i.size, i.label.clone(), i.art.clone())).collect::<Vec<_>>();
        key(&self.ours) == key(&other.ours) && key(&self.theirs) == key(&other.theirs)
    }
}

/// The grids right now (no cache).
pub fn build(items: &mut LiveItems) -> TradeItems {
    let mut notes = Vec::new();
    let mut out = TradeItems::default();
    let mut ids: Vec<u32> = items.items().filter(|i| matches!(i.place, Place::Trade { .. } | Place::TradeOffer { .. })).map(|i| i.id).collect();
    ids.sort_unstable();
    for id in ids {
        let Some(item) = items.get(id) else { continue };
        let (x, y, theirs) = match item.place {
            Place::Trade { x, y } => (x, y, false),
            Place::TradeOffer { x, y } => (x, y, true),
            _ => continue,
        };
        if !items.is_local(item) {
            notes.push(format!("trade item {id}: not sent to the local character, not drawn"));
            continue;
        }
        let Some(view) = items.resolve_view(item, Location::Bag { column: x, row: y }, &mut notes) else { continue };
        let inside = u16::from(x) + u16::from(view.size[0]) <= u16::from(TRADE_GRID[0])
            && u16::from(y) + u16::from(view.size[1]) <= u16::from(TRADE_GRID[1]);
        if !inside {
            notes.push(format!("trade item {id}: {}x{} at ({x}, {y}) leaves the 10x4 trade grid, not drawn", view.size[0], view.size[1]));
            continue;
        }
        if theirs { out.theirs.push(view) } else { out.ours.push(view) }
    }
    for note in notes {
        items.note(note);
    }
    out
}

/// The last published grids, kept while the items did not change (one Arc per change).
#[derive(Default)]
pub struct TradeItemViews {
    cache: Option<(u64, Arc<TradeItems>)>,
}

impl TradeItemViews {
    /// The grids while a trade page is open (`open`); None otherwise.
    pub fn publish(&mut self, open: bool, items: &mut LiveItems) -> Option<Arc<TradeItems>> {
        if !open {
            self.cache = None;
            return None;
        }
        let key = items.revision();
        if let Some((k, view)) = &self.cache
            && *k == key
        {
            return Some(view.clone());
        }
        let view = Arc::new(build(items));
        self.cache = Some((key, view.clone()));
        Some(view)
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic trade packets and catalog.
    use super::*;
    use d2r_assets::item_catalog::{ARMOR, CatalogFiles, ITEMS_JSON, ItemCatalog, MISC, STRING_FILES, WEAPONS};
    use d2_items::items::{
        BodyLoc, InvPage, ItemAction, ItemBase, ItemBits, ItemCode as WireCode, ItemFlags, ItemLocation, ItemMode, ItemOwner, ItemPacket,
        ItemStop,
    };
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

    const ME: u32 = 2;

    fn live() -> LiveItems {
        let mut f = HashMap::new();
        f.insert(WEAPONS, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\nHand Axe\taxe\thax\thax\t1\t3\tinvhax\n".to_owned());
        f.insert(ARMOR, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\nCap\thelm\tcap\tcap\t2\t2\tinvcap\n".to_owned());
        f.insert(MISC, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\n".to_owned());
        f.insert(ITEMS_JSON, "[]".to_owned());
        f.insert(STRING_FILES[0], r#"[{"Key":"hax","enUS":"Hand Axe"},{"Key":"cap","enUS":"Cap"}]"#.to_owned());
        let mut l = LiveItems::new(Some(Arc::new(ItemCatalog::load(&Files(f), "enUS"))));
        l.set_player(ME);
        l
    }

    fn packet(opcode: u8, action: ItemAction, id: u32, owner: Option<ItemOwner>, c: &[u8; 4], x: u8, y: u8, page: InvPage) -> ItemPacket {
        let item = ItemBits {
            flags: Some(ItemFlags(ItemFlags::IDENTIFIED | ItemFlags::ITEM)),
            format: Some(101),
            mode: Some(ItemMode::Stored),
            location: Some(ItemLocation::Stored { body_loc: BodyLoc::None, x, y, page: Some(page) }),
            base: Some(ItemBase::Code(WireCode(*c))),
            stop: Some(ItemStop::Tables),
            ..ItemBits::default()
        };
        ItemPacket { opcode, action, length: 0, component: 0, item_id: id, owner, item }
    }

    #[test]
    fn wire_trade_items_follow_the_trade_pages() {
        let mut l = live();
        // 0x9C uses page field 3 for our grid (2) and field 2 for the partner’s grid (1, id 54).
        l.apply(&packet(0x9c, ItemAction::PutInContainer, 51, None, b"cap ", 0, 0, InvPage::Trade));
        l.apply(&packet(0x9c, ItemAction::PutInContainer, 54, None, b"hax ", 3, 1, InvPage::TradeOffer));
        l.apply(&packet(0x9c, ItemAction::PutInContainer, 55, None, b"cap ", 9, 0, InvPage::TradeOffer)); // 2 wide at column 9
        l.apply(&packet(0x9c, ItemAction::PutInContainer, 56, None, b"cap ", 0, 0, InvPage::Inventory));
        assert_eq!(l.get(54).unwrap().place, Place::TradeOffer { x: 3, y: 1 });
        let mut views = TradeItemViews::default();
        assert!(views.publish(false, &mut l).is_none(), "no trade page open");
        let a = views.publish(true, &mut l).unwrap();
        let ids = |v: &[ItemView]| v.iter().map(|i| (i.id, i.location, i.size)).collect::<Vec<_>>();
        assert_eq!(ids(&a.ours), [(51, Location::Bag { column: 0, row: 0 }, [2, 2])]);
        assert_eq!(ids(&a.theirs), [(54, Location::Bag { column: 3, row: 1 }, [1, 3])], "out-of-grid and bag items are left out");
        assert!(l.take_notes().iter().any(|n| n.contains("trade item 55")));
        let b = views.publish(true, &mut l).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "cached while the items did not change");
        // After the trade: the partner's item leaves grid 1 (0x9D owner = us) and comes back under a new id.
        let owner = Some(ItemOwner { unit_type: 0, unit_id: ME });
        // Removal includes `REMOVED_FROM_CONTAINER` (flags 0x00A00030).
        let mut removal = packet(0x9d, ItemAction::RemoveFromContainer, 54, owner, b"hax ", 3, 1, InvPage::TradeOffer);
        removal.item.flags = Some(ItemFlags(ItemFlags::IDENTIFIED | ItemFlags::ITEM | ItemFlags::REMOVED_FROM_CONTAINER));
        l.apply(&removal);
        assert!(l.get(54).is_none(), "the flagged removal drops the old id");
        l.apply(&packet(0x9c, ItemAction::PutInContainer, 57, None, b"hax ", 9, 0, InvPage::Inventory));
        let c = views.publish(true, &mut l).unwrap();
        assert!(!Arc::ptr_eq(&b, &c));
        assert!(c.theirs.is_empty(), "{:?}", ids(&c.theirs));
    }
}
