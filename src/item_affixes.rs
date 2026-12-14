//! sormastery61: the affix ids of one item for its required level, for prep's affix term
//! (`crate::item_requirements`). They come from the decoded data the merchant prices already read, with no
//! second packet decoder:
//! - the magic prefix / suffix of [`LiveItem::names`] (the ids the localized name uses, `ItemCatalog::instance_name`);
//! - the complete-header facts of `merchant_price_view::PriceWire::header` (the automagic affix, the rare / crafted
//!   slots), which `presentation::vendor_prices` also passes to the price owner.
//!
//! Affixes used for the level requirement by quality. D2R parity is unverified.
//! - magic: prefix 0, suffix 0 and the automagic affix;
//! - rare: the three prefix and three suffix slots and the automagic affix;
//! - crafted: the three prefix and three suffix slots (each present one also adds 3 to the craft bonus there), no
//!   automagic affix;
//! - inferior, normal, superior, unique, set and compact items: no affix term (empty, not a gap).
//!
//! Ids: every id is a wire id of its own table (magicprefix, magicsuffix, automagic). A wire id `w > 0` names record
//! `w - 1`, as in `d2r_ui::merchant_prices`. Skip zero (absent) and all rare, crafted and tempered
//! name ids. Only affix ids contribute.
//!
//! Gaps ([`AffixGap`], never guessed):
//! - flags, or the quality, not decoded;
//! - an unidentified item: its affixes are not sent;
//! - a magic item whose names were not decoded;
//! - no complete header seen for this spawn (no automagic affix, no slots);
//! - a rare or crafted packet without its quality data (no slots);
//! - tempered: the D2R level rule is unknown,
//! - a quality outside 1..=9.
//!
//! Reused ids: `PriceWire` keys its facts by (id, spawn), and `names` belongs to the live item of the current
//! spawn. So an item that reuses an id never gets the affixes of the earlier item.

use d2r_assets::item_catalog::WireNames;
use d2_items::items::ItemQuality;

use crate::live_items::LiveItem;
use crate::presentation::vendor_prices::HeaderFacts;

/// The affix ids the original required level reads for one item (module note). Every id is above 0, a wire id of its
/// own table (record `id - 1`).
#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LevelAffixes {
    /// magicprefix wire ids: the magic prefix, or the filled rare / crafted prefix slots in slot order.
    pub(crate) prefixes: Vec<u16>,
    /// magicsuffix wire ids, as `prefixes`.
    pub(crate) suffixes: Vec<u16>,
    /// The automagic wire id (magic and rare only).
    pub(crate) automagic: Option<u16>,
}

/// Why an item's affixes are not known (module note).
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AffixGap {
    FlagsUnknown,
    Unidentified,
    QualityUnknown,
    QualityOutsideRange(u8),
    MagicNamesNotDecoded,
    NoCompleteHeader,
    RareSlotsNotSent,
    Tempered,
}

/// The affixes of `item` for its required level. `head` is `PriceWire::header` of the same live item (module note).
#[allow(dead_code)] // Affix input for `item_requirements`.
pub(crate) fn level_affixes(item: &LiveItem, head: Option<HeaderFacts>) -> Result<LevelAffixes, AffixGap> {
    let flags = item.flags.ok_or(AffixGap::FlagsUnknown)?;
    if flags.compact() {
        return Ok(LevelAffixes::default());
    }
    if !flags.identified() {
        return Err(AffixGap::Unidentified);
    }
    let filled = |ids: [u16; 3]| ids.into_iter().filter(|&id| id > 0).collect::<Vec<_>>();
    let present = |id: u16| (id > 0).then_some(id);
    match item.quality.ok_or(AffixGap::QualityUnknown)? {
        ItemQuality::Inferior | ItemQuality::Normal | ItemQuality::Superior | ItemQuality::Unique | ItemQuality::Set => Ok(LevelAffixes::default()),
        ItemQuality::Magic => {
            let WireNames::Magic { prefix, suffix } = item.names else { return Err(AffixGap::MagicNamesNotDecoded) };
            let head = head.ok_or(AffixGap::NoCompleteHeader)?;
            Ok(LevelAffixes { prefixes: filled([prefix, 0, 0]), suffixes: filled([suffix, 0, 0]), automagic: present(head.auto_affix) })
        }
        quality @ (ItemQuality::Rare | ItemQuality::Crafted) => {
            let head = head.ok_or(AffixGap::NoCompleteHeader)?;
            let (prefixes, suffixes) = head.rare_affixes.ok_or(AffixGap::RareSlotsNotSent)?;
            let automagic = if quality == ItemQuality::Rare { present(head.auto_affix) } else { None };
            Ok(LevelAffixes { prefixes: filled(prefixes), suffixes: filled(suffixes), automagic })
        }
        ItemQuality::Tempered => Err(AffixGap::Tempered),
        ItemQuality::Other(q) => Err(AffixGap::QualityOutsideRange(q)),
    }
}

