//! vendor_prices (classes): the vendor panel's ordinary price lines ("cost" on a store item, "sell value" on a
//! bag item), the Repair All button's cost and the single-item repair line of the smith's repair cursor from the
//! classic table-driven formula (`d2r_ui::merchant_prices`).
//! Every price here is a [`ComputedPrice`]: the client's own computation over the installed tables, **not a server
//! quote**. The server decides every purchase, sale and repair and owns the gold balance; nothing here sends anything.
//! The buy request (client 0x32) carries the computed store price. Repair All carries no price.
//!
//! An item gets a price only when every fact the formula reads for it is known; otherwise it gets none and the panel
//! draws no price line (`vendor_panel::tooltip_appenders`), and the Repair All cost stays unknown (no tooltip) when
//! any worn item lacks one. Inputs:
//! - the item: flags, quality, magic affix ids, unique / set row, quantity, armor class, socket fillers and its
//!   decoded stat lists from `crate::live_items` (stat list units, [`ItemStat::internal`]); durability as current
//!   and **final** maximum through the hover rules (`LiveItems::resolve_view`, `ItemHover::durability`: the maximum
//!   only when `max_final`; `Absent` = no durability, priced as maximum 0);
//! - the header facts the live item does not keep yet (automagic id, rare affix slots, item format, body part
//!   monster row, scroll type): [`HeaderFacts`] through the caller's closure (sormastery61 hook). Until it lands only
//!   compact items (no header: potions, scrolls, gems, runes) are priced;
//! - a confirmed gamble preview ends after the code; its own wire format reaches the gamble formula separately;
//! - the store: the NPC's monstats class (`crate::monsters` registry), the difficulty, the player's level, the
//!   player's `item_reducedprices` total (buy, repair and gamble), the quest record (npc.txt quest multipliers) and the
//!   local player's id (worn items are the player's own).
//!
//! - the tables: the catalog and pricing share the session's view. Classic applies 1.14d stack sizes and
//!   vendor quest multipliers. D2R uses installed cells and compiled ItemStatCost record numbers.
//!
//! Rules (AUTHORED around the ported formula):
//! - Trade store items: `Transaction::Buy`; gamble store items: `Transaction::Gamble`; the local player's bag items
//!   while a trade store is open: `Transaction::Sell`.
//! - Repair All (trade stores) uses `PriceTables::repair_all` over the local player's items
//!   at every body location (`Place::Equipped` 1..=12, the weapon-switch hands included). HYPOTHESIS: the live items
//!   hold every worn item once the local player is known.
//! - On 1.14d both repair paths check throwing stack deficits against the classic base maximum.
//!   Extra capacity still counts in the price of an eligible repair and in sale offers.
//! - Single-item repair (trade stores): `PriceTables::repair_tip` for every local bag and worn item, the classic
//!   client's line in the smith's repair cursor mode ([`repair_appenders`]: the installed `Repair` "Repair Cost: %d"
//!   or `strCannotDoThisToUnknown`). An unidentified item gets its message without any price fact. The repair cursor
//!   itself (mode, click, command) belongs to the merchant transaction owner (UNRESOLVED there); until it exists no
//!   caller draws these lines.
//! - An ear gets no price (the live item keeps no ear level).
//! - Stats = the base and runeword lists of the item and of every socket filler. A store or bag item is not worn, so
//!   its set lists are left out (HYPOTHESIS: inactive); a worn item with a non-empty set list has unknown stats (its
//!   set bonus activation is not known). A compact filler (gem, rune) adds its gems.txt mods, which no decoded list
//!   carries, so a socketed item with one has unknown stats.
//! - Quest multipliers: npc.txt `questflag` = quest record index; reward granted (flag 0) or pending (flag 1)
//!   activates the multiplier (D2R parity unconfirmed). A missing record leaves it unknown.

use std::sync::Arc;

use d2r_assets::item_catalog::{ItemEntry, STAT_ITEM_EXTRA_STACK, WireNames, WireRow};
use d2r_ui::merchant_prices::{ComputedPrice, PriceContext, PriceFeed, PriceItem, PriceStat, QualityRow, RepairTip, Transaction};
use d2r_ui::vendor_panel::Appender;
use d2_items::item_stats::{ItemStat, ItemStats, StatListKind};
use d2_items::items::{ItemFlags, ItemQuality};
use d2_gs::merchant::StoreMode;
use d2_gs::quest_record::QuestRecord;

use super::{HoverField, Location};
use crate::live_items::{InstanceTail, LiveItem, LiveItems, OwnStats, Place};
use crate::merchant_price_view::PriceWire;
use crate::merchant_view::MerchantView;

/// Read the same tables as the live catalog. Missing inputs leave computed prices unavailable.
pub fn load_feed() -> PriceFeed {
    let feed = match d2r_assets::gamefiles::active() {
        Some(files) => {
            use d2r_assets::item_catalog::CatalogFiles;
            let view = crate::classic_tables::ClassicFiles::new(files);
            let feed = PriceFeed::load(|path| view.read(path));
            let notes = view.notes();
            if !notes.is_empty() {
                eprintln!("merchant prices: 1.14d table values: {}", notes.join("; "));
            }
            feed
        }
        None => PriceFeed::default(),
    };
    if let Some(e) = feed.error() {
        eprintln!("merchant prices: no computed prices ({e})");
    }
    feed
}

/// Complete-header facts of one item that `LiveItem` does not keep yet (module note).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeaderFacts {
    /// `CompleteHeader::auto_affix` as a wire id (0 = none).
    pub(crate) auto_affix: u16,
    /// Rare and crafted: the three prefix and three suffix slots (wire ids, 0 = empty).
    pub(crate) rare_affixes: Option<([u16; 3], [u16; 3])>,
    /// The 10-bit item format field (gamble).
    pub(crate) format: Option<u16>,
    pub(crate) monster_file: Option<u16>,
    pub(crate) scroll_type: Option<u8>,
}

/// The store and player facts, each from its owner; None = not known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreFacts {
    /// The store NPC's monstats class.
    pub npc_class: Option<u32>,
    pub difficulty: usize,
    pub player_level: Option<i64>,
    pub reduced_prices: Option<i64>,
    pub quest_record: Option<QuestRecord>,
    /// The local player's unit id (its worn items are 0x9D items of this owner); None: no Repair All cost.
    pub player: Option<u32>,
}

/// The computed prices of one store open (module note): store items by id, the local bag items' sell values, the
/// Repair All cost (None: a trade store's worn items are not all priceable, or a gamble store) and the repair cursor
/// lines of the local bag and worn items (only those known).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VendorPrices {
    pub(crate) store: Vec<(u32, ComputedPrice)>,
    pub(crate) sell: Vec<(u32, ComputedPrice)>,
    pub(crate) repair_all: Option<ComputedPrice>,
    pub(crate) repair: Vec<(u32, RepairTip)>,
}

impl VendorPrices {
    pub fn store_price(&self, item: u32) -> Option<ComputedPrice> {
        self.store.iter().find(|(id, _)| *id == item).map(|(_, p)| *p)
    }

    /// The sale offer of a local bag or worn item (classic-stacks sale gold log); None: not known.
    pub fn sell_price(&self, item: u32) -> Option<ComputedPrice> {
        self.sell.iter().find(|(id, _)| *id == item).map(|(_, p)| *p)
    }

    /// The Repair All cost (None: not known, or a gamble store).
    pub fn repair_all_price(&self) -> Option<ComputedPrice> {
        self.repair_all
    }

    /// Repair cursor lines for eligible bag and equipped items.
    pub fn repair_tips(&self) -> &[(u32, RepairTip)] {
        &self.repair
    }

    /// The repair cursor line of a local bag or worn item; None: not known (draw nothing).
    #[allow(dead_code)] // Drawn once the merchant transaction owner reports the repair cursor
    pub(crate) fn repair_tip(&self, item: u32) -> Option<RepairTip> {
        self.repair.iter().find(|(id, _)| *id == item).map(|(_, t)| *t)
    }
}

/// Installed `ui` key of the repair cursor price line ("Repair Cost: %d", id 3330).
#[allow(dead_code)] // Drawn once the merchant transaction owner reports the repair cursor
pub(crate) const REPAIR_COST_LINE: &str = "@Repair";
/// Installed `ui` key of the repair cursor line of an unidentified item ("Cannot repair unidentified items", id 4022;
/// the classic client drew it in text colour 1, red: colour UNRESOLVED for the HD tooltip).
#[allow(dead_code)] // Drawn once the merchant transaction owner reports the repair cursor
pub(crate) const REPAIR_UNIDENTIFIED_LINE: &str = "@strCannotDoThisToUnknown";

/// The vendor tooltip lines of an item hovered in the smith's repair cursor mode: the classic client shows only this
/// line (no price or action line), and nothing for [`RepairTip::NoLine`] or an unknown tip.
#[allow(dead_code)] // Drawn once the merchant transaction owner reports the repair cursor
pub(crate) fn repair_appenders(tip: Option<RepairTip>) -> Vec<Appender> {
    match tip {
        Some(RepairTip::Cost(p)) => vec![Appender { key: REPAIR_COST_LINE, number: Some(p.gold) }],
        Some(RepairTip::Unidentified) => vec![Appender { key: REPAIR_UNIDENTIFIED_LINE, number: None }],
        Some(RepairTip::NoLine) | None => Vec::new(),
    }
}

