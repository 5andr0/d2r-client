//! The NPC menu rows whose 1.14d callbacks send a message at once. They are Cain's Identify Items
//! (C2S 0x34) and the hireling NPCs' Resurrect (C2S 0x62).
//!
//! The rows come from `d2_gs::npc_menu` through `crate::npc_menu_view`, which offers the store rows and
//! Talk only. This module amends the published view (play.rs HOOK).
//!
//! - Cain's Identify Items (0xFB4, `NPCIdentify1`) sends 0x34 with the current NPC and waits.
//! - In Expansion, 0x9B supplies a dead hireling's name id and revive cost. A new game or name id
//!   0xFFFF removes the row. Otherwise insert Resurrect before Hire or at the end for Kashya (150),
//!   Greiz (198), Asheara (252), Tyrael (367) and Qual-Kehk (515). Send 0x62 with the NPC and wait.
//!   The label is tentative. Installed `ui.json` maps 0x1507 to `Dummy`, so use `hireresurrect` (22695).
//! - **Town rows** ([`town_rows`], decided at each open from the 0x28 interaction record):
//!   - Act travel. Warriv (155) Go East after Sisters to the Slaughter (quest 6), Meshif (210) Sail East after The
//!     Seven Tombs (quest 14) and, in an expansion game, Tyrael (367) Travel to Harrogath after Terror's End (quest
//!     26) take slot 1. Warriv (175) Go West and Meshif (264) Sail West are static.
//!     Travel ends the interaction (0x30) and then
//!     sends client 0x38 action 0 with the destination level ([`TRAVEL_ROWS`], [`NpcAfterClose`]).
//!   - Akara (148) Reset Stat/Skill Points (string 0x2BA0) at slot 2 after Den of Evil (quest 1). The menu build
//!     draws it only while Respec (quest 41) is not completed and its reward waits, or in Hell. The row opens the
//!     confirmation (title 0x2BA0, OK 0xD49, Cancel 0xD48). OK ends the interaction and sends 0x38
//!     action 0 with item 0. Cancel and Esc return to the menu with `cursor_pass`. Clicking outside exits.
//!   - Cain's Identify Items reads "Identify Items: <count x 100>" (string 0xFB5) while The Search for Cain (quest
//!     4) is neither completed nor waiting for its reward.
//! - **UNRESOLVED.**
//!   - The Hire row: it opens the hire list dialog, and 0x36 goes out from that list (not wired yet).
//!   - The Resurrect fallback name 0x2B0D for name id 0x421 has no installed text (the row is not drawn).
//!   - The server also offers Act V -> Act IV travel at Cain (0x208); the classic menu table has no such row.

use std::sync::Arc;

use d2_gs::hirelings::HirelingDeath;
use d2_gs::npc_menu::{ItemService, MenuEntry};

pub mod revive_request;
pub mod revive_service;

use revive_request::ReviveTicket;

use crate::npc_menu_view::{NpcMenuRow, NpcMenuView};

/// monstats classes that get the Resurrect row: Kashya, Greiz, Asheara, Tyrael, Qual-Kehk.
pub const RESURRECT_CLASSES: [u16; 5] = [0x96, 0xC6, 0xFC, 0x16F, 0x203];
/// The installed `hireresurrect` id (module note).
pub const RESURRECT_TEXT_ID: u16 = 22695;


/// A session-owned 0x9B becomes a service quote only for the current accepted expansion NPC.
pub fn revive_quote(death: Option<HirelingDeath>, class: u16, expansion: bool) -> Option<HirelingDeath> {
    death.filter(|d| d.name_string != 0xffff && expansion && RESURRECT_CLASSES.contains(&class))
}

/// The installed text and one exact name (`hireresurrect2` + `mercenaries.json`, including `0x421` Jarulf).
pub(crate) fn revive_text(quote: HirelingDeath, strings: &super::strings::ClassicStrings) -> Option<String> {
    let template = strings.key("hireresurrect2")?;
    let name = strings.get(quote.name_string)?;
    Some(super::strings::format(template, &[name, &quote.revive_cost.to_string()]))
}

/// The last 0x9B of this game named a dead hireling.
pub fn dead_hireling(death: Option<HirelingDeath>) -> bool {
    death.is_some_and(|d| d.name_string != 0xFFFF)
}

/// Cain's class must own the source menu's Identify Items callback.
pub fn offers_identify(class: u16) -> bool {
    d2_gs::npc_menu::menu_of(class).is_some_and(|rows| rows.contains(&MenuEntry::IdentifyItems))
}

/// Kashya (150) and Qual-Kehk (515) have quest/level-gated `Hire` rows omitted from
/// static `NPC_MENUS`; insert `MenuEntry::Hire` once the server answers `0x38(3)` with `0x4E` hire offers.
/// `D2R_HIRE_MENU_ROW=0` disables.
fn hire_menu_row_on() -> bool {
    std::env::var("D2R_HIRE_MENU_ROW").map_or(true, |v| v.trim() != "0")
}

/// Decide whether to show Hire (0xD45) after Talk as the menu opens. Check flag 0 in the 0x28
/// quest record for Kashya (0x96, quest 2) or Qual-Kehk (0x203, quest 36). Level 8 also unlocks
/// Kashya. Greiz (0xC6) and Asheara (0xFC) always list Hire. Request offers separately with 0x38(3).
/// If the quest record is missing and the decision is unknown, return None for the 0x4E fallback.
/// Retail parity remains tentative.
pub fn source_hire_row(class: u16, record: Option<&d2_gs::quest_record::QuestRecord>, level: Option<u32>) -> Option<bool> {
    let quest = match class {
        0x96 => 2,
        0x203 => 36,
        _ => return Some(false),
    };
    if class == 0x96 && level.is_some_and(|l| l >= 8) {
        return Some(true);
    }
    record?.flag(quest, 0)
}

/// Show Deckard Cain's `"Identify Items"` row ONLY when the player
/// has at least one unidentified item in Inventory OR inside a Horadric Cube carried in Inventory, and immediately
/// hide it once all items are identified. `D2R_CAIN_IDENTIFY_VISIBILITY=0` disables.
pub fn cain_identify_visibility_on() -> bool {
    std::env::var("D2R_CAIN_IDENTIFY_VISIBILITY").map_or(true, |v| v.trim() != "0")
}

/// True when the local player has at least one unidentified item in Inventory (`Place::Bag`), OR inside the
/// Horadric Cube (`Place::Cube`) while the Horadric Cube (`box`) is carried in Inventory (`Place::Bag`).
pub fn has_unidentified_for_cain(items: &crate::live_items::LiveItems) -> bool {
    unidentified_for_cain(items) > 0
}