#[cfg(test)]
mod tests {
    //! Hand-built 1.14d item packets with placeholder ids.
    use super::*;
    use crate::live_items::LiveItems;
    use crate::merchant_price_view::PriceWire;
    use d2_items::items::{
        BodyLoc, CompleteHeader, InvPage, ItemAction, ItemBase, ItemBits, ItemCode, ItemFlags, ItemLocation, ItemMode, ItemPacket, ItemStop,
        QualityData, QualityRow,
    };

    struct Item {
        id: u32,
        code: &'static [u8; 4],
        quality: ItemQuality,
        identified: bool,
        /// None: the packet carries no complete header.
        auto_affix: Option<Option<u16>>,
        data: Option<QualityData>,
    }

    fn packet(i: &Item) -> ItemPacket {
        let mut flags = ItemFlags::ITEM;
        if i.identified {
            flags |= ItemFlags::IDENTIFIED;
        }
        ItemPacket {
            opcode: 0x9c,
            action: ItemAction::PutInContainer,
            length: 0,
            component: 0,
            item_id: i.id,
            owner: None,
            item: ItemBits {
                flags: Some(ItemFlags(flags)),
                format: Some(101),
                mode: Some(ItemMode::Stored),
                location: Some(ItemLocation::Stored { body_loc: BodyLoc::None, x: 0, y: 0, page: Some(InvPage::Inventory) }),
                base: Some(ItemBase::Code(ItemCode(*i.code))),
                complete: i.auto_affix.map(|auto_affix| CompleteHeader {
                    sockets_filled: 0,
                    item_level: 30,
                    quality: i.quality,
                    inv_gfx: None,
                    auto_affix,
                }),
                quality_data: i.data.clone(),
                stop: Some(ItemStop::Tables),
                ..ItemBits::default()
            },
        }
    }

    struct World {
        items: LiveItems,
        wire: PriceWire,
    }

    impl World {
        fn new() -> Self {
            let mut items = LiveItems::new(None);
            items.set_player(1);
            World { items, wire: PriceWire::default() }
        }

        /// The play reducer's order: the live items first, then the price wire.
        fn feed(&mut self, i: &Item) {
            let p = packet(i);
            self.items.apply(&p);
            self.wire.on_item(&p, &self.items);
        }

        fn affixes(&self, id: u32) -> Result<LevelAffixes, AffixGap> {
            let item = self.items.get(id).expect("item applied");
            level_affixes(item, self.wire.header(item))
        }
    }

    fn magic(id: u32, prefix: u16, suffix: u16, auto: u16) -> Item {
        let data = Some(QualityData::Magic { affixes: Some((prefix, suffix)) });
        Item { id, code: b"rin ", quality: ItemQuality::Magic, identified: true, auto_affix: Some(Some(auto)), data }
    }

    fn rare(id: u32, quality: ItemQuality, auto: Option<Option<u16>>, slots: Option<[(Option<u16>, Option<u16>); 3]>) -> Item {
        // rare name ids 21 / 22: names, never passed as affixes
        let data = slots.map(|affixes| QualityData::Rare { names: Some((21, 22)), affixes });
        Item { id, code: b"amu ", quality, identified: true, auto_affix: auto, data }
    }

    fn set(prefixes: &[u16], suffixes: &[u16], automagic: Option<u16>) -> LevelAffixes {
        LevelAffixes { prefixes: prefixes.to_vec(), suffixes: suffixes.to_vec(), automagic }
    }