#[derive(PartialEq, Eq)]
struct PriceKey {
    ids: Vec<u32>,
    opened: u32,
    gamble: bool,
    item_revision: u64,
    wire_revision: u64,
    facts: StoreFacts,
}

/// One computation per store open and confirmed change to the price inputs.
#[derive(Default)]
pub struct VendorPriceCache {
    cache: Option<(PriceKey, Arc<VendorPrices>)>,
}

impl VendorPriceCache {
    pub fn publish(
        &mut self,
        feed: &PriceFeed,
        store: Option<&MerchantView>,
        items: &LiveItems,
        facts: StoreFacts,
        wire: &PriceWire,
    ) -> Arc<VendorPrices> {
        let Some(store) = store else {
            self.cache = None;
            return Arc::default();
        };
        let key = PriceKey {
            ids: store.items.iter().map(|entry| entry.item.id).collect(),
            opened: store.opened,
            gamble: store.mode == StoreMode::Gamble,
            item_revision: items.revision(),
            wire_revision: wire.revision(),
            facts,
        };
        if let Some((cached, prices)) = &self.cache
            && *cached == key
        {
            return prices.clone();
        }
        let header = |item: &LiveItem| {
            if key.gamble { wire.gamble_header(item) } else { wire.header(item) }
        };
        let prices = Arc::new(compute(feed, &key.ids, key.gamble, items, &key.facts, &header));
        self.cache = Some((key, prices.clone()));
        prices
    }
}

/// The prices of one store open (module rules).
pub(crate) fn compute(
    feed: &PriceFeed,
    store: &[u32],
    gamble: bool,
    items: &LiveItems,
    facts: &StoreFacts,
    header: &dyn Fn(&LiveItem) -> Option<HeaderFacts>,
) -> VendorPrices {
    let Some(npc_class) = facts.npc_class else { return VendorPrices::default() };
    let record = facts.quest_record.as_ref();
    let reward = |flag: u16| quest_reward(record, flag);
    let ctx = PriceContext {
        npc_class,
        difficulty: facts.difficulty,
        player_level: facts.player_level,
        reduced_prices: facts.reduced_prices,
        quest_reward: &reward,
    };
    let price = |item: &LiveItem, t: Transaction| {
        let facts = Facts::of(item, items, header, false, t == Transaction::Gamble)?;
        let fillers = facts.filler_codes();
        feed.price(&facts.item(&fillers), &ctx, t).ok()
    };
    let buy = if gamble { Transaction::Gamble } else { Transaction::Buy };
    let store = store.iter().filter_map(|&id| Some((id, price(items.get(id)?, buy)?))).collect();
    if gamble {
        return VendorPrices { store, ..VendorPrices::default() };
    }
    let mut bag: Vec<&LiveItem> = items.items().filter(|i| matches!(i.place, Place::Bag { .. }) && items.is_local(i)).collect();
    bag.sort_unstable_by_key(|i| i.id);
    let sell = bag.into_iter().filter_map(|i| Some((i.id, price(i, Transaction::Sell)?))).collect();
    let repair_all = facts.player.and_then(|_| repair_all(feed, items, header, &ctx));
    let mut own: Vec<&LiveItem> =
        items.items().filter(|i| matches!(i.place, Place::Bag { .. } | Place::Equipped(1..=12)) && items.is_local(i)).collect();
    own.sort_unstable_by_key(|i| i.id);
    let repair = own.into_iter().filter_map(|i| Some((i.id, repair_tip(feed, i, items, header, &ctx)?))).collect();
    VendorPrices { store, sell, repair_all, repair }
}

/// The repair cursor line of one local item (module rules); None when a fact it needs is unknown.
fn repair_tip(
    feed: &PriceFeed,
    item: &LiveItem,
    items: &LiveItems,
    header: &dyn Fn(&LiveItem) -> Option<HeaderFacts>,
    ctx: &PriceContext,
) -> Option<RepairTip> {
    let flags = item.flags?;
    if !flags.identified() && !flags.ear() {
        return Some(RepairTip::Unidentified);
    }
    let facts = Facts::of(item, items, header, matches!(item.place, Place::Equipped(_)), false)?;
    if facts.bonus_only_refill(items.entry(item)) {
        return Some(RepairTip::NoLine);
    }
    let fillers = facts.filler_codes();
    feed.repair_tip(&facts.item(&fillers), ctx).ok()
}

/// The Repair All cost over the local player's worn items (module rules); None when one of them is not priceable.
fn repair_all(feed: &PriceFeed, items: &LiveItems, header: &dyn Fn(&LiveItem) -> Option<HeaderFacts>, ctx: &PriceContext) -> Option<ComputedPrice> {
    let mut worn: Vec<&LiveItem> = items.items().filter(|i| matches!(i.place, Place::Equipped(1..=12)) && items.is_local(i)).collect();
    worn.sort_unstable_by_key(|i| i.id);
    let mut facts = Vec::with_capacity(worn.len());
    for item in worn {
        let f = Facts::of(item, items, header, true, false)?;
        if !f.bonus_only_refill(items.entry(item)) {
            facts.push(f);
        }
    }
    let fillers: Vec<Vec<&str>> = facts.iter().map(Facts::filler_codes).collect();
    let priced: Vec<PriceItem> = facts.iter().zip(&fillers).map(|(f, codes)| f.item(codes)).collect();
    feed.repair_all(&priced, ctx).ok()
}

/// npc.txt quest flag -> reward granted or pending (module note); None without a record or past its words.
fn quest_reward(record: Option<&QuestRecord>, flag: u16) -> Option<bool> {
    let (record, quest) = (record?, u8::try_from(flag).ok()?);
    Some(record.flag(quest, 0)? || record.flag(quest, 1)?)
}

/// Classic quality numbering; None outside 1..=9.
fn quality_number(q: ItemQuality) -> Option<u8> {
    Some(match q {
        ItemQuality::Inferior => 1,
        ItemQuality::Normal => 2,
        ItemQuality::Superior => 3,
        ItemQuality::Magic => 4,
        ItemQuality::Set => 5,
        ItemQuality::Rare => 6,
        ItemQuality::Unique => 7,
        ItemQuality::Crafted => 8,
        ItemQuality::Tempered => 9,
        ItemQuality::Other(_) => return None,
    })
}

/// The base and runeword lists; `None` for a worn item with a non-empty set list (module note).
fn always_on(stats: &ItemStats, worn: bool) -> Option<impl Iterator<Item = &ItemStat>> {
    if worn && stats.lists.iter().any(|l| matches!(l.kind, StatListKind::Set(_)) && !l.stats.is_empty()) {
        return None;
    }
    Some(stats.lists.iter().filter(|l| matches!(l.kind, StatListKind::Base | StatListKind::Runeword)).flat_map(|l| &l.stats))
}

/// The owned price facts of one live item ([`PriceItem`] borrows them).
struct Facts {
    code: String,
    fillers: Vec<String>,
    stats: Option<Vec<PriceStat>>,
    /// Every other field (its `code`, `socket_fillers` and `stats` are filled by [`Facts::item`]).
    rest: PriceItem<'static>,
}