/// The unidentified items Cain's row counts (the set of [`has_unidentified_for_cain`]).
pub fn unidentified_for_cain(items: &crate::live_items::LiveItems) -> u32 {
    use crate::live_items::Place;
    use d2_items::items::ItemFlags;
    let cube_in_bag = items.items().any(|item| {
        items.is_local(item)
            && matches!(item.place, Place::Bag { .. })
            && item.code.as_ref().is_some_and(|c| c.as_str() == "box")
    });
    let count = items.items().filter(|item| {
        if !items.is_local(item) || !item.flags.is_some_and(|f| !f.has(ItemFlags::IDENTIFIED)) {
            return false;
        }
        match item.place {
            Place::Bag { .. } => true,
            Place::Cube { .. } => cube_in_bag,
            _ => false,
        }
    }).count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Quest record flags the town rows read (`QuestRecord::flag`).
const COMPLETED: u8 = 0;
const REWARD_AWAITS: u8 = 1;
/// Den of Evil, Search for Cain, Sisters to the Slaughter, The Seven Tombs, Terror's End, Respec.
const QUEST_DEN: u8 = 1;
const QUEST_CAIN: u8 = 4;
const QUEST_ANDARIEL: u8 = 6;
const QUEST_TOMBS: u8 = 14;
// Travel grants Act V access (28) after the first trip has been authorized.
const QUEST_TERRORS_END: u8 = 26;
const QUEST_RESPEC: u8 = 41;
/// Akara's monstats class.
pub const AKARA_CLASS: u16 = 0x94;
/// The respec row and its confirm dialog: `respec` "Reset Stat/Skill Points", `ok`, `Back` "cancel".
pub const RESPEC_TEXT_ID: u16 = 0x2BA0;
pub const CONFIRM_OK_TEXT_ID: u16 = 0xD49;
pub const CONFIRM_CANCEL_TEXT_ID: u16 = 0xD48;
/// Cain's priced row, `NPCIdentify2` "Identify Items: %d".
pub const IDENTIFY_COST_TEXT_ID: u16 = 0xFB5;
/// Gold per item of Cain's priced row.
pub const IDENTIFY_COST_PER_ITEM: u32 = 100;

/// The act travel rows: NPC class, row, destination level, and the quest whose Completed flag adds the row at the open
/// (None: a static row of `d2_gs::npc_menu::NPC_MENUS`).
pub const TRAVEL_ROWS: [(u16, MenuEntry, u8, Option<u8>); 5] = [
    (155, MenuEntry::GoEast, 40, Some(QUEST_ANDARIEL)),
    (175, MenuEntry::GoWest, 1, None),
    (210, MenuEntry::SailEast, 75, Some(QUEST_TOMBS)),
    (264, MenuEntry::SailWest, 40, None),
    (367, MenuEntry::TravelToHarrogath, 109, Some(QUEST_TERRORS_END)),
];

/// The destination level of a travel row of `class`.
pub fn travel_level(class: u16, entry: MenuEntry) -> Option<u8> {
    TRAVEL_ROWS.iter().find(|&&(c, e, _, _)| c == class && e == entry).map(|&(_, _, level, _)| level)
}

/// A town row's client 0x38 action 0 that follows the written close (client 0x30) of its NPC: the act travel rows
/// with their destination level, Akara's respec with 0 (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NpcAfterClose {
    pub npc: u32,
    /// The destination level of a travel row; None: the respec.
    pub travel: Option<u8>,
}

impl NpcAfterClose {
    pub fn travel(npc: u32, level: u8) -> Self {
        Self { npc, travel: Some(level) }
    }

    pub fn respec(npc: u32) -> Self {
        Self { npc, travel: None }
    }

    pub fn message(self) -> d2_gs::d2gs_messages::ClientMessage {
        use d2_gs::d2gs_messages::{c2s, ClientMessage};
        ClientMessage::NpcTrade(c2s::NpcTrade { action: 0, npc_id: self.npc, item_id: self.travel.map_or(0, u32::from) })
    }
}

/// The runtime rows of one menu open, decided from the 0x28 interaction record and the game (module note).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TownRows {
    /// Warriv's Go East, Meshif's Sail East or Tyrael's Travel to Harrogath.
    pub travel: Option<MenuEntry>,
    /// Akara's Reset Stat/Skill Points.
    pub respec: bool,
    /// Cain's identify price while The Search for Cain is unfinished.
    pub identify_cost: Option<u32>,
    /// The NPC's item service reward (Charsi Imbue, Larzuk Add Sockets, Anya Personalize) is already marked completed.
    pub service_completed: bool,
}

/// The NPC's pending item-service quest reward, excluding rewards already marked completed (flag 0).
pub fn pending_item_service(class: u16, record: Option<&d2_gs::quest_record::QuestRecord>) -> Option<ItemService> {
    let service = d2_gs::npc_menu::item_service_of(class, record)?;
    let completed = record.and_then(|r| r.flag(service.quest, COMPLETED)) == Some(true);
    (!completed).then_some(service)
}

/// The runtime rows of `class` for this open. `unidentified`: [`unidentified_for_cain`].
pub fn town_rows(
    class: u16, record: Option<&d2_gs::quest_record::QuestRecord>, expansion: bool, difficulty: u8, unidentified: u32,
) -> TownRows {
    let flag = |quest: u8, flag: u8| record.and_then(|r| r.flag(quest, flag)) == Some(true);
    let travel = TRAVEL_ROWS.iter()
        .find(|&&(c, _, _, quest)| c == class && quest.is_some_and(|q| flag(q, COMPLETED)))
        .filter(|&&(_, entry, _, _)| expansion || entry != MenuEntry::TravelToHarrogath)
        .map(|&(_, entry, _, _)| entry);
    let respec = class == AKARA_CLASS
        && record.is_some()
        && flag(QUEST_DEN, COMPLETED)
        && !flag(QUEST_RESPEC, COMPLETED)
        && (flag(QUEST_RESPEC, REWARD_AWAITS) || difficulty == 2);
    let identify_cost = (offers_identify(class)
        && record.is_some()
        && !flag(QUEST_CAIN, COMPLETED)
        && !flag(QUEST_CAIN, REWARD_AWAITS)
        && unidentified > 0)
        .then(|| unidentified.saturating_mul(IDENTIFY_COST_PER_ITEM));
    let service_completed = d2_gs::npc_menu::ITEM_SERVICES
        .iter()
        .find(|s| s.class == class)
        .is_some_and(|s| flag(s.quest, COMPLETED));
    TownRows { travel, respec, identify_cost, service_completed }
}

/// The view with the rows of this module; None when nothing changes.
#[cfg(test)]
fn amend(view: &NpcMenuView, quote: Option<HirelingDeath>, waiting: bool, service: Option<ItemService>) -> Option<NpcMenuView> {
    amend_with_hire_offers(view, quote, waiting, service, false, true)
}

#[cfg(test)]
fn amend_with_hire_offers(
    view: &NpcMenuView,
    quote: Option<HirelingDeath>,
    waiting: bool,
    service: Option<ItemService>,
    has_hire_offers: bool,
    cain_has_unid: bool,
) -> Option<NpcMenuView> {
    amend_town(view, quote, waiting, service, has_hire_offers, cain_has_unid, TownRows::default())
}