    #[test]
    fn each_quality_passes_only_the_affix_ids_its_level_reads() {
        let mut w = World::new();
        // magic: prefix 0 = none; suffix and automagic as sent
        w.feed(&magic(10, 0, 9, 5));
        assert_eq!(w.affixes(10), Ok(set(&[], &[9], Some(5))));
        w.feed(&magic(11, 4, 0, 0));
        assert_eq!(w.affixes(11), Ok(set(&[4], &[], None)), "automagic 0 = none");
        // rare: the filled slots in slot order, a slot sent as 0 left out, the automagic affix, never the name ids
        let slots = [(Some(7), None), (None, Some(9)), (Some(11), Some(0))];
        w.feed(&rare(12, ItemQuality::Rare, Some(Some(3)), Some(slots)));
        assert_eq!(w.affixes(12), Ok(set(&[7, 11], &[9], Some(3))));
        // crafted: the same slots, no automagic term in the original level
        w.feed(&rare(13, ItemQuality::Crafted, Some(Some(3)), Some(slots)));
        assert_eq!(w.affixes(13), Ok(set(&[7, 11], &[9], None)));
        // unique, set and normal: no affix term
        for (id, quality, data) in [
            (14, ItemQuality::Unique, QualityData::Unique(QualityRow::Row(5))),
            (15, ItemQuality::Set, QualityData::Set(QualityRow::Row(5))),
            (16, ItemQuality::Normal, QualityData::Normal { charm_affix: None, monster_file: None, scroll_type: None }),
        ] {
            w.feed(&Item { id, code: b"cap ", quality, identified: true, auto_affix: Some(Some(8)), data: Some(data) });
            assert_eq!(w.affixes(id), Ok(LevelAffixes::default()), "{quality:?}");
        }
    }

    #[test]
    fn unknown_affixes_stay_gaps() {
        let mut w = World::new();
        let unidentified = Item { identified: false, data: Some(QualityData::Magic { affixes: None }), ..magic(20, 1, 1, 0) };
        w.feed(&unidentified);
        assert_eq!(w.affixes(20), Err(AffixGap::Unidentified));
        // a first packet without a complete header: not even the quality is known
        w.feed(&Item { auto_affix: None, ..magic(21, 1, 2, 0) });
        assert_eq!(w.affixes(21), Err(AffixGap::QualityUnknown));
        w.feed(&rare(22, ItemQuality::Rare, Some(Some(0)), None));
        assert_eq!(w.affixes(22), Err(AffixGap::RareSlotsNotSent), "rare packet without its quality data");
        w.feed(&Item {
            id: 23,
            code: b"rin ",
            quality: ItemQuality::Tempered,
            identified: true,
            auto_affix: Some(None),
            data: Some(QualityData::Tempered { names: Some((1, 2)) }),
        });
        assert_eq!(w.affixes(23), Err(AffixGap::Tempered));
        // a live magic item without the header facts of its spawn, and one whose names were not decoded
        w.feed(&magic(24, 1, 2, 0));
        let mut item = w.items.get(24).unwrap().clone();
        assert_eq!(level_affixes(&item, None), Err(AffixGap::NoCompleteHeader));
        item.names = WireNames::NotDecoded;
        assert_eq!(level_affixes(&item, Some(HeaderFacts::default())), Err(AffixGap::MagicNamesNotDecoded));
        item.quality = Some(ItemQuality::Other(12));
        assert_eq!(level_affixes(&item, Some(HeaderFacts::default())), Err(AffixGap::QualityOutsideRange(12)));
        item.quality = None;
        assert_eq!(level_affixes(&item, None), Err(AffixGap::QualityUnknown));
        item.flags = None;
        assert_eq!(level_affixes(&item, None), Err(AffixGap::FlagsUnknown));
    }

    #[test]
    fn a_reused_id_never_takes_the_earlier_items_affixes() {
        let mut w = World::new();
        w.feed(&rare(30, ItemQuality::Rare, Some(Some(3)), Some([(Some(7), Some(8)), (None, None), (None, None)])));
        assert_eq!(w.affixes(30), Ok(set(&[7], &[8], Some(3))));
        let first = w.items.get(30).unwrap().clone();

        // Removed (0x0A), then the id comes back as another item whose first packet has no complete header.
        w.items.remove(30);
        w.feed(&Item { auto_affix: None, ..magic(30, 1, 2, 0) });
        assert_eq!(w.items.get(30).unwrap().spawn, first.spawn + 1);
        assert_eq!(w.affixes(30), Err(AffixGap::QualityUnknown), "not the rare slots of the earlier spawn");
        // Its complete packet: only its own affixes.
        w.feed(&magic(30, 1, 2, 0));
        assert_eq!(w.affixes(30), Ok(set(&[1], &[2], None)));

        // A missed removal: a packet with another base code for the live id is a new item (new spawn).
        w.feed(&rare(30, ItemQuality::Rare, Some(Some(0)), None));
        assert_eq!(w.items.get(30).unwrap().spawn, first.spawn + 2);
        assert_eq!(w.affixes(30), Err(AffixGap::RareSlotsNotSent), "not the magic affixes of the earlier spawn");
        // A live item of an earlier spawn gets no header facts at all.
        assert_eq!(level_affixes(&first, w.wire.header(&first)), Err(AffixGap::NoCompleteHeader));
    }
}
