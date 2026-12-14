//! The item packet fields the merchant price inputs need and `LiveItem` does not keep (stash-panel), for
//! classes's display prices (`presentation::vendor_prices`, the price owner `d2r_ui::merchant_prices`).
//!
//! The play reducer feeds every item packet after the world applied it ([`PriceWire::on_item`]), and the price
//! publish reads [`PriceWire::header`] as its `HeaderFacts` closure. Display only: the merchant command policy
//! (`crate::merchant_trade`) reads none of this, and nothing here sends, buys, sells or changes an item.
//!
//! Recorded per item id and spawn (another spawn of the id is another item), from the packets themselves:
//! - the item format (the 10-bit version field, `ItemBits::format`; gamble). A code-only
//!   0x9C AddToShop gamble preview supplies this value without a complete header;
//! - the automatic affix (`CompleteHeader::auto_affix`, relative to the automagic table; 0 = none, the
//!   `HeaderFacts` contract);
//! - the rare / crafted affix slots (`QualityData::Rare`, raw wire ids as sent, an empty slot = 0); slot `i` is
//!   (prefix `i`, suffix `i`), the classic read order;
//! - a normal-quality body part's monster row and a scroll's or tome's scroll type (`QualityData::Normal`). A
//!   packet that stopped for its item types is decoded again with the same rule as `live_items` (`char`; `body`
//!   but not `play`; `scro` or `book`), using the item's catalog entry;
//! - an ear's level (`ItemBase::Ear` or the complete-format `CompleteEar`), offered to classes; the price
//!   adapter does not read it yet.
//!
//! Unknown stays unknown:
//! - No complete header seen for a non-compact item: [`PriceWire::header`] is None.
//!   [`PriceWire::gamble_header`] is the separate code-only input for the confirmed Gamble stock.
//! - Rare quality without its quality data: `rare_affixes` None (the price owner refuses it).
//! - A typed re-decode without a catalog entry: the monster row and the scroll type stay None.
//! - A compact item needs no header facts (`vendor_prices` uses the defaults: normal quality, no affix).

use std::collections::HashMap;

use d2_items::items::{ItemAction, ItemBase, ItemPacket, ItemStop, NormalTypes, QualityData};

use d2_gs::merchant::SRV_ITEM_WORLD;

use crate::live_items::{Holder, LiveItem, LiveItems, Place};
use crate::presentation::vendor_prices::HeaderFacts;

/// Entries of removed items are dropped every this many packets.
const PRUNE_EVERY: u64 = 256;

/// The fields of one item's packets that `LiveItem` does not keep (module note).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Wire {
    spawn: u32,
    format: Option<u16>,
    gamble_preview: bool,
    /// The automatic affix of the complete header (0 = none); None until a complete header arrived.
    auto_affix: Option<u16>,
    ear_level: Option<u8>,
    data: Option<QualityData>,
}

/// Item packet fields for the price inputs (module note), by item id.
#[derive(Debug, Default)]
pub struct PriceWire {
    items: HashMap<u32, Wire>,
    packets: u64,
    revision: u64,
}

impl PriceWire {
    /// One item packet, after `LiveItems::apply` took it.
    pub fn on_item(&mut self, packet: &ItemPacket, items: &LiveItems) {
        self.packets += 1;
        if self.packets % PRUNE_EVERY == 0 {
            let old_len = self.items.len();
            self.items.retain(|id, w| items.get(*id).is_some_and(|l| l.spawn == w.spawn));
            if self.items.len() != old_len {
                self.revision += 1;
            }
        }
        let id = packet.item_id;
        let Some(live) = items.get(id).filter(|_| packet.action != ItemAction::RemoveFromShop) else {
            if self.items.remove(&id).is_some() {
                self.revision += 1;
            }
            return;
        };
        let mut next = self.get(live)
            .filter(|_| packet.action != ItemAction::AddToShop)
            .cloned()
            .unwrap_or_else(|| Wire { spawn: live.spawn, ..Wire::default() });
        next.update(packet, live, items);
        if self.items.get(&id) != Some(&next) {
            self.items.insert(id, next);
            self.revision += 1;
        }
    }