fn amend_town(
    view: &NpcMenuView,
    quote: Option<HirelingDeath>,
    waiting: bool,
    service: Option<ItemService>,
    has_hire_offers: bool,
    cain_has_unid: bool,
    town: TownRows,
) -> Option<NpcMenuView> {
    let mut rows = view.rows.clone();
    let mut changed = false;
    // The act travel rows: the runtime one at slot 1 (after Talk), the static ones made available.
    if let Some(entry) = town.travel.filter(|&e| travel_level(view.class, e).is_some() && !rows.iter().any(|r| r.entry == e)) {
        rows.insert(1.min(rows.len()), NpcMenuRow { entry, string_id: entry.string_id(), available: true });
        changed = true;
    }
    for row in rows.iter_mut().filter(|r| !r.available && travel_level(view.class, r.entry).is_some()) {
        row.available = true;
        changed = true;
    }
    // Insert the pending Imbue, Add Sockets or Personalize reward at its menu index (suppressed once completed).
    if let Some(service) = service.filter(|s| !town.service_completed && s.class == view.class && !rows.iter().any(|r| r.entry == s.entry)) {
        let at = service.index.min(rows.len());
        rows.insert(at, NpcMenuRow { entry: service.entry, string_id: service.entry.string_id(), available: true });
        changed = true;
    }
    if offers_identify(view.class) {
        if cain_identify_visibility_on() && !cain_has_unid {
            let before = rows.len();
            rows.retain(|r| r.entry != MenuEntry::IdentifyItems);
            if rows.len() != before {
                changed = true;
            }
        } else {
            for row in rows.iter_mut().filter(|r| r.entry == MenuEntry::IdentifyItems && !r.available) {
                row.available = true;
                changed = true;
            }
        }
    }
    // The Hire row opens the hire list (`hire_list`) at the NPCs whose dialog requests it.
    if super::hire_list::HIRE_NPC_CLASSES.contains(&view.class) {
        if hire_menu_row_on() && has_hire_offers && !rows.iter().any(|r| r.entry == MenuEntry::Hire) {
            let at = rows.iter().position(|r| r.entry == MenuEntry::Talk).map_or(0, |i| i + 1);
            rows.insert(at, NpcMenuRow { entry: MenuEntry::Hire, string_id: MenuEntry::Hire.string_id(), available: true });
            changed = true;
        }
        for row in rows.iter_mut().filter(|r| r.entry == MenuEntry::Hire && !r.available) {
            row.available = true;
            changed = true;
        }
    }
    if quote.is_some() && !rows.iter().any(|r| r.entry == MenuEntry::ResurrectMerc) {
        let at = rows.iter().position(|r| r.entry == MenuEntry::Hire).unwrap_or(rows.len());
        rows.insert(at, NpcMenuRow { entry: MenuEntry::ResurrectMerc, string_id: RESURRECT_TEXT_ID, available: true });
        changed = true;
    }
    // Akara's respec row at slot 2 (after Talk and Trade), drawn by the presenter with its confirm dialog.
    let respec_at = (town.respec && view.class == AKARA_CLASS).then(|| 2.min(rows.len()));
    let identify_cost = town.identify_cost.filter(|_| rows.iter().any(|r| r.entry == MenuEntry::IdentifyItems));
    changed |= respec_at != view.respec_at || identify_cost != view.identify_cost;
    (changed || quote.is_some() || waiting).then(|| NpcMenuView {
        rows, revive_quote: quote, revive_waiting: waiting, respec_at, identify_cost, ..view.clone()
    })
}

/// The command a row of this module sends.
pub fn command_of(entry: MenuEntry) -> Option<super::commands::WireCommand> {
    match entry {
        MenuEntry::Hire => Some(super::commands::WireCommand::OpenHireList),
        _ => None,
    }
}

/// One amended Arc per source view and inputs, so the window's change key stays stable between frames.
#[derive(Default)]
pub struct NpcRows {
    cache: Option<(Arc<NpcMenuView>, Option<HirelingDeath>, Option<ReviveTicket>, bool, Option<ItemService>, bool, bool, TownRows, Arc<NpcMenuView>)>,
    /// The hire list is open: the NPC menu is not shown (the original frees its dialog; `hire_list::HireState`).
    pub hide: bool,
}

impl NpcRows {
    /// The last published view: the menu as the window draws it (static rows plus the reward, hire, revive and town
    /// rows); None while nothing is published or the hire list hides the menu. The quest test driver chooses from it.
    pub fn last(&self) -> Option<&Arc<NpcMenuView>> {
        self.cache.as_ref().filter(|_| !self.hide).map(|cache| &cache.8)
    }

    pub fn publish(
        &mut self, view: Option<Arc<NpcMenuView>>, quote: Option<HirelingDeath>, ticket: Option<ReviveTicket>, waiting: bool,
        service: Option<ItemService>,
    ) -> Option<Arc<NpcMenuView>> {
        self.publish_with_hire_offers(view, quote, ticket, waiting, service, false, true)
    }

    pub fn publish_with_hire_offers(
        &mut self, view: Option<Arc<NpcMenuView>>, quote: Option<HirelingDeath>, ticket: Option<ReviveTicket>, waiting: bool,
        service: Option<ItemService>, has_hire_offers: bool, cain_has_unid: bool,
    ) -> Option<Arc<NpcMenuView>> {
        self.publish_town(view, quote, ticket, waiting, service, has_hire_offers, cain_has_unid, TownRows::default())
    }