impl Facts {
    /// The facts of `item`, or None when one it always needs is unknown (an ear, no flags or code, a quality outside
    /// 1..=9, no header facts for a complete item, undecoded fields or socket fillers). `worn`: the item is at a body
    /// location (set lists); `gamble`: a gamble price (no fields after the name are read).
    fn of(item: &LiveItem, items: &LiveItems, header: &dyn Fn(&LiveItem) -> Option<HeaderFacts>, worn: bool, gamble: bool) -> Option<Self> {
        let flags = item.flags?;
        if flags.ear() || (flags.gamble() && !gamble) {
            return None;
        }
        let code = item.code.as_ref()?.as_str().to_owned();
        if flags.gamble() {
            let format = header(item)?.format?;
            let rest = PriceItem { format: Some(format), start_item: flags.has(ItemFlags::START_ITEM), ..PriceItem::default() };
            return Some(Facts { code, fillers: Vec::new(), stats: None, rest });
        }
        let compact = flags.compact();
        let head = if compact { HeaderFacts::default() } else { header(item)? };
        let quality = match item.quality {
            Some(q) => Some(quality_number(q)?),
            None if compact => Some(2),
            None => None,
        };
        let (prefixes, suffixes) = match item.names {
            WireNames::Magic { prefix, suffix } => ([prefix, 0, 0], [suffix, 0, 0]),
            WireNames::Rare { .. } => head.rare_affixes?,
            WireNames::NotDecoded if flags.identified() && !gamble => return None,
            _ => ([0; 3], [0; 3]),
        };
        let quality_row = match item.quality_row {
            WireRow::Row(r) => QualityRow::Row(r),
            WireRow::NoRow => QualityRow::NoRow,
            WireRow::NotSent | WireRow::NotDecoded => QualityRow::Unknown,
        };
        let (quantity, armor_class, filled) = match &item.tail {
            InstanceTail::Compact => (None, None, 0),
            InstanceTail::Decoded { tail, sockets_filled, .. } => (tail.quantity.value().map(i64::from), tail.armor_class.value(), *sockets_filled),
            _ if gamble => (None, None, 0),
            InstanceTail::NotDecoded | InstanceTail::Unresolved(_) => return None,
        };
        // current and final maximum (module note); unknown = the formula refuses where it reads it
        let durability = match items.resolve_view(item, Location::Bag { column: 0, row: 0 }, &mut Vec::new()).map(|v| v.hover.durability) {
            Some(HoverField::Value(d)) if d.max_final => Some((d.current, d.max)),
            Some(HoverField::Absent) => Some((0, 0)),
            _ => None,
        };
        let children = items.socketed(item.id);
        if children.len() != usize::from(filled) {
            return None;
        }
        let fillers: Vec<String> = children.iter().map(|f| f.code.as_ref().map(|c| c.as_str().to_owned())).collect::<Option<_>>()?;
        let mut stats = Some(Vec::new());
        for (i, unit) in std::iter::once(item).chain(children.iter().copied()).enumerate() {
            let listed = match unit.own_stats() {
                OwnStats::Lists(s) => always_on(s, worn && i == 0).map(|l| l.map(|s| PriceStat { id: s.id, param: s.param, value: s.internal() }).collect::<Vec<_>>()),
                // the item's own lists not sent (unidentified) or empty; a compact filler's gems.txt mods are unknown
                OwnStats::Nothing | OwnStats::NotSent if i == 0 => Some(Vec::new()),
                _ => None,
            };
            stats = stats.zip(listed).map(|(mut all, more)| {
                all.extend(more);
                all
            });
        }
        let rest = PriceItem {
            code: "",
            identified: flags.identified(),
            ethereal: flags.ethereal(),
            start_item: flags.has(ItemFlags::START_ITEM),
            ear_level: None,
            quality,
            format: head.format,
            auto_affix: head.auto_affix,
            prefixes,
            suffixes,
            quality_row,
            monster_file: head.monster_file,
            scroll_type: head.scroll_type,
            quantity,
            armor_class,
            durability,
            socket_fillers: None,
            stats: None,
        };
        Some(Facts { code, fillers, stats, rest })
    }

    /// The 1.14d desk refuses a refill when only the extra capacity is empty. Leave unknown
    /// facts, durability damage and spent charges to the price feed with all stats intact.
    fn bonus_only_refill(&self, entry: Option<&ItemEntry>) -> bool {
        if crate::ruleset::d2r() {
            return false;
        }
        let item = &self.rest;
        let (Some(row), Some(quantity), Some((current, max)), Some(stats)) =
            (entry, item.quantity, item.durability, self.stats.as_deref()) else { return false };
        if !item.identified || item.ethereal || current != max || row.stackable != Some(true) || row.services.throwable != Some(true) {
            return false;
        }
        let Some(base) = row.max_stack.map(i64::from) else { return false };
        // The feed merges attached stats by id and layer, including runewords and socket fillers.
        let total = |id, param| {
            stats.iter().filter(|s| s.id == id && s.param == param).fold(0i64, |v, s| v.saturating_add(s.value))
        };
        if quantity < base.min(511) || quantity >= base.saturating_add(total(STAT_ITEM_EXTRA_STACK, 0)).min(511) {
            return false;
        }
        const CHARGED_SKILL: u16 = 204;
        !stats.iter().filter(|s| s.id == CHARGED_SKILL).any(|s| {
            let charges = total(s.id, s.param);
            (charges & 0xff) < (charges >> 8)
        })
    }

    fn filler_codes(&self) -> Vec<&str> {
        self.fillers.iter().map(String::as_str).collect()
    }

    fn item<'a>(&'a self, fillers: &'a [&'a str]) -> PriceItem<'a> {
        let mut item: PriceItem<'a> = self.rest.clone();
        item.code = &self.code;
        item.socket_fillers = Some(fillers);
        item.stats = self.stats.as_deref();
        item
    }
}

#[cfg(test)]
mod tests {
    //! Authored tables and SOURCE-DERIVED SYNTHETIC item packets (`crate::live_items::tests` catalog); no game data.
    use super::*;
    use crate::live_items::tests::{bag_item, bits, code, live, stored, F};
    use d2r_assets::item_catalog::{CatalogFiles, ItemCatalog, QualityKind, STAT_DURABILITY};
    use d2r_ui::merchant_prices as mp;
    use d2_gs::item_commands::{ItemGuid, STAT_QUANTITY};
    use d2_items::items::{InvPage, ItemAction, ItemMode, ItemPacket};

    fn feed() -> PriceFeed {
        feed_with(None)
    }

    /// The authored tables, with `weapons` in place of the hand axe table when given.
    fn feed_with(weapons: Option<&str>) -> PriceFeed {
        feed_from(weapons.map(|w| (mp::WEAPONS, w)).as_slice())
    }

    struct PriceFiles<'a>(Vec<(&'a str, &'a str)>);