    /// The price cache's header revision, independent of visible item changes.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    fn get(&self, live: &LiveItem) -> Option<&Wire> {
        self.items.get(&live.id).filter(|w| w.spawn == live.spawn)
    }

    /// The `HeaderFacts` of a non-compact item whose complete header arrived (module note); None otherwise.
    pub fn header(&self, live: &LiveItem) -> Option<HeaderFacts> {
        let w = self.get(live)?;
        let auto_affix = w.auto_affix?;
        let mut facts = HeaderFacts { auto_affix, format: w.format, ..HeaderFacts::default() };
        match &w.data {
            Some(QualityData::Rare { affixes, .. }) => {
                let slot = |v: Option<u16>| v.unwrap_or(0);
                facts.rare_affixes = Some((affixes.map(|a| slot(a.0)), affixes.map(|a| slot(a.1))));
            }
            Some(QualityData::Normal { monster_file, scroll_type, .. }) => {
                facts.monster_file = *monster_file;
                facts.scroll_type = *scroll_type;
            }
            _ => {}
        }
        Some(facts)
    }

    /// A confirmed shop preview has format and base code, but carries no quality or affixes.
    /// Use this only on the Gamble view. Complete items use the normal header path.
    pub(crate) fn gamble_header(&self, live: &LiveItem) -> Option<HeaderFacts> {
        let wire = self.get(live)?;
        if !wire.gamble_preview {
            return self.header(live);
        }
        if live.holder != Holder::Vendor
            || !matches!(live.place, Place::Shop { .. })
            || !live.flags.is_some_and(|flags| flags.gamble())
        {
            return None;
        }
        Some(HeaderFacts { format: Some(wire.format?), ..HeaderFacts::default() })
    }

    /// The ear's level from its packet (module note).
    #[allow(dead_code)] // offered to classes's adapter (`PriceItem::ear_level`)
    pub(crate) fn ear_level(&self, live: &LiveItem) -> Option<u8> {
        self.get(live)?.ear_level
    }
}