    /// [`Self::publish_with_hire_offers`] with the open's runtime town rows ([`town_rows`]).
    #[allow(clippy::too_many_arguments)]
    pub fn publish_town(
        &mut self, view: Option<Arc<NpcMenuView>>, quote: Option<HirelingDeath>, ticket: Option<ReviveTicket>, waiting: bool,
        service: Option<ItemService>, has_hire_offers: bool, cain_has_unid: bool, town: TownRows,
    ) -> Option<Arc<NpcMenuView>> {
        let Some(source) = view else {
            self.cache = None;
            return None;
        };
        if self.hide {
            return None;
        }
        if let Some((cached, cached_quote, cached_ticket, cached_wait, cached_service, cached_hire, cached_unid, cached_town, out)) = &self.cache
            && Arc::ptr_eq(cached, &source)
            && *cached_quote == quote
            && *cached_ticket == ticket
            && *cached_wait == waiting
            && *cached_service == service
            && *cached_hire == has_hire_offers
            && *cached_unid == cain_has_unid
            && *cached_town == town
        {
            return Some(out.clone());
        }
        let out = amend_town(&source, quote, waiting, service, has_hire_offers, cain_has_unid, town).map(|mut view| {
            view.revive_ticket = ticket;
            for row in view.rows.iter_mut().filter(|row| row.entry == MenuEntry::ResurrectMerc) {
                row.available = ticket.is_some() && !waiting;
            }
            Arc::new(view)
        }).unwrap_or_else(|| source.clone());
        self.cache = Some((source, quote, ticket, waiting, service, has_hire_offers, cain_has_unid, town, out.clone()));
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(class: u16, entries: &[MenuEntry]) -> NpcMenuView {
        NpcMenuView {
            npc: 8,
            class,
            title: None,
            opened: 1,
            talk_changes: 0,
            rows: entries.iter().map(|&entry| NpcMenuRow { entry, string_id: entry.string_id(), available: entry == MenuEntry::Trade }).collect(),
            talk: None,
            revive_ticket: None,
            revive_quote: None,
            revive_waiting: false,
            close_deferrals: 0,
            respec_at: None,
            identify_cost: None,
        }
    }

    #[test]
    fn wire_npc_rows_follow_the_classic_menu_options() {
        let death = |name_string| Some(HirelingDeath { name_string, revive_cost: 1234 });
        assert!(dead_hireling(death(0x0D57)));
        assert!(!dead_hireling(death(0xFFFF)));
        assert!(!dead_hireling(None));
        // Cain: Identify Items becomes available.
        let cain = view(0x109, &[MenuEntry::Talk, MenuEntry::IdentifyItems]);
        let got = amend(&cain, None, false, None).expect("identify");
        assert_eq!(got.rows.iter().map(|r| (r.entry, r.available)).collect::<Vec<_>>(), [(MenuEntry::Talk, false), (MenuEntry::IdentifyItems, true)]);
        // Kashya with a dead hireling: Resurrect before Hire.
        let kashya = view(0x96, &[MenuEntry::Talk, MenuEntry::Hire]);
        let got = amend(&kashya, revive_quote(death(0x0D57), kashya.class, true), false, None).expect("resurrect");
        assert_eq!(
            got.rows.iter().map(|r| (r.entry, r.string_id, r.available)).collect::<Vec<_>>(),
            [(MenuEntry::Talk, 0x0D35, false), (MenuEntry::ResurrectMerc, RESURRECT_TEXT_ID, true), (MenuEntry::Hire, 0x0D45, true)]
        );
        // Without Hire the row is appended; classic game, living hireling or another NPC: no row.
        let tyrael = view(0x16F, &[MenuEntry::Talk]);
        assert_eq!(amend(&tyrael, revive_quote(death(0x0D57), tyrael.class, true), false, None).unwrap().rows.last().map(|r| r.entry), Some(MenuEntry::ResurrectMerc));
        // Kashya without a dead hireling (or Classic): only the Hire row becomes available.
        let hire_only = |v: &NpcMenuView| v.rows.iter().map(|r| (r.entry, r.available)).collect::<Vec<_>>();
        assert_eq!(hire_only(&amend(&kashya, revive_quote(death(0x0D57), kashya.class, false), false, None).unwrap()), [(MenuEntry::Talk, false), (MenuEntry::Hire, true)]);
        assert_eq!(hire_only(&amend(&kashya, None, false, None).unwrap()), [(MenuEntry::Talk, false), (MenuEntry::Hire, true)]);
        assert_eq!(amend(&view(0x16F, &[MenuEntry::Talk, MenuEntry::Hire]), None, false, None), None, "Tyrael has no hire list");
        assert_eq!(amend(&view(0x9A, &[MenuEntry::Talk, MenuEntry::Trade]), revive_quote(death(0x0D57), 0x9A, true), false, None), None);
        // One Arc per source and inputs.
        let mut rows = NpcRows::default();
        let source = Arc::new(kashya.clone());
        let a = rows.publish(Some(source.clone()), death(0x0D57), None, false, None).unwrap();
        let b = rows.publish(Some(source.clone()), death(0x0D57), None, false, None).unwrap();
        assert!(Arc::ptr_eq(&a, &b) && !Arc::ptr_eq(&a, &source));
        let plain = Arc::new(view(0x9A, &[MenuEntry::Talk, MenuEntry::Trade]));
        assert!(Arc::ptr_eq(&rows.publish(Some(plain.clone()), None, None, false, None).unwrap(), &plain));
        assert_eq!(rows.publish(None, death(0x0D57), None, false, None), None);
        // While the hire list is open the menu is hidden.
        rows.hide = true;
        assert_eq!(rows.publish(Some(source.clone()), death(0x0D57), None, false, None), None);
        // town: the pending reward rows at their source index, available; another class ignores the service.
        let imbue = d2_gs::npc_menu::ITEM_SERVICES[0];
        let charsi = view(0x9A, &[MenuEntry::Talk, MenuEntry::TradeRepair]);
        let got = amend(&charsi, None, false, Some(imbue)).expect("imbue row");
        assert_eq!(got.rows.iter().map(|r| (r.entry, r.string_id, r.available)).collect::<Vec<_>>(),
            [(MenuEntry::Talk, 0x0D35, false), (MenuEntry::TradeRepair, 0x0D06, false), (MenuEntry::Imbue, 0x0FB1, true)]);
        let anya = view(512, &[MenuEntry::Talk, MenuEntry::Trade, MenuEntry::Gamble]);
        let got = amend(&anya, None, false, Some(d2_gs::npc_menu::ITEM_SERVICES[2])).expect("personalize row");
        assert_eq!(got.rows.iter().map(|r| r.entry).collect::<Vec<_>>(), [MenuEntry::Talk, MenuEntry::Trade, MenuEntry::Gamble, MenuEntry::Personalize]);
        let larzuk = view(511, &[MenuEntry::Talk, MenuEntry::TradeRepair]);
        let got = amend(&larzuk, None, false, Some(d2_gs::npc_menu::ITEM_SERVICES[1])).expect("sockets row");
        assert_eq!(got.rows.last().map(|r| (r.entry, r.string_id)), Some((MenuEntry::AddSockets, 0x58DC)));
        assert_eq!(amend(&view(0x9A, &[MenuEntry::Talk, MenuEntry::Trade]), None, false, Some(d2_gs::npc_menu::ITEM_SERVICES[1])), None);
        let mut rows = NpcRows::default();
        let source = Arc::new(charsi);
        let plain = rows.publish(Some(source.clone()), None, None, false, None).unwrap();
        let served = rows.publish(Some(source.clone()), None, None, false, Some(imbue)).unwrap();
        assert!(Arc::ptr_eq(&plain, &source) && served.rows.len() == 3, "the reward flag is part of the cache key");
        assert_eq!(command_of(MenuEntry::IdentifyItems), None, "the ordinary row binds the accepted menu");
        assert_eq!(command_of(MenuEntry::ResurrectMerc), None, "the quoted row uses the current accepted actor");
        assert_eq!(command_of(MenuEntry::Hire), Some(super::super::commands::WireCommand::OpenHireList));
    }

    #[test]
    fn kashya_and_qualkehk_insert_hire_row_when_offers_arrive() {
        let death = Some(HirelingDeath { name_string: 0x0D57, revive_cost: 5000 });
        for class in [0x96u16, 0x203u16] {
            let npc = view(class, &[MenuEntry::Talk]);
            assert_eq!(amend_with_hire_offers(&npc, None, false, None, false, true), None, "no offers yet -> no Hire row");
            let got = amend_with_hire_offers(&npc, None, false, None, true, true).expect("Hire row inserted");
            assert_eq!(
                got.rows.iter().map(|r| (r.entry, r.available)).collect::<Vec<_>>(),
                [(MenuEntry::Talk, false), (MenuEntry::Hire, true)]
            );
            let with_dead = amend_with_hire_offers(&npc, revive_quote(death, class, true), false, None, true, true).expect("Resurrect + Hire");
            assert_eq!(
                with_dead.rows.iter().map(|r| r.entry).collect::<Vec<_>>(),
                [MenuEntry::Talk, MenuEntry::ResurrectMerc, MenuEntry::Hire]
            );
        }
        // Non-hire NPC ignores has_hire_offers.
        assert_eq!(amend_with_hire_offers(&view(0x9A, &[MenuEntry::Talk]), None, false, None, true, true), None);
    }

    #[test]
    fn cain_identify_row_hides_when_no_unidentified_items() {
        let cain = view(0x109, &[MenuEntry::Talk, MenuEntry::IdentifyItems]);
        let shown = amend_with_hire_offers(&cain, None, false, None, false, true).expect("shown when unid present");
        assert_eq!(
            shown.rows.iter().map(|r| (r.entry, r.available)).collect::<Vec<_>>(),
            [(MenuEntry::Talk, false), (MenuEntry::IdentifyItems, true)]
        );
        let hidden = amend_with_hire_offers(&cain, None, false, None, false, false).expect("removed when 0 unid");
        assert_eq!(
            hidden.rows.iter().map(|r| r.entry).collect::<Vec<_>>(),
            [MenuEntry::Talk]
        );
    }

    #[test]
    fn source_hire_row_follows_the_classic_quest_table() {
        use d2_gs::quest_record::QuestRecord;
        let mut bytes = vec![0u8; d2_gs::quest_record::QUEST_RECORD_BYTES];
        let fresh = QuestRecord::from_bytes(&bytes).unwrap();
        // Kashya: no Hire on a fresh level 1 record, Hire at level 8 or with Sisters' Burial Grounds (2, flag 0).
        assert_eq!(source_hire_row(0x96, Some(&fresh), Some(1)), Some(false));
        assert_eq!(source_hire_row(0x96, Some(&fresh), Some(8)), Some(true));
        assert_eq!(source_hire_row(0x96, None, Some(8)), Some(true));
        assert_eq!(source_hire_row(0x96, None, Some(3)), None, "no record: the caller's 0x4E fallback");
        bytes[4] = 1;
        let burial = QuestRecord::from_bytes(&bytes).unwrap();
        assert_eq!(source_hire_row(0x96, Some(&burial), Some(1)), Some(true));
        // Qual-Kehk: Rescue on Mount Arreat (36, flag 0) only.
        assert_eq!(source_hire_row(0x203, Some(&burial), Some(90)), Some(false));
        bytes[72] = 1;
        assert_eq!(source_hire_row(0x203, Some(&QuestRecord::from_bytes(&bytes).unwrap()), Some(1)), Some(true));
        // Greiz / Asheara list Hire statically; other NPCs never insert it.
        assert_eq!(source_hire_row(0xC6, None, None), Some(false));
        assert_eq!(source_hire_row(0x94, None, None), Some(false));
    }

    fn record(flags: &[(u8, u8)]) -> d2_gs::quest_record::QuestRecord {
        let mut bytes = vec![0u8; d2_gs::quest_record::QUEST_RECORD_BYTES];
        for &(quest, flag) in flags {
            let i = usize::from(quest) * 2;
            let word = u16::from_le_bytes([bytes[i], bytes[i + 1]]) | (1 << flag);
            bytes[i..i + 2].copy_from_slice(&word.to_le_bytes());
        }
        d2_gs::quest_record::QuestRecord::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn travel_rows_follow_the_classic_table_and_levels() {
        // The quest-gated rows are not in the static table; the static ones are.
        for (class, entry, _, quest) in TRAVEL_ROWS {
            let listed = d2_gs::npc_menu::menu_of(class).is_some_and(|rows| rows.contains(&entry));
            assert_eq!(listed, quest.is_none(), "class {class} {entry:?}");
        }
        let levels = [(155, MenuEntry::GoEast, 40), (175, MenuEntry::GoWest, 1), (210, MenuEntry::SailEast, 75),
            (264, MenuEntry::SailWest, 40), (367, MenuEntry::TravelToHarrogath, 109)];
        for (class, entry, level) in levels {
            assert_eq!(travel_level(class, entry), Some(level), "class {class} {entry:?}");
        }
        assert_eq!(travel_level(155, MenuEntry::GoWest), None);
        assert_eq!(travel_level(0x9A, MenuEntry::GoEast), None);
        // Warriv (Act I) after Sisters to the Slaughter, Meshif (Act II) after The Seven Tombs, Tyrael (Act IV) after
        // Terror's End in an expansion game.
        let fresh = record(&[]);
        assert_eq!(town_rows(155, Some(&fresh), true, 0, 0).travel, None);
        assert_eq!(town_rows(155, None, true, 0, 0), TownRows::default());
        assert_eq!(town_rows(155, Some(&record(&[(6, 0)])), false, 0, 0).travel, Some(MenuEntry::GoEast));
        assert_eq!(town_rows(155, Some(&record(&[(6, 1)])), false, 0, 0).travel, None, "reward pending is not completed");
        assert_eq!(town_rows(210, Some(&record(&[(14, 0)])), false, 0, 0).travel, Some(MenuEntry::SailEast));
        assert_eq!(town_rows(210, Some(&record(&[(6, 0)])), false, 0, 0).travel, None);
        let diablo = record(&[(26, 0)]);
        assert_eq!(town_rows(367, None, true, 0, 0).travel, None);
        for flags in [[(28, 0)], [(26, 1)], [(26, 13)]] {
            assert_eq!(town_rows(367, Some(&record(&flags)), true, 0, 0).travel, None, "{flags:?}");
        }
        let returning = record(&[(26, 0), (28, 0)]);
        for confirmed in [&diablo, &returning] {
            assert_eq!(town_rows(367, Some(confirmed), true, 0, 0).travel, Some(MenuEntry::TravelToHarrogath));
        }
        assert_eq!(town_rows(367, Some(&diablo), false, 0, 0).travel, None, "classic game");
        assert_eq!(town_rows(175, Some(&record(&[(6, 0), (14, 0)])), true, 0, 0).travel, None, "Go West is static");
    }

    #[test]
    fn akara_respec_and_cain_price_follow_the_classic_rules() {
        let akara = |flags: &[(u8, u8)], difficulty| town_rows(AKARA_CLASS, Some(&record(flags)), true, difficulty, 0).respec;
        assert!(!akara(&[], 2), "Den of Evil not completed");
        assert!(!akara(&[(1, 0)], 0), "Normal without the respec reward");
        assert!(akara(&[(1, 0)], 2), "Hell offers it");
        assert!(akara(&[(1, 0), (41, 1)], 0), "the respec reward is waiting");
        assert!(!akara(&[(1, 0), (41, 0)], 2), "the respec was used");
        assert!(!akara(&[(1, 0), (41, 0), (41, 1)], 2));
        assert!(!town_rows(AKARA_CLASS, None, true, 2, 0).respec);
        assert!(!town_rows(0x9A, Some(&record(&[(1, 0), (41, 1)])), true, 2, 0).respec, "only Akara");
        // Cain: 100 gold per unidentified item until The Search for Cain is completed or its reward waits.
        let cain = |flags: &[(u8, u8)], count| town_rows(0x109, Some(&record(flags)), true, 0, count).identify_cost;
        assert_eq!(cain(&[], 3), Some(300));
        assert_eq!(cain(&[], 0), None);
        assert_eq!(cain(&[(4, 0)], 3), None);
        assert_eq!(cain(&[(4, 1)], 3), None);
        assert_eq!(town_rows(0x109, None, true, 0, 3).identify_cost, None, "no record: the plain row");
        assert_eq!(town_rows(0x9A, Some(&record(&[])), true, 0, 3).identify_cost, None);
    }

    #[test]
    fn town_rows_take_their_classic_slots() {
        let rows = |v: &NpcMenuView| v.rows.iter().map(|r| (r.entry, r.string_id, r.available)).collect::<Vec<_>>();
        let travel = |entry| TownRows { travel: Some(entry), ..TownRows::default() };
        // name, Talk, Go East, (Cancel: the presenter's)
        let warriv = view(155, &[MenuEntry::Talk]);
        let got = amend_town(&warriv, None, false, None, false, true, travel(MenuEntry::GoEast)).expect("go east");
        assert_eq!(rows(&got), [(MenuEntry::Talk, 0x0D35, false), (MenuEntry::GoEast, 0x0D36, true)]);
        assert_eq!(amend_town(&warriv, None, false, None, false, true, TownRows::default()), None);
        // The static Go West / Sail West rows become available.
        let got = amend(&view(175, &[MenuEntry::Talk, MenuEntry::GoWest]), None, false, None).expect("go west");
        assert_eq!(rows(&got), [(MenuEntry::Talk, 0x0D35, false), (MenuEntry::GoWest, 0x0D37, true)]);
        let got = amend(&view(264, &[MenuEntry::Talk, MenuEntry::SailWest]), None, false, None).expect("sail west");
        assert_eq!(rows(&got)[1], (MenuEntry::SailWest, 0x0D39, true));
        let got = amend_town(&view(210, &[MenuEntry::Talk]), None, false, None, false, true, travel(MenuEntry::SailEast)).unwrap();
        assert_eq!(rows(&got)[1], (MenuEntry::SailEast, 0x0D38, true));
        // Tyrael: Talk, Travel to Harrogath, Resurrect (appended: Tyrael has no Hire).
        let death = Some(HirelingDeath { name_string: 0x0D57, revive_cost: 750 });
        let tyrael = view(367, &[MenuEntry::Talk]);
        let got = amend_town(&tyrael, revive_quote(death, 367, true), false, None, false, true, travel(MenuEntry::TravelToHarrogath)).unwrap();
        assert_eq!(got.rows.iter().map(|r| r.entry).collect::<Vec<_>>(),
            [MenuEntry::Talk, MenuEntry::TravelToHarrogath, MenuEntry::ResurrectMerc]);
        // A travel row of another NPC is never inserted.
        assert_eq!(amend_town(&view(0x9A, &[MenuEntry::Talk]), None, false, None, false, true, travel(MenuEntry::GoEast)), None);
        // Akara: Talk, Trade, Reset Stat/Skill Points.
        let akara = view(AKARA_CLASS, &[MenuEntry::Talk, MenuEntry::Trade]);
        let respec = TownRows { respec: true, ..TownRows::default() };
        let got = amend_town(&akara, None, false, None, false, true, respec).expect("respec");
        assert_eq!((got.respec_at, got.rows.len()), (Some(2), 2));
        assert_eq!(amend_town(&view(0x9A, &[MenuEntry::Talk]), None, false, None, false, true, respec), None, "only Akara");
        // Cain's price follows his Identify Items row.
        let cain = view(0x109, &[MenuEntry::Talk, MenuEntry::IdentifyItems]);
        let priced = TownRows { identify_cost: Some(300), ..TownRows::default() };
        assert_eq!(amend_town(&cain, None, false, None, false, true, priced).unwrap().identify_cost, Some(300));
        assert_eq!(amend_town(&cain, None, false, None, false, false, priced).unwrap().identify_cost, None, "no row, no price");
        // The town rows are part of the cache key.
        let mut published = NpcRows::default();
        let source = Arc::new(warriv);
        let plain = published.publish_town(Some(source.clone()), None, None, false, None, false, true, TownRows::default()).unwrap();
        let east = published.publish_town(Some(source.clone()), None, None, false, None, false, true, travel(MenuEntry::GoEast)).unwrap();
        assert!(Arc::ptr_eq(&plain, &source) && east.rows.len() == 2);
    }

    #[test]
    fn travel_and_respec_send_client_38_action_0_after_the_close() {
        let hex = |m: d2_gs::d2gs_messages::ClientMessage| m.encode().iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(NpcAfterClose::travel(0x22, 40).message()), ["38", "00000000", "22000000", "28000000"].concat());
        assert_eq!(hex(NpcAfterClose::travel(0x1234, 109).message()), ["38", "00000000", "34120000", "6d000000"].concat());
        assert_eq!(hex(NpcAfterClose::travel(7, 1).message()), ["38", "00000000", "07000000", "01000000"].concat());
        assert_eq!(hex(NpcAfterClose::respec(0x22).message()), ["38", "00000000", "22000000", "00000000"].concat());
    }

    /// Check travel rows published in `NpcRows::last` for the supplied quest record.
    #[test]
    fn quest_travel_rows_follow_the_classic_quest_table() {
        let drawn = |rows: &NpcRows| rows.last().map(|v| v.rows.iter().filter(|r| r.available).map(|r| r.entry).collect::<Vec<_>>());
        let open = |class| Arc::new(view(class, &[MenuEntry::Talk, MenuEntry::Trade]));
        let fresh = record(&[]);
        let andariel = record(&[(6, 0), (6, 12)]); // 0x1001: completed, as a finished Sisters to the Slaughter reads
        let mut rows = NpcRows::default();
        assert!(rows.last().is_none());

        // Warriv (Act I): Go East only after Andariel, at slot 1.
        let warriv = open(155);
        let before = rows.publish_town(Some(warriv.clone()), None, None, false, None, false, true,
            town_rows(155, Some(&fresh), false, 0, 0)).unwrap();
        assert!(Arc::ptr_eq(&before, &warriv), "no row before the quest: the source view itself");
        assert_eq!(drawn(&rows), Some(vec![MenuEntry::Trade]));
        let town = town_rows(155, Some(&andariel), false, 0, 0);
        let east = rows.publish_town(Some(warriv.clone()), None, None, false, None, false, true, town).unwrap();
        assert_eq!(east.rows[1].entry, MenuEntry::GoEast);
        assert_eq!(drawn(&rows), Some(vec![MenuEntry::GoEast, MenuEntry::Trade]));
        let again = rows.publish_town(Some(warriv.clone()), None, None, false, None, false, true, town).unwrap();
        assert!(Arc::ptr_eq(&east, &again), "one Arc per source view and town rows");
        assert!(Arc::ptr_eq(rows.last().unwrap(), &east));
        assert_eq!(town_rows(155, None, false, 0, 0).travel, None, "no record: no row");

        // Meshif (Act II) reads quest 14 flag 0; flag 1 alone (reward waiting) adds nothing.
        assert_eq!(town_rows(210, Some(&andariel), false, 0, 0).travel, None, "Meshif reads quest 14, not 6");
        assert_eq!(town_rows(210, Some(&record(&[(14, 1)])), false, 0, 0).travel, None);
        rows.publish_town(Some(open(210)), None, None, false, None, false, true, town_rows(210, Some(&record(&[(14, 0)])), false, 0, 0));
        assert_eq!(drawn(&rows), Some(vec![MenuEntry::SailEast, MenuEntry::Trade]));

        // Tyrael (Act IV): Travel to Harrogath only in an expansion game.
        let diablo = record(&[(26, 0)]);
        rows.publish_town(Some(open(367)), None, None, false, None, false, true, town_rows(367, Some(&diablo), false, 0, 0));
        assert_eq!(drawn(&rows), Some(vec![MenuEntry::Trade]), "classic game: no Harrogath row");
        let tyrael = open(367);
        rows.publish_town(Some(tyrael.clone()), None, None, false, None, false, true, town_rows(367, Some(&diablo), true, 0, 0));
        assert_eq!(drawn(&rows), Some(vec![MenuEntry::TravelToHarrogath, MenuEntry::Trade]));
        let access_only = record(&[(28, 0)]);
        rows.publish_town(Some(tyrael), None, None, false, None, false, true, town_rows(367, Some(&access_only), true, 0, 0));
        assert_eq!(drawn(&rows), Some(vec![MenuEntry::Trade]), "a changed record retracts the row on the same menu");
        assert_eq!(town_rows(AKARA_CLASS, Some(&andariel), true, 0, 0).travel, None, "Akara has no travel row");

        // The static Go West (Warriv, Act II) and Sail West (Meshif, Act III) rows are drawn available.
        rows.publish_town(Some(Arc::new(view(175, &[MenuEntry::Talk, MenuEntry::GoWest]))), None, None, false, None, false, true, TownRows::default());
        assert_eq!(drawn(&rows), Some(vec![MenuEntry::GoWest]));
        rows.publish_town(Some(Arc::new(view(264, &[MenuEntry::Talk, MenuEntry::SailWest]))), None, None, false, None, false, true, TownRows::default());
        assert_eq!(drawn(&rows), Some(vec![MenuEntry::SailWest]));

        // The hire list hides the menu; a closed menu publishes nothing.
        rows.hide = true;
        assert!(rows.last().is_none());
        rows.hide = false;
        assert_eq!(rows.publish_town(None, None, None, false, None, false, true, TownRows::default()), None);
        assert!(rows.last().is_none());
        assert_eq!(TRAVEL_ROWS.len(), 5);
    }

    #[test]
    fn revive_text_formats_ordinary_and_jarulf_quotes() {
        let strings = super::super::strings::table(&[
            (22696, "hireresurrect2", "Resurrect %s: %d"),
            (0x0D63, "merc20", "Gwinni"),
            (0x0421, "merca239", "Jarulf"),
        ]);
        assert_eq!(
            revive_text(HirelingDeath { name_string: 0x0D63, revive_cost: 480 }, &strings).as_deref(),
            Some("Resurrect Gwinni: 480"),
        );
        assert_eq!(
            revive_text(HirelingDeath { name_string: 0x0421, revive_cost: 50_000 }, &strings).as_deref(),
            Some("Resurrect Jarulf: 50000"),
        );
        assert_eq!(
            revive_text(HirelingDeath { name_string: 0xFFFF, revive_cost: 0 }, &strings),
            None,
        );
    }

    #[test]
    fn consumed_item_service_rewards_are_suppressed_and_acts_i_to_v_rows_align() {
        use d2_gs::npc_menu::{ITEM_SERVICES, menu_of};
        let static_view = |class: u16| {
            let entries = menu_of(class).unwrap_or_else(|| panic!("static menu for class {class}"));
            view(class, entries)
        };
        let entries_of = |v: &NpcMenuView| v.rows.iter().map(|r| r.entry).collect::<Vec<_>>();

        // 1. Consumed Charsi Imbue (q3), Larzuk Add Sockets (q35), and Anya Personalize (q38) stay disabled
        //    once flag 0 (COMPLETED) is set, even if stale flag 1 lingers alongside it.
        for service in ITEM_SERVICES {
            let pending_rec = record(&[(service.quest, REWARD_AWAITS)]);
            let completed_rec = record(&[(service.quest, COMPLETED)]);
            let stale_both = record(&[(service.quest, COMPLETED), (service.quest, REWARD_AWAITS)]);
            assert_eq!(pending_item_service(service.class, Some(&pending_rec)), Some(service));
            assert_eq!(pending_item_service(service.class, Some(&completed_rec)), None);
            assert_eq!(pending_item_service(service.class, Some(&stale_both)), None, "completed beats stale flag 1");

            let base = static_view(service.class);
            let pending_town = town_rows(service.class, Some(&pending_rec), true, 0, 0);
            assert!(!pending_town.service_completed);
            let shown = amend_town(&base, None, false, Some(service), false, false, pending_town).expect("pending row inserted");
            assert_eq!(shown.rows[service.index].entry, service.entry);
            assert!(shown.rows[service.index].available);

            let done_town = town_rows(service.class, Some(&stale_both), true, 0, 0);
            assert!(done_town.service_completed);
            let suppressed = amend_town(&base, None, false, Some(service), false, false, done_town);
            assert_eq!(suppressed, None, "completed service must not insert reward row");
        }

        // 2. Act I–V NPC row visibility matrix:
        // Act I: Akara (148) Talk + Trade + Respec; Warriv (155) Talk + GoEast; Charsi (154) Talk + TradeRepair + Imbue;
        //        Gheed (147) Talk + Trade + Gamble; Kashya (150) Talk + Resurrect + Hire; Cain (244) Talk + Identify.
        let akara_rec = record(&[(QUEST_DEN, COMPLETED), (QUEST_RESPEC, REWARD_AWAITS)]);
        let akara_open = amend_town(&static_view(148), None, false, None, false, false, town_rows(148, Some(&akara_rec), true, 0, 0)).unwrap();
        assert_eq!((entries_of(&akara_open), akara_open.respec_at), (vec![MenuEntry::Talk, MenuEntry::Trade], Some(2)));
        let warriv_a1 = amend_town(&static_view(155), None, false, None, false, false, town_rows(155, Some(&record(&[(QUEST_ANDARIEL, COMPLETED)])), true, 0, 0)).unwrap();
        assert_eq!(entries_of(&warriv_a1), [MenuEntry::Talk, MenuEntry::GoEast]);
        assert_eq!(entries_of(&static_view(147)), [MenuEntry::Talk, MenuEntry::Trade, MenuEntry::Gamble]);

        // Act II: Warriv (175) Talk + GoWest; Meshif (210) Talk + SailEast; Greiz (198) Talk + Hire;
        //         Fara (178) Talk + TradeRepair; Elzix (199) Talk + Trade + Gamble; Cain (245) Talk + Identify.
        let warriv_a2 = amend_town(&static_view(175), None, false, None, false, false, TownRows::default()).unwrap();
        assert_eq!(entries_of(&warriv_a2), [MenuEntry::Talk, MenuEntry::GoWest]);
        assert!(warriv_a2.rows[1].available);
        let meshif_a2 = amend_town(&static_view(210), None, false, None, false, false, town_rows(210, Some(&record(&[(QUEST_TOMBS, COMPLETED)])), true, 0, 0)).unwrap();
        assert_eq!(entries_of(&meshif_a2), [MenuEntry::Talk, MenuEntry::SailEast]);
        assert_eq!(entries_of(&static_view(198)), [MenuEntry::Talk, MenuEntry::Hire]);
        assert_eq!(entries_of(&static_view(178)), [MenuEntry::Talk, MenuEntry::TradeRepair]);
        assert_eq!(entries_of(&static_view(199)), [MenuEntry::Talk, MenuEntry::Trade, MenuEntry::Gamble]);

        // Act III: Meshif (264) Talk + SailWest; Asheara (252) Talk + Resurrect + Hire + Trade;
        //          Hratli (253) Talk + TradeRepair; Alkor (254) Talk + Trade + Gamble; Ormus (255) Talk + Trade.
        let meshif_a3 = amend_town(&static_view(264), None, false, None, false, false, TownRows::default()).unwrap();
        assert_eq!(entries_of(&meshif_a3), [MenuEntry::Talk, MenuEntry::SailWest]);
        let dead = Some(HirelingDeath { name_string: 0x0D63, revive_cost: 2500 });
        let asheara = amend_town(&static_view(252), revive_quote(dead, 252, true), false, None, true, false, TownRows::default()).unwrap();
        assert_eq!(entries_of(&asheara), [MenuEntry::Talk, MenuEntry::ResurrectMerc, MenuEntry::Hire, MenuEntry::Trade]);
        assert_eq!(entries_of(&static_view(253)), [MenuEntry::Talk, MenuEntry::TradeRepair]);
        assert_eq!(entries_of(&static_view(254)), [MenuEntry::Talk, MenuEntry::Trade, MenuEntry::Gamble]);
        assert_eq!(entries_of(&static_view(255)), [MenuEntry::Talk, MenuEntry::Trade]);

        // Act IV: Tyrael (367) Talk + TravelToHarrogath + Resurrect; Halbu (257) TradeRepair only;
        //         Jamella (405) Trade + Gamble; Cain (265) Talk + Identify.
        let tyrael = amend_town(
            &static_view(367),
            revive_quote(dead, 367, true),
            false,
            None,
            false,
            false,
            town_rows(367, Some(&record(&[(QUEST_TERRORS_END, COMPLETED)])), true, 0, 0),
        )
        .unwrap();
        assert_eq!(entries_of(&tyrael), [MenuEntry::Talk, MenuEntry::TravelToHarrogath, MenuEntry::ResurrectMerc]);
        assert_eq!(entries_of(&static_view(257)), [MenuEntry::TradeRepair]);
        assert_eq!(entries_of(&static_view(405)), [MenuEntry::Trade, MenuEntry::Gamble]);

        // Act V: Larzuk (511) Talk + TradeRepair + AddSockets; Anya (512) Talk + Trade + Gamble + Personalize;
        //        Qual-Kehk (515) Talk + Resurrect + Hire; Malah (513) Talk + Trade; Nihlathak (514) Talk + Gamble;
        //        Cain (520) Talk + Identify (hidden when 0 unidentified).
        let qualkehk = amend_town(&static_view(515), revive_quote(dead, 515, true), false, None, true, false, TownRows::default()).unwrap();
        assert_eq!(entries_of(&qualkehk), [MenuEntry::Talk, MenuEntry::ResurrectMerc, MenuEntry::Hire]);
        assert_eq!(entries_of(&static_view(513)), [MenuEntry::Talk, MenuEntry::Trade]);
        assert_eq!(entries_of(&static_view(514)), [MenuEntry::Talk, MenuEntry::Gamble]);
        for cain_class in [244u16, 245, 246, 265, 520] {
            assert!(offers_identify(cain_class), "Cain class {cain_class} offers Identify");
            let cain_unid = amend_town(&static_view(cain_class), None, false, None, false, true, town_rows(cain_class, Some(&record(&[])), true, 0, 2)).unwrap();
            assert_eq!((entries_of(&cain_unid), cain_unid.identify_cost), (vec![MenuEntry::Talk, MenuEntry::IdentifyItems], Some(200)));
            let cain_free = amend_town(&static_view(cain_class), None, false, None, false, true, town_rows(cain_class, Some(&record(&[(QUEST_CAIN, COMPLETED)])), true, 0, 2)).unwrap();
            assert_eq!((entries_of(&cain_free), cain_free.identify_cost), (vec![MenuEntry::Talk, MenuEntry::IdentifyItems], None));
            let cain_done = amend_town(&static_view(cain_class), None, false, None, false, false, town_rows(cain_class, Some(&record(&[(QUEST_CAIN, COMPLETED)])), true, 0, 0)).unwrap();
            assert_eq!(entries_of(&cain_done), [MenuEntry::Talk], "Identify row hides immediately when 0 unid");
        }
    }

    #[test]
    fn cain_unidentified_count_tracks_inventory_and_carried_cube_only() {
        use d2_items::items::{BodyLoc, InvPage, ItemAction, ItemBase, ItemBits, ItemCode, ItemFlags, ItemLocation, ItemMode, ItemPacket, ItemStop};
        let mut items = crate::live_items::LiveItems::new(None);
        items.set_player(1);
        let add = |items: &mut crate::live_items::LiveItems, id: u32, code: &[u8; 4], page: InvPage, x: u8, flags: u32| {
            let bits = ItemBits {
                flags: Some(ItemFlags(flags)),
                format: Some(101),
                mode: Some(ItemMode::Stored),
                location: Some(ItemLocation::Stored { body_loc: BodyLoc::None, x, y: 0, page: Some(page) }),
                base: Some(ItemBase::Code(ItemCode(*code))),
                stop: Some(ItemStop::Tables),
                ..ItemBits::default()
            };
            items.apply(&ItemPacket { opcode: 0x9c, action: ItemAction::PutInContainer, length: 0, component: 0, item_id: id, owner: None, item: bits });
        };
        const UNID: u32 = ItemFlags::ITEM;
        const ID: u32 = ItemFlags::ITEM | ItemFlags::IDENTIFIED;

        // Unidentified item in Stash is ignored; unidentified item in Cube when Cube is in Stash is ignored.
        add(&mut items, 1, b"rin ", InvPage::Stash, 0, UNID);
        add(&mut items, 2, b"box ", InvPage::Stash, 2, ID);
        add(&mut items, 3, b"amu ", InvPage::Cube, 0, UNID);
        assert_eq!(unidentified_for_cain(&items), 0);
        assert!(!has_unidentified_for_cain(&items));

        // Moving Cube to Inventory Bag makes the unidentified item inside Cube count for Cain.
        items.remove(2);
        add(&mut items, 2, b"box ", InvPage::Inventory, 0, ID);
        assert_eq!(unidentified_for_cain(&items), 1);
        assert!(has_unidentified_for_cain(&items));

        // Adding one unidentified + one identified item in Inventory Bag counts only the unidentified one.
        add(&mut items, 4, b"axe ", InvPage::Inventory, 3, UNID);
        add(&mut items, 5, b"cap ", InvPage::Inventory, 5, ID);
        assert_eq!(unidentified_for_cain(&items), 2);

        // Once server confirms items identified, Cain count drops to 0 immediately.
        add(&mut items, 3, b"amu ", InvPage::Cube, 0, ID);
        add(&mut items, 4, b"axe ", InvPage::Inventory, 3, ID);
        assert_eq!(unidentified_for_cain(&items), 0);
        assert!(!has_unidentified_for_cain(&items));
    }
}