    impl CatalogFiles for PriceFiles<'_> {
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            self.0.iter().find(|(k, _)| *k == path).map(|(_, v)| v.as_bytes().to_vec()).ok_or_else(|| "not found".to_owned())
        }

        fn contains(&self, path: &str) -> bool {
            self.0.iter().any(|(k, _)| *k == path)
        }
    }

    /// The authored tables, each of `replace` in place of the authored table of its path.
    fn price_files<'a>(replace: &[(&'a str, &'a str)]) -> PriceFiles<'a> {
        let mut files: Vec<(&str, &str)> = vec![
            (mp::ITEMTYPES, "ItemType\tCode\tEquiv1\tEquiv2\tRepair\tQuiver\tThrowable\tStaffMods\tClass\nPotion\thpot\t\t\t0\t\t0\t\t\nAxe\taxe\t\t\t1\t\t0\t\t\n"),
            (mp::WEAPONS, "name\ttype\ttype2\tcode\tdurability\tnodurability\tlevel\tcost\tgamble cost\tstackable\tminstack\tmaxstack\nHand Axe\taxe\t\thax\t28\t0\t3\t100\t400\t0\t0\t0\n"),
            (mp::ARMOR, "name\ttype\ttype2\tcode\tminac\tmaxac\tdurability\tnodurability\tlevel\tcost\tgamble cost\tstackable\tminstack\tmaxstack\n"),
            (mp::MISC, "name\ttype\ttype2\tcode\tnodurability\tlevel\tcost\tgamble cost\tstackable\tminstack\tmaxstack\nMinor Healing Potion\thpot\t\thp1\t1\t1\t30\t0\t0\t0\t0\n"),
            (mp::MAGICPREFIX, "Name\tmultiply\tadd\n"),
            (mp::MAGICSUFFIX, "Name\tmultiply\tadd\n"),
            (mp::AUTOMAGIC, "Name\tmultiply\tadd\n"),
            (mp::UNIQUEITEMS, "index\t*ID\tcost mult\tcost add\n"),
            (mp::SETITEMS, "index\t*ID\tcost mult\tcost add\n"),
            (mp::SKILLS, "skill\t*Id\treqlevel\tcost mult\tcost add\n"),
            (
                mp::ITEMSTATCOST,
                "Stat\t*ID\tEncode\tAdd\tMultiply\nitem_singleskill\t107\t\t\t\nitem_indesctructible\t152\t\t\t\nitem_charged_skill\t204\t3\t\t\nitem_replenish_durability\t252\t\t\t\nitem_replenish_quantity\t253\t\t\t\nitem_extra_stack\t254\t\t\t\n",
            ),
            (mp::BOOKS, "Name\tCostPerCharge\n"),
            (mp::MONSTATS, "Id\tLevel\tLevel(N)\tLevel(H)\nskeleton\t1\t1\t1\ntester\t1\t1\t1\n"),
            (
                mp::NPC,
                "npc\tbuy mult\tsell mult\trep mult\tquestflag A\tquestbuymult A\tquestsellmult A\tquestrepmult A\tquestflag B\tquestbuymult B\tquestsellmult B\tquestrepmult B\tquestflag C\tquestbuymult C\tquestsellmult C\tquestrepmult C\tmax buy\tmax buy (N)\tmax buy (H)\ntester\t512\t1024\t128\t4\t1024\t922\t1024\t\t\t\t\t\t\t\t\t5000\t5000\t5000\n",
            ),
        ];
        files.retain(|(k, _)| !replace.iter().any(|(r, _)| r == k));
        files.extend_from_slice(replace);
        PriceFiles(files)
    }

    fn feed_from(replace: &[(&str, &str)]) -> PriceFeed {
        let files = price_files(replace);
        let feed = PriceFeed::load(|p| files.read(p));
        assert_eq!(feed.error(), None);
        feed
    }

    /// A compact item (no header, no tail) in the local bag or in the store (`IN_STORE`, no owner).
    fn compact(l: &mut LiveItems, id: u32, c: &[u8; 4], store: bool) {
        let flags = F | ItemFlags::COMPACT_SAVE | if store { ItemFlags::IN_STORE } else { 0 };
        let item = bits(flags, ItemMode::Stored, stored(0, 0, Some(InvPage::Inventory)), code(c));
        let action = if store { ItemAction::AddToShop } else { ItemAction::PutInContainer };
        l.apply(&ItemPacket { opcode: 0x9c, action, length: 0, component: 0, item_id: id, owner: None, item });
    }

    fn record(quest: usize, bits: u8) -> Option<QuestRecord> {
        let mut bytes = [0; d2_gs::quest_record::QUEST_RECORD_BYTES];
        bytes[2 * quest] = bits;
        QuestRecord::from_bytes(&bytes)
    }

    /// The tester store, quest A (record word 4) not rewarded, local player known.
    fn facts() -> StoreFacts {
        StoreFacts { npc_class: Some(1), difficulty: 0, player_level: Some(10), reduced_prices: Some(0), quest_record: record(4, 0), player: Some(1) }
    }

    fn computed(gold: u32, transaction: Transaction) -> ComputedPrice {
        ComputedPrice { gold, transaction }
    }

    fn none(_: &LiveItem) -> Option<HeaderFacts> {
        None
    }

    #[test]
    fn compact_items_get_computed_buy_and_sell_prices_and_unknown_facts_give_none() {
        let (feed, mut l) = (feed(), live());
        compact(&mut l, 20, b"hp1 ", false);
        compact(&mut l, 30, b"hp1 ", true);
        bag_item(&mut l, 21, b"hax ", 2, 0); // complete item, header and tail not decoded
        // buy: 30 * 1024 / 1024; sell: 30 * 512 / 1024; nothing worn: repair all 0
        let p = compute(&feed, &[30], false, &l, &facts(), &none);
        assert_eq!(p.store_price(30), Some(computed(30, Transaction::Buy)));
        assert_eq!(p.sell, vec![(20, computed(15, Transaction::Sell))], "the axe has no header facts: no price");
        assert_eq!(p.repair_all, Some(computed(0, Transaction::Repair)));
        // repair cursor: the potion is not repairable (no line); the axe lacks its header facts (unknown)
        assert_eq!(p.repair, vec![(20, RepairTip::NoLine)]);
        assert_eq!((p.repair_tip(20), p.repair_tip(21)), (Some(RepairTip::NoLine), None));
        assert!(repair_appenders(p.repair_tip(20)).is_empty() && repair_appenders(None).is_empty());
        // quest A rewarded (record word 4, flag 0): 30 * 922 / 1024
        let done = StoreFacts { quest_record: record(4, 1), ..facts() };
        assert_eq!(compute(&feed, &[30], false, &l, &done, &none).store_price(30), Some(computed(27, Transaction::Buy)));
        // unknown quest record, reduced prices, player or store NPC: no line, never a guess
        let p = compute(&feed, &[30], false, &l, &StoreFacts { quest_record: None, ..facts() }, &none);
        assert!(p.store.is_empty() && p.sell.is_empty(), "npc.txt quest A needs the record");
        let p = compute(&feed, &[30], false, &l, &StoreFacts { reduced_prices: None, ..facts() }, &none);
        assert_eq!((p.store.len(), p.sell.len()), (0, 1), "sell does not read reduced prices");
        assert_eq!(compute(&feed, &[30], false, &l, &StoreFacts { player: None, ..facts() }, &none).repair_all, None);
        assert_eq!(compute(&feed, &[30], false, &l, &StoreFacts { npc_class: None, ..facts() }, &none), VendorPrices::default());
        // a gamble store: the compact potion has no item format here, so no gamble price, no sell values, no repair
        assert_eq!(compute(&feed, &[30], true, &l, &facts(), &none), VendorPrices::default());
    }

    fn pack(fields: &[(u32, usize)]) -> Vec<u8> {
        let mut bits = Vec::new();
        let mut pos = 0;
        for &(value, width) in fields {
            for bit in 0..width {
                if pos % 8 == 0 {
                    bits.push(0u8);
                }
                bits[pos / 8] |= (((value >> bit) & 1) as u8) << (pos % 8);
                pos += 1;
            }
        }
        bits
    }

    /// Field-authored 0x9C preview. The bitstream ends just after the base code.
    fn preview(id: u32, format: u16, action: ItemAction) -> ItemPacket {
        let flags = ItemFlags::IN_STORE | ItemFlags::ITEM | ItemFlags::GAMBLE;
        let bits = pack(&[(flags, 32), (u32::from(format), 10), (0, 3), (0, 4),
                          (0, 4), (0, 4), (1, 3), (u32::from_le_bytes(*b"hax "), 32)]);
        let mut frame = vec![0x9c, action.raw(), (8 + bits.len()) as u8, 0];
        frame.extend(id.to_le_bytes());
        frame.extend(bits);
        let (packet, len) = d2_items::items::decode_item_packet(&frame).unwrap().unwrap();
        assert_eq!(len, frame.len());
        assert_eq!(packet.item.stop, Some(d2_items::items::ItemStop::Gamble));
        assert!(packet.item.complete.is_none());
        packet
    }

    fn confirm(
        items: &mut LiveItems, stock: &mut d2_gs::merchant::MerchantStock, wire: &mut PriceWire, packet: &ItemPacket,
    ) {
        items.apply(packet);
        stock.on_item(packet);
        wire.on_item(packet, items);
    }

    #[test]
    fn confirmed_gamble_preview_prices_and_reprices_when_only_the_wire_format_changes() {
        use d2_gs::merchant::MerchantStock;
        let (feed, mut items) = (feed(), live());
        let mut cache = VendorPriceCache::default();
        let mut stock = MerchantStock::new();
        let mut wire = PriceWire::default();
        let show = |cache: &mut VendorPriceCache, stock: &MerchantStock, items: &mut LiveItems, wire: &PriceWire| {
            let view = crate::merchant_view::build(stock, items);
            cache.publish(&feed, view.as_ref(), items, facts(), wire)
        };
        let id = 33;
        let first = preview(id, 0, ItemAction::AddToShop);
        confirm(&mut items, &mut stock, &mut wire, &first);
        assert_eq!(show(&mut cache, &stock, &mut items, &wire).store_price(id), None, "no confirmed open");
        stock.open(17, StoreMode::Gamble);
        confirm(&mut items, &mut stock, &mut wire, &first);
        let price = show(&mut cache, &stock, &mut items, &wire);
        assert_eq!(price.store_price(id), Some(computed(400, Transaction::Gamble)));
        assert!(wire.header(items.get(id).unwrap()).is_none(), "other consumers still require full headers");
        let item_revision = items.revision();
        let wire_revision = wire.revision();
        confirm(&mut items, &mut stock, &mut wire, &first);
        assert_eq!(wire.revision(), wire_revision);
        assert!(Arc::ptr_eq(&price, &show(&mut cache, &stock, &mut items, &wire)));

        confirm(&mut items, &mut stock, &mut wire, &preview(id, 101, ItemAction::AddToShop));
        assert_eq!(items.revision(), item_revision, "format is a wire-only change");
        assert!(wire.revision() > wire_revision);
        let price = show(&mut cache, &stock, &mut items, &wire);
        assert_eq!(price.store_price(id), Some(computed(1530, Transaction::Gamble)));
        assert!(price.sell.is_empty() && price.repair_all.is_none());

        confirm(&mut items, &mut stock, &mut wire, &preview(id, 101, ItemAction::RemoveFromShop));
        assert_eq!(show(&mut cache, &stock, &mut items, &wire).store_price(id), None);
        stock.open(17, StoreMode::Trade);
        confirm(&mut items, &mut stock, &mut wire, &first);
        assert_eq!(show(&mut cache, &stock, &mut items, &wire).store_price(id), None, "preview cannot price a Trade item");
    }

    #[test]
    #[ignore = "requires installed game pricing tables"]
    fn installed_hand_axe_gamble_price_uses_the_confirmed_preview() {
        use d2r_ui::assets::{Files, GameReader};
        use d2_gs::merchant::MerchantStock;
        let reader = GameReader::new().expect("installed game reader");
        let feed = PriceFeed::load(|path| reader.read(path));
        assert_eq!(feed.error(), None);
        let mut items = live();
        let mut stock = MerchantStock::new();
        let mut wire = PriceWire::default();
        let mut cache = VendorPriceCache::default();
        let installed_facts = StoreFacts { npc_class: Some(147), ..facts() }; // Gheed
        stock.open(17, StoreMode::Gamble);
        for (format, expected) in [(0, 4510), (101, 1656)] {
            confirm(&mut items, &mut stock, &mut wire, &preview(33, format, ItemAction::AddToShop));
            let view = crate::merchant_view::build(&stock, &mut items);
            let price = cache.publish(&feed, view.as_ref(), &items, installed_facts.clone(), &wire);
            assert_eq!(price.store_price(33), Some(computed(expected, Transaction::Gamble)));
        }
    }

    /// Known values on the installed tables (fails without the game archives).
    /// - Akara (monstats 148) charges 30 for `hp1` before her quest reward and 27 after it (sell multiplier 1024,
    ///   quest multiplier 922). With the reward, `vps` costs 22 (25 * 922 / 1024).
    /// - Gheed (monstats 147) gamble, no discount: a ring 50,000 and an amulet 63,000 at any level (public
    ///   documentation, The Arreat Summit gambling page; D2R parity HYPOTHESIS checked here on the installed tables).
    #[test]
    fn vendor_installed_known_store_and_gamble_prices() {
        use d2r_ui::assets::{Files, GameReader};
        let reader = GameReader::new().expect("the installed game files");
        let feed = PriceFeed::load(|path| reader.read(path));
        assert_eq!(feed.error(), None);
        let plain = |code: &'static str| PriceItem { code, identified: true, quality: Some(2), socket_fillers: Some(&[]), stats: Some(&[]), ..Default::default() };
        let at = |npc_class: u32, quest: &'static dyn Fn(u16) -> Option<bool>| PriceContext { npc_class, difficulty: 0, player_level: Some(30), reduced_prices: Some(0), quest_reward: quest };
        let price = |i: &PriceItem, c: &PriceContext, tx| feed.price(i, c, tx).map(|p| p.gold);
        assert_eq!(price(&plain("hp1"), &at(148, &|_| Some(false)), Transaction::Buy), Ok(30));
        assert_eq!(price(&plain("hp1"), &at(148, &|_| Some(true)), Transaction::Buy), Ok(27));
        assert_eq!(price(&plain("vps"), &at(148, &|_| Some(true)), Transaction::Buy), Ok(22), "the server debit");
        for level in [12, 45, 90] {
            let gheed = PriceContext { player_level: Some(level), ..at(147, &|_| Some(false)) };
            let magic = |code| PriceItem { format: Some(101), ..plain(code) };
            assert_eq!(price(&magic("rin"), &gheed, Transaction::Gamble), Ok(50_000), "ring, level {level}");
            assert_eq!(price(&magic("amu"), &gheed, Transaction::Gamble), Ok(63_000), "amulet, level {level}");
        }
    }

    /// The installed (D2R) stack cells of the balanced knife and glaive families (weapons.txt
    /// `minstack` / `maxstack` / `spawnstack`; costs, levels and grade codes as both builds ship them), CRLF ended
    /// like the installed tables, and a row the 1.14d rules do not name.
    const D2R_THROWING: &str = "name\ttype\ttype2\tcode\tdurability\tnodurability\tlevel\tcost\tgamble cost\tstackable\tminstack\tmaxstack\tspawnstack\tnormcode\tubercode\tultracode\r\n\
        Hand Axe\taxe\t\thax\t28\t0\t3\t100\t400\t0\t0\t0\t0\thax\t9ha\t7ha\r\n\
        Balanced Knife\ttkni\t\tbkf\t8\t0\t13\t15\t9195\t1\t45\t240\t90\tbkf\t9bk\t7bk\r\n\
        Glaive\tjave\t\tglv\t6\t0\t23\t36\t14828\t1\t24\t60\t60\tglv\t9gl\t7gl\r\n\
        Battle Dart\ttkni\t\t9bk\t16\t0\t39\t100\t25900\t1\t45\t240\t90\tbkf\t9bk\t7bk\r\n\
        Spiculum\tjave\t\t9gl\t15\t0\t46\t145\t32170\t1\t12\t30\t30\tglv\t9gl\t7gl\r\n\
        Flying Knife\ttkni\t\t7bk\t6\t0\t77\t248\t60096\t1\t45\t300\t90\tbkf\t9bk\t7bk\r\n\
        Ghost Glaive\tjave\t\t7gl\t16\t0\t79\t241\t61039\t1\t12\t120\t30\tglv\t9gl\t7gl\r\n";

    #[test]
    fn native_catalog_prices_use_installed_stacks_and_compiled_extra_stack() {
        use crate::classic_tables::{ClassicFiles, TableView};
        let types = "ItemType\tCode\tEquiv1\tEquiv2\tRepair\tQuiver\tThrowable\tStaffMods\tClass\n\
            Throwing Knife\ttkni\t\t\t1\t\t1\t\t\n";
        let files = price_files(&[(mp::WEAPONS, D2R_THROWING), (mp::ITEMTYPES, types)]);
        let compiled = "Stat\t*ID\tEncode\tAdd\tMultiply\nitem_singleskill\t0\t\t\t\nitem_indesctructible\t1\t\t\t\n\
            item_charged_skill\t2\t3\t\t\nitem_replenish_durability\t3\t\t\t\nitem_replenish_quantity\t4\t\t\t\nitem_extra_stack\t5\t\t\t\n";
        let load = |view| {
            let reader = ClassicFiles::with_view(&files, view);
            PriceFeed::load(|p| reader.read(p))
        };
        let native = load(TableView::D2r(Ok(compiled)));
        assert_eq!(native.error(), None);
        let ctx = PriceContext { npc_class: 1, difficulty: 0, player_level: Some(90), reduced_prices: Some(0), quest_reward: &|_| Some(false) };
        let gamble = PriceItem { code: "bkf", format: Some(101), ..Default::default() };
        assert_eq!(native.price(&gamble, &ctx, Transaction::Gamble).map(|p| p.gold), Ok(45_600));
        assert_eq!(load(TableView::Classic).price(&gamble, &ctx, Transaction::Gamble).map(|p| p.gold), Ok(42_922));

        let bonus = [PriceStat { id: 5, param: 0, value: 40 }];
        let mut knife = PriceItem {
            code: "bkf", identified: true, quality: Some(2), quantity: Some(240), durability: Some((8, 8)),
            socket_fillers: Some(&[]), stats: Some(&[]), ..Default::default()
        };
        assert_eq!(native.repair_tip(&knife, &ctx), Ok(RepairTip::NoLine));
        knife.stats = Some(&bonus);
        assert!(matches!(native.repair_tip(&knife, &ctx), Ok(RepairTip::Cost(_))));
        let missing = load(TableView::D2r(Err("native columns missing")));
        assert!(missing.error().is_some_and(|e| e.contains("native columns missing")));
    }

    /// At Gheed, a level 90 Barbarian with no price reduction pays 42,922 for `bkf` and 39,210 for `glv`.
    /// Using the installed stack sizes gives 45,600 and 41,381 instead.
    /// The gamble base takes `(minstack + maxstack) / 2` item costs. For bkf this gives (30 + 160) / 2 = 95
    /// in 1.14d and (45 + 240) / 2 = 142 in the installed tables.
    #[test]
    fn gamble_price_the_1_14d_stacks_give_the_server_charges() {
        use d2r_ui::merchant_prices as mp;
        let (classic, note) = crate::classic_tables::classic_table(mp::WEAPONS, D2R_THROWING.as_bytes().to_vec());
        let text = String::from_utf8(classic).unwrap();
        assert!(text.contains("Balanced Knife\ttkni\t\tbkf\t8\t0\t13\t15\t9195\t1\t30\t160\t60\tbkf\t9bk\t7bk\r\n"), "{text}");
        assert!(text.contains("Ghost Glaive\tjave\t\t7gl\t16\t0\t79\t241\t61039\t1\t8\t75\t20\tglv\t9gl\t7gl\r\n"), "{text}");
        assert!(text.starts_with(D2R_THROWING.lines().next().unwrap()), "header unchanged");
        assert!(text.contains("Hand Axe\taxe\t\thax\t28\t0\t3\t100\t400\t0\t0\t0\t0\thax\t9ha\t7ha\r\n"), "a row the rules do not name");
        assert_eq!(text.matches("\r\n").count(), 8, "every line keeps its CRLF");
        let note = note.unwrap();
        assert!(note.starts_with("weapons 18 cells (installed values kept: row tkf #1"), "{note}");
        // other tables pass through unchanged
        let types = b"ItemType\tCode\r\n".to_vec();
        assert_eq!(crate::classic_tables::classic_table(mp::ITEMTYPES, types.clone()), (types, None));

        let gheed = PriceContext { npc_class: 1, difficulty: 0, player_level: Some(90), reduced_prices: Some(0), quest_reward: &|_| Some(false) };
        let gamble = |feed: &PriceFeed, code| feed.price(&PriceItem { code, format: Some(101), ..Default::default() }, &gheed, Transaction::Gamble).map(|p| p.gold);
        let (installed, fitted) = (feed_with(Some(D2R_THROWING)), feed_with(Some(&text)));
        assert_eq!((gamble(&installed, "bkf"), gamble(&installed, "glv")), (Ok(45_600), Ok(41_381)), "what the client showed");
        assert_eq!((gamble(&fitted, "bkf"), gamble(&fitted, "glv")), (Ok(42_922), Ok(39_210)), "what the server charged");
        assert_eq!(gamble(&fitted, "hax"), gamble(&installed, "hax"), "no stack: unchanged");
    }

    /// Check `load_feed` against level 90 prices at Gheed without price reductions. The corrected stacks affect
    /// `bkf` (42,922) and `glv` (39,210). The other prices remain `clw` 47,360, `bld` 49,968 and `scy` 46,666.
    #[test]
    fn gamble_price_installed_tables_with_the_1_14d_values_match_the_server_charges() {
        use d2r_ui::assets::{Files, GameReader};
        let reader = GameReader::new().expect("the installed game files");
        let raw = PriceFeed::load(|path| reader.read(path));
        let feed = PriceFeed::load(|path| reader.read(path).map(|b| crate::classic_tables::classic_table(path, b).0));
        assert_eq!(feed.error(), None);
        let gheed = PriceContext { npc_class: 147, difficulty: 0, player_level: Some(90), reduced_prices: Some(0), quest_reward: &|_| Some(false) };
        let gamble = |feed: &PriceFeed, code| feed.price(&PriceItem { code, format: Some(101), ..Default::default() }, &gheed, Transaction::Gamble).map(|p| p.gold);
        for (code, charged) in [("bkf", 42_922), ("glv", 39_210), ("clw", 47_360), ("bld", 49_968), ("scy", 46_666)] {
            assert_eq!(gamble(&feed, code), Ok(charged), "{code}");
        }
        assert_eq!((gamble(&raw, "bkf"), gamble(&raw, "glv")), (Ok(45_600), Ok(41_381)), "the installed stacks: what the client showed");
        let (_, note) = crate::classic_tables::classic_table(d2r_ui::merchant_prices::WEAPONS, reader.read(d2r_ui::merchant_prices::WEAPONS).unwrap());
        assert!(note.as_deref().is_some_and(|n| n.starts_with("weapons ") && !n.contains("kept")), "every 1.14d weapons rule finds its cell: {note:?}");
    }

    /// The stack prices that read the full stack (`maxstack` + `item_extra_stack`), with the
    /// installed (D2R) cells and through the classic view (`crate::classic_tables`, 1.14d). AUTHORED rows: costs,
    /// multipliers and the smith row are test values; the stack cells are the installed `tkf` (60 / 240 / 120) and
    /// `aqv` (150 / 500 / 250) ones, the 1.14d ones come from d2-compat (tkf 40 / 160 / 75, aqv 100 / 350 / 200).
    /// Knife unit offer = 100 * 512 / 1024
    /// = 50, unit refill 100 * 128 / 1024 = 12; refill = 12 * (full - quantity), offer = 50 * full - refill, buy =
    /// 100 * quantity. Quiver: buy and offer by quantity, and its type is not a repair type (no refill line).
    fn stack_feeds() -> (PriceFeed, PriceFeed) {
        let weapons = "name\ttype\ttype2\tcode\tdurability\tnodurability\tlevel\tcost\tgamble cost\tstackable\tminstack\tmaxstack\tspawnstack\r\n\
            Throwing Knife\ttkni\t\ttkf\t4\t0\t2\t100\t0\t1\t60\t240\t120\r\n";
        let misc = "name\ttype\ttype2\tcode\tnodurability\tlevel\tcost\tgamble cost\tstackable\tminstack\tmaxstack\tspawnstack\r\n\
            Arrows\tbowq\t\taqv\t1\t1\t1024\t0\t1\t150\t500\t250\r\n";
        let types = "ItemType\tCode\tEquiv1\tEquiv2\tRepair\tQuiver\tThrowable\tStaffMods\tClass\n\
            Throwing Knife\ttkni\t\t\t1\t\t1\t\t\nArrows\tbowq\t\t\t0\tbow\t0\t\t\n";
        let monstats = "Id\tLevel\tLevel(N)\tLevel(H)\nskeleton\t1\t1\t1\nsmith\t1\t1\t1\n";
        let npc = format!(
            "npc\tbuy mult\tsell mult\trep mult\tquestflag A\tquestbuymult A\tquestsellmult A\tquestrepmult A\tquestflag B\tquestbuymult B\tquestsellmult B\tquestrepmult B\tquestflag C\tquestbuymult C\tquestsellmult C\tquestrepmult C\tmax buy\tmax buy (N)\tmax buy (H)\n\
             smith\t512\t1024\t128{}\t100000\t100000\t100000\n",
            "\t".repeat(12)
        );
        let skills = "skill\t*Id\treqlevel\tcost mult\tcost add\nTest\t54\t1\t0\t120\n";
        let tables = [(mp::WEAPONS, weapons), (mp::MISC, misc), (mp::ITEMTYPES, types), (mp::MONSTATS, monstats), (mp::NPC, npc.as_str()), (mp::SKILLS, skills)];
        let installed = feed_from(&tables);
        let fitted: Vec<(&str, String)> = tables
            .iter()
            .map(|(p, t)| (*p, String::from_utf8(crate::classic_tables::classic_table(p, t.as_bytes().to_vec()).0).unwrap()))
            .collect();
        let classic = feed_from(&fitted.iter().map(|(p, t)| (*p, t.as_str())).collect::<Vec<_>>());
        (installed, classic)
    }

    #[test]
    fn classic_stacks_refill_and_sell_values_read_the_1_14d_full_stack() {
        let (installed, classic) = stack_feeds();
        let smith = PriceContext { npc_class: 1, difficulty: 0, player_level: Some(90), reduced_prices: Some(0), quest_reward: &|_| Some(false) };
        let stack = |code, quantity, durability| PriceItem {
            code,
            identified: true,
            quality: Some(2),
            quantity: Some(quantity),
            durability,
            socket_fillers: Some(&[]),
            stats: Some(&[]),
            ..Default::default()
        };
        let gold = |feed: &PriceFeed, item: &PriceItem, t| feed.price(item, &smith, t).map(|p| p.gold);
        let tip = |feed: &PriceFeed, item: &PriceItem| feed.repair_tip(item, &smith).map(|t| match t {
            RepairTip::Cost(p) => Some(p.gold),
            _ => None,
        });

        let knife = stack("tkf", 120, Some((4, 4)));
        for (feed, full, refill, offer) in [(&installed, 240, 1_440, 10_560), (&classic, 160, 480, 7_520)] {
            assert_eq!(gold(feed, &knife, Transaction::Repair), Ok(refill), "refill to {full}");
            assert_eq!(tip(feed, &knife), Ok(Some(refill)), "repair cursor line, full {full}");
            assert_eq!(feed.repair_all(std::slice::from_ref(&knife), &smith).map(|p| p.gold), Ok(refill), "Repair All, full {full}");
            assert_eq!(gold(feed, &knife, Transaction::Sell), Ok(offer), "sell value, full {full}");
            assert_eq!(gold(feed, &knife, Transaction::Buy), Ok(12_000), "the buy price reads no stack maximum");
        }
        let full = stack("tkf", 160, Some((4, 4)));
        assert_eq!(tip(&classic, &full), Ok(None), "a full 1.14d stack needs no refill");
        assert_eq!(tip(&installed, &full), Ok(Some(960)), "the installed tables would refill 80 more");
        assert_eq!(classic.repair_all(std::slice::from_ref(&full), &smith).map(|p| p.gold), Ok(0));

        let quiver = stack("aqv", 200, None);
        for feed in [&installed, &classic] {
            assert_eq!((gold(feed, &quiver, Transaction::Buy), gold(feed, &quiver, Transaction::Sell)), (Ok(200), Ok(100)));
            assert_eq!(tip(feed, &quiver), Ok(None), "not a repair type");
        }
    }

    fn stack_items(catalog: Arc<ItemCatalog>) -> LiveItems {
        let mut items = LiveItems::with_server_columns(Some(catalog), &crate::server_stats::ServerColumns::Installed);
        items.set_player(1);
        items
    }

    fn knife_catalog() -> Arc<ItemCatalog> {
        struct Files;
        impl CatalogFiles for Files {
            fn read(&self, path: &str) -> Result<Vec<u8>, String> {
                let table = match path {
                    mp::WEAPONS => "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\tstackable\tminstack\tmaxstack\tspawnstack\tgemsockets\tnodurability\tdurability\n\
                        Throwing Knife\ttkni\ttkf\ttkf\t1\t2\tinvtkf\t1\t60\t240\t120\t0\t0\t4\n",
                    mp::ARMOR | mp::MISC => "name\ttype\tcode\n",
                    mp::ITEMTYPES => "Code\tEquiv1\tThrowable\ntkni\tweap\t1\nweap\t\t0\n",
                    mp::ITEMSTATCOST => "Stat\t*ID\tSave Bits\tSave Add\tSave Param Bits\tValShift\top\top stat1\top stat2\top stat3\n\
                        armorclass\t31\t11\t10\ndurability\t72\t9\t0\nmaxdurability\t73\t8\t0\nitem_indesctructible\t152\t1\t0\n\
                        item_numsockets\t194\t4\t0\nitem_charged_skill\t204\t16\t0\t16\nitem_replenish_quantity\t253\t6\t0\nitem_extra_stack\t254\t8\t0\n",
                    _ => return Err(format!("{path}: not found")),
                };
                Ok(table.as_bytes().to_vec())
            }
            fn contains(&self, _: &str) -> bool { false }
        }
        Arc::new(ItemCatalog::load(&crate::classic_tables::ClassicFiles::new(&Files), "enUS"))
    }

    // Authored complete item, in the bag (slot 0) or equipped. The tail starts with the quality data.
    fn stack_packet(id: u32, slot: u32, flags: u32, code: &[u8; 4], quality: u32, tail: &[(u32, usize)]) -> ItemPacket {
        let (mode, page, action) = if slot == 0 { (0, 1, ItemAction::PutInContainer) } else { (1, 0, ItemAction::Equip) };
        let mut fields = vec![(flags, 32), (101, 10), (mode, 3), (slot, 4), (0, 8), (page, 3),
                              (u32::from_le_bytes(*code), 32), (0, 3), (75, 7), (quality, 4), (0, 1), (0, 1)];
        fields.extend_from_slice(tail);
        fields.push((511, 9));
        crate::live_items::tests::owned(action, id, (0, 1), d2_items::items::decode_item_bits(&pack(&fields)))
    }

    fn update(items: &mut LiveItems, id: u32, stat: u16, value: u32) {
        items.apply_stat(&d2_gs::item_commands::ItemStat { item: ItemGuid(id), stat, value, layer: 0 });
    }

    fn check_quantity(items: &LiveItems, id: u32, quantity: u32, max: i64) {
        let view = items.resolve_view(items.get(id).unwrap(), Location::Equipment(4), &mut Vec::new()).unwrap();
        let count = crate::presentation::HoverCount { current: i64::from(quantity), max, max_final: true };
        assert_eq!(view.hover.quantity, HoverField::Value(count));
    }

    #[test]
    fn classic_stacks_bonus_refill_uses_base_for_eligibility_and_full_capacity_for_prices() {
        let (_, feed) = stack_feeds();
        let catalog = knife_catalog();
        // (confirmed quantity, repair cost, sale offer). A bonus-only deficit still lowers
        // the offer unless the stack replenishes itself.
        let plain = [(159, 12, 7_988), (160, 0, 8_000), (161, 0, 8_000)];
        let bonus = [(159, 492, 9_508), (160, 0, 9_520), (161, 0, 9_532), (199, 0, 9_988), (200, 0, 10_000)];
        let replenishing = [(159, 1, 10_000), (160, 0, 10_000), (161, 0, 10_000), (199, 0, 10_000), (200, 0, 10_000)];
        for (extra, replenish, cases) in [(0, false, &plain[..]), (40, false, &bonus[..]), (40, true, &replenishing[..])] {
            let mut items = stack_items(catalog.clone());
            let mut wire = PriceWire::default();
            let mut tail = vec![(4, 8), (4, 9), (159, 9)];
            if replenish { tail.extend([(253, 9), (30, 6)]); }
            if extra != 0 { tail.extend([(254, 9), (extra, 8)]); }
            for (id, slot) in [(1, 4), (2, 0)] {
                let packet = stack_packet(id, slot, F, b"tkf ", 2, &tail);
                items.apply(&packet);
                wire.on_item(&packet, &items);
            }
            let full = 160 + extra;
            for &(quantity, cost, offer) in cases {
                for id in [1, 2] { update(&mut items, id, STAT_QUANTITY, quantity); }
                let prices = compute(&feed, &[], false, &items, &facts(), &|i| wire.header(i));
                let tip = if cost == 0 { RepairTip::NoLine } else { RepairTip::Cost(computed(cost, Transaction::Repair)) };
                let case = format!("{quantity}/{full}, replenish {replenish}");
                assert_eq!(prices.repair_tip(1), Some(tip), "equipped {case}");
                assert_eq!(prices.repair_tip(2), Some(tip), "bag {case}");
                assert_eq!(prices.repair_all_price(), Some(computed(cost, Transaction::Repair)), "equipped only {case}");
                assert_eq!(prices.sell_price(2), Some(computed(offer, Transaction::Sell)), "{case}");
                check_quantity(&items, 1, quantity, i64::from(full));
            }
        }
    }

    #[test]
    fn classic_stacks_bonus_refill_preserves_damage_charges_and_ethereal_refusal() {
        let (_, feed) = stack_feeds();
        let mut items = stack_items(knife_catalog());
        let mut wire = PriceWire::default();
        // Full charges, spent charges, real damage, and an ethereal item with both reasons.
        for (id, slot, flags, current, remaining) in [(1, 4, F, 4, 12), (2, 5, F, 4, 10), (3, 11, F, 3, 12), (4, 12, F | ItemFlags::ETHEREAL, 3, 10)] {
            let tail = [(4, 8), (current, 9), (160, 9), (204, 9), ((54 << 6) | 3, 16), ((12 << 8) | remaining, 16), (254, 9), (40, 8)];
            let packet = stack_packet(id, slot, flags, b"tkf ", 2, &tail);
            items.apply(&packet);
            wire.on_item(&packet, &items);
        }
        let prices = compute(&feed, &[], false, &items, &facts(), &|i| wire.header(i));
        assert_eq!(prices.repair_tip(1), Some(RepairTip::NoLine));
        // 40 missing at 12 gold each, plus 2/12 of the charged skill's 120 gold.
        assert_eq!(prices.repair_tip(2), Some(RepairTip::Cost(computed(500, Transaction::Repair))));
        assert_eq!(prices.repair_tip(3), Some(RepairTip::Cost(computed(480, Transaction::Repair))));
        assert_eq!(prices.repair_tip(4), Some(RepairTip::NoLine));
        assert_eq!(prices.repair_all_price(), Some(computed(980, Transaction::Repair)));
    }

    #[test]
    #[ignore = "requires installed item and pricing tables (D2R_GAME_FILES)"]
    fn classic_stacks_installed_titans_revenge_repairs_damage_but_not_bonus_capacity() {
        use crate::merchant_trade::{TradeDesk, TradeFacts};
        use d2_gs::merchant::MerchantStock;

        d2r_assets::gamefiles::require();
        let catalog = crate::classic_tables::item_catalog("enUS").unwrap();
        let unique = (0..4095).filter_map(|id| catalog.quality_row(QualityKind::Unique, id))
            .find(|row| row.code.as_ref().is_some_and(|c| c.as_str() == "ama")).expect("Titan's Revenge");
        let width = |id| usize::from(catalog.stat_defs().iter().find(|r| r.id == id).unwrap().save_bits);
        let tail = [(u32::from(unique.id), 12), (6, 8), (6, 9), (80, 9), (253, 9), (30, width(253)), (254, 9), (60, width(254))];
        let packet = stack_packet(1, 4, F, b"ama ", 7, &tail);
        let mut items = stack_items(Arc::new(catalog));
        items.apply(&packet);
        let mut wire = PriceWire::default();
        wire.on_item(&packet, &items);
        let feed = load_feed();
        let charsi = StoreFacts { npc_class: Some(154), ..facts() };
        let mut stock = MerchantStock::new();
        stock.open(17, StoreMode::Trade);
        stock.set_repair(true);
        let desk = TradeDesk::new();
        assert_eq!(items.entry(items.get(1).unwrap()).unwrap().max_stack, Some(80));
        for (quantity, durability, cost) in [(80, 6, 0), (79, 6, 1), (81, 6, 0), (81, 5, 1), (80, 5, 1), (80, 6, 0), (139, 6, 0), (140, 6, 0)] {
            update(&mut items, 1, STAT_QUANTITY, quantity);
            update(&mut items, 1, STAT_DURABILITY, durability);
            let prices = compute(&feed, &[], false, &items, &charsi, &|i| wire.header(i));
            let tip = if cost == 0 { RepairTip::NoLine } else { RepairTip::Cost(computed(cost, Transaction::Repair)) };
            assert_eq!(prices.repair_tip(1), Some(tip), "quantity {quantity}, durability {durability}");
            assert_eq!(prices.repair_all_price(), Some(computed(cost, Transaction::Repair)));
            let trade = TradeFacts { stock: &stock, items: &items, gold: None, bank: None };
            let request = desk.repair(17, 1, Location::Equipment(4), &trade);
            assert_eq!(request.is_ok(), cost != 0, "quantity {quantity}, durability {durability}: {request:?}");
            check_quantity(&items, 1, quantity, 140);
        }
    }

    #[test]
    fn a_worn_item_without_its_facts_leaves_repair_all_unknown() {
        let (feed, mut l) = (feed(), live());
        // a worn complete axe whose header and fields after the name were never decoded
        let item = bits(F, ItemMode::Equip, crate::live_items::tests::equip(d2_items::items::BodyLoc::RightArm), code(b"hax "));
        l.apply(&crate::live_items::tests::owned(ItemAction::Equip, 40, (0, crate::live_items::tests::ME), item));
        assert!(l.items().any(|i| i.id == 40 && matches!(i.place, Place::Equipped(_)) && l.is_local(i)));
        let p = compute(&feed, &[], false, &l, &facts(), &none);
        assert_eq!(p.repair_all, None, "one unknown worn item: no total, never a partial sum");
        assert_eq!(p.repair_tip(40), None);
        // an unidentified bag item gets its message without any price fact
        let unid = bits(F & !ItemFlags::IDENTIFIED, ItemMode::Stored, stored(0, 0, Some(InvPage::Inventory)), code(b"hax "));
        l.apply(&crate::live_items::tests::owned(ItemAction::PutInContainer, 41, (0, crate::live_items::tests::ME), unid));
        let p = compute(&feed, &[], false, &l, &facts(), &none);
        assert_eq!(p.repair_tip(41), Some(RepairTip::Unidentified));
        assert_eq!(repair_appenders(p.repair_tip(41)), vec![Appender { key: REPAIR_UNIDENTIFIED_LINE, number: None }]);
        let cost = Some(RepairTip::Cost(computed(83, Transaction::Repair)));
        assert_eq!(repair_appenders(cost), vec![Appender { key: REPAIR_COST_LINE, number: Some(83) }]);
    }

    #[test]
    fn quest_reward_reads_granted_or_pending() {
        let r = record(9, 0b10);
        assert_eq!(quest_reward(r.as_ref(), 9), Some(true), "pending");
        assert_eq!(quest_reward(r.as_ref(), 4), Some(false));
        assert_eq!(quest_reward(None, 4), None);
        assert_eq!(quest_reward(r.as_ref(), 300), None);
    }

    /// A duplicate *ID can hide a price term without a feed error. The installed duplicate has
    /// blank costs, so duplicate a priced stat's comment in memory and leave all data cells intact.
    #[test]
    fn native_vendors_compiled_bonus_reaches_store_price_and_hover() {
        use crate::classic_tables::{ClassicFiles, TableView};
        use crate::presentation::{VendorFacts, vendor_of};
        use crate::server_stats::ServerColumns;
        use d2_gs::merchant::MerchantStock;
        use d2r_ui::advanced_stats_panel::{ITEM_MODIFIERS, format_value, strings_en};
        use d2r_ui::item_stat_lines::{SkillNames, StatLine, StatText, StatValue, stat_lines};
        use d2r_ui::vendor_panel::{BUY_APPENDER, COST_LINE, VendorHover, tooltip_appenders};

        struct DuplicateComment<'a>(&'a dyn CatalogFiles);
        impl CatalogFiles for DuplicateComment<'_> {
            fn read(&self, path: &str) -> Result<Vec<u8>, String> {
                let bytes = self.0.read(path)?;
                if path != mp::ITEMSTATCOST {
                    return Ok(bytes);
                }
                let table = String::from_utf8(bytes).unwrap();
                let row = "\nfireresist\t39\t";
                assert_eq!(table.matches(row).count(), 1);
                Ok(table.replace(row, "\nfireresist\t40\t").into_bytes())
            }
            fn contains(&self, path: &str) -> bool {
                self.0.contains(path)
            }
        }

        let files = DuplicateComment(d2r_assets::gamefiles::require());
        let columns = ServerColumns::read_d2r(&files).unwrap();
        let ServerColumns::D2r { itemstatcost, .. } = &columns else { panic!("native columns") };
        let view = ClassicFiles::with_view(&files, TableView::D2r(Ok(itemstatcost.as_ref())));
        let catalog = Arc::new(ItemCatalog::load(&view, "enUS"));
        let mut items = LiveItems::with_server_columns(Some(catalog), &columns);
        items.set_player(1);
        let mut stock = MerchantStock::new();
        stock.open(17, StoreMode::Trade);
        let mut wire = PriceWire::default();

        // Identified magic ring in store page zero. No affixes. Native fire resistance is 210 - 200.
        let bits = pack(&[
            (F | ItemFlags::IN_STORE, 32), (105, 10), (0, 3), (0, 4), (0, 8), (1, 3),
            (u32::from_le_bytes(*b"rin "), 32), (0, 3), (30, 7), (4, 4), (0, 1), (0, 1),
            (0, 22), (39, 9), (210, 9), (511, 9),
        ]);
        let mut frame = vec![0x9c, ItemAction::AddToShop.raw(), (8 + bits.len()) as u8, 0];
        frame.extend(33u32.to_le_bytes());
        frame.extend(bits);
        let (packet, used) = d2_items::items::decode_item_packet(&frame).unwrap().unwrap();
        assert_eq!(used, frame.len());
        confirm(&mut items, &mut stock, &mut wire, &packet);
        let merchant = crate::merchant_view::build(&stock, &mut items).unwrap();
        let show = |cache: &mut VendorPriceCache, feed: &PriceFeed, discount| {
            let input = StoreFacts { npc_class: Some(148), reduced_prices: discount, ..facts() };
            let prices = cache.publish(feed, Some(&merchant), &items, input, &wire);
            vendor_of(&merchant, VendorFacts { prices, ..Default::default() })
        };

        // The raw parser loses stat 39. The compiled reader retains both its flat and scaled terms.
        let raw_feed = PriceFeed::load(|path| files.read(path));
        assert_eq!(raw_feed.error(), None);
        let raw = show(&mut VendorPriceCache::default(), &raw_feed, Some(0));
        assert_eq!(raw.items[0].price, Some(computed(1_800, Transaction::Buy)));
        let feed = PriceFeed::load(|path| view.read(path));
        assert_eq!(feed.error(), None);
        let mut cache = VendorPriceCache::default();
        let vendor = show(&mut cache, &feed, Some(0));
        let [ring] = vendor.items.as_slice() else { panic!("expected exactly one store item") };
        let cost = 1_800 + 43 + 10 * 1_800 * 20 / 1_024;
        assert_eq!(ring.price, Some(computed(cost, Transaction::Buy)));
        let hover = VendorHover::Store { item_id: ring.item.id, tab: ring.tab };
        let buy = Appender { key: BUY_APPENDER, number: None };
        assert_eq!(tooltip_appenders(hover, ring.price.map(|p| p.gold)), [Appender { key: COST_LINE, number: Some(cost) }, buy]);
        // A missing discount on the same store revision must invalidate the cached price line.
        let unknown = show(&mut cache, &feed, None);
        assert_eq!(unknown.items[0].price, None);
        assert_eq!(tooltip_appenders(hover, unknown.items[0].price.map(|p| p.gold)), [buy]);

        let HoverField::Value(lists) = &ring.item.hover.stats else { panic!("missing store stats") };
        assert!(lists.complete);
        let [stat] = lists.base.as_slice() else { panic!("expected fire resistance") };
        assert_eq!((stat.id, stat.param, stat.value), (39, 0, 10));
        let strings = strings_en(&String::from_utf8(view.read(ITEM_MODIFIERS).unwrap()).unwrap()).unwrap();
        let text = StatText::parse(&String::from_utf8(view.read(mp::ITEMSTATCOST).unwrap()).unwrap(), &strings).unwrap();
        let values = [StatValue { id: stat.id, param: stat.param, value: stat.value }];
        let lines = stat_lines(&text, &SkillNames::default(), &values, lists.complete);
        assert_eq!(lines, [StatLine::Text { ids: vec![39], text: format_value(&strings["ModStr1j"], 10).unwrap() }]);
    }

    /// Missing quest inputs and genuinely blank quest columns must remain distinct.
    #[test]
    fn native_vendors_installed_npc_quest_cells_control_price_visibility() {
        use crate::classic_tables::{ClassicFiles, TableView};
        use crate::server_stats::ServerColumns;
        let files = d2r_assets::gamefiles::require();
        let columns = ServerColumns::read_d2r(files).unwrap();
        let ServerColumns::D2r { itemstatcost, .. } = &columns else { panic!("native columns") };
        let feed = |view| {
            let reader = ClassicFiles::with_view(files, view);
            let feed = PriceFeed::load(|path| reader.read(path));
            assert_eq!(feed.error(), None);
            feed
        };
        let view = TableView::D2r(Ok(itemstatcost.as_ref()));
        let native = feed(view);
        let classic = feed(TableView::Classic);
        let catalog = ItemCatalog::load(&ClassicFiles::with_view(files, view), "enUS");
        let mut items = LiveItems::with_server_columns(Some(Arc::new(catalog)), &columns);
        items.set_player(1);
        compact(&mut items, 30, b"hp1 ", true);
        let price = |feed: &PriceFeed, class, quest_record| {
            let input = StoreFacts { npc_class: Some(class), quest_record, ..facts() };
            compute(feed, &[30], false, &items, &input, &none).store_price(30).map(|p| p.gold)
        };
        // Jamella has no installed quest modifier. Malah uses quest 35. Classic adds quest 41.
        assert_eq!(price(&native, 405, None), Some(30));
        assert_eq!(price(&native, 405, record(41, 1)), Some(30));
        assert_eq!(price(&classic, 405, record(41, 1)), Some(27));
        assert_eq!(price(&native, 513, None), None);
        assert_eq!(price(&native, 513, record(41, 1)), Some(60));
        assert_eq!(price(&native, 513, record(35, 2)), Some(30));
        assert_eq!(price(&classic, 513, record(41, 1)), Some(54));
    }
}