impl Wire {
    fn update(&mut self, packet: &ItemPacket, live: &LiveItem, items: &LiveItems) {
        let bits = &packet.item;
        if bits.format.is_some() {
            self.format = bits.format;
        }
        if let Some(ItemBase::Ear { level, .. }) = &bits.base {
            self.ear_level = Some(*level);
        }
        if bits.stop == Some(ItemStop::Gamble) {
            // The normal code is the last field in the classic preview. These bytes cannot
            // extend a previous complete header for the same GUID.
            self.auto_affix = None;
            self.data = None;
            self.ear_level = None;
            self.gamble_preview = packet.opcode == SRV_ITEM_WORLD
                && packet.owner.is_none()
                && packet.action == ItemAction::AddToShop
                && matches!(bits.base, Some(ItemBase::Code(_)));
            return;
        }
        let Some(header) = bits.complete else { return };
        self.gamble_preview = false;
        self.auto_affix = Some(header.auto_affix.unwrap_or(0));
        let typed = (bits.stop == Some(ItemStop::NeedsItemType))
            .then(|| items.entry(live))
            .flatten()
            .filter(|entry| !entry.type_chain.is_empty())
            .map(|entry| bits.continue_typed(NormalTypes {
                charm: entry.is_type("char"),
                monster_body_part: entry.is_type("body") && !entry.is_type("play"),
                scroll_or_book: entry.is_type("scro") || entry.is_type("book"),
            }));
        let bits = typed.as_ref().unwrap_or(bits);
        self.data = bits.quality_data.clone();
        if let Some(ear) = &bits.ear {
            self.ear_level = Some(ear.level);
        }
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic item packets with placeholder IDs and field values.
    use super::*;
    use d2_items::items::{BodyLoc, CompleteHeader, InvPage, ItemBits, ItemCode, ItemFlags, ItemLocation, ItemMode, ItemQuality};

    fn packet(action: ItemAction, id: u32, quality: ItemQuality, auto_affix: Option<u16>, data: Option<QualityData>) -> ItemPacket {
        let mut flags = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        if action == ItemAction::AddToShop {
            flags |= ItemFlags::IN_STORE;
        }
        ItemPacket {
            opcode: 0x9c,
            action,
            length: 0,
            component: 0,
            item_id: id,
            owner: None,
            item: ItemBits {
                flags: Some(ItemFlags(flags)),
                format: Some(101),
                mode: Some(ItemMode::Stored),
                location: Some(ItemLocation::Stored { body_loc: BodyLoc::None, x: 0, y: 0, page: Some(InvPage::Inventory) }),
                base: Some(ItemBase::Code(ItemCode(*b"rin "))),
                complete: Some(CompleteHeader { sockets_filled: 0, item_level: 5, quality, inv_gfx: None, auto_affix }),
                quality_data: data,
                stop: Some(ItemStop::Tables),
                ..ItemBits::default()
            },
        }
    }

    fn setup() -> (LiveItems, PriceWire) {
        let mut items = LiveItems::new(None);
        items.set_player(1);
        (items, PriceWire::default())
    }

    fn feed(items: &mut LiveItems, wire: &mut PriceWire, p: &ItemPacket) {
        items.apply(p);
        wire.on_item(p, items);
    }

    fn live(items: &LiveItems, id: u32) -> LiveItem {
        items.get(id).expect("item applied").clone()
    }

    #[test]
    fn rare_slots_auto_affix_and_format_reach_the_header_facts() {
        let (mut items, mut wire) = setup();
        let rare = QualityData::Rare { names: Some((3, 4)), affixes: [(Some(7), None), (None, Some(9)), (Some(11), Some(12))] };
        feed(&mut items, &mut wire, &packet(ItemAction::AddToShop, 10, ItemQuality::Rare, Some(5), Some(rare)));
        let facts = wire.header(&live(&items, 10)).expect("complete header seen");
        assert_eq!(facts.rare_affixes, Some(([7, 0, 11], [0, 9, 12])));
        assert_eq!((facts.auto_affix, facts.format), (5, Some(101)));
        assert_eq!((facts.monster_file, facts.scroll_type), (None, None));
    }

    #[test]
    fn missing_quality_data_and_other_spawns_stay_unknown() {
        let (mut items, mut wire) = setup();
        // a rare packet that stopped before its quality data: no affix slots, so the price owner refuses it
        feed(&mut items, &mut wire, &packet(ItemAction::AddToShop, 11, ItemQuality::Rare, None, None));
        let item = live(&items, 11);
        let facts = wire.header(&item).expect("complete header seen");
        assert_eq!((facts.auto_affix, facts.rare_affixes), (0, None));
        // the same id as another item (another spawn): nothing recorded for it
        let other = LiveItem { spawn: item.spawn.wrapping_add(1), ..item.clone() };
        assert_eq!(wire.header(&other), None);
        // removed from the shop: the entry goes
        wire.on_item(&packet(ItemAction::RemoveFromShop, 11, ItemQuality::Rare, None, None), &items);
        assert_eq!(wire.header(&item), None);
    }

    #[test]
    fn a_packet_without_a_complete_header_gives_no_facts() {
        let (mut items, mut wire) = setup();
        let mut p = packet(ItemAction::AddToShop, 12, ItemQuality::Normal, None, None);
        p.item.complete = None;
        feed(&mut items, &mut wire, &p);
        if let Some(item) = items.get(12) {
            assert_eq!(wire.header(item), None);
        }
    }
}
