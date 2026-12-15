//! clientwire 0x44: the Horadric Orifice item slot (server 0x58, client 0x44 `WireCommand::Orifice`).
//!
//! Retail parity is tentative. A neutral orifice and a free player carrying the Horadric Staff
//! (`hst`) allow the server to start the interaction with 0x58 (object id, action 0).
//! A missing staff triggers sound 19. A busy player receives nothing.
//!
//! Action 0 opens an empty slot and resets the click timer. Opening again cancels with 0x44
//! state 2. After more than 400 ms an identified staff can toggle between hand and slot locally.
//! Other items give an error cue. OK (0xD49) shows waiting text 0xD19 and sends 0x44
//! (player, object, item, 3). Close (0x102F) or Esc restores the item and sends (player, object, 0, 2).
//!
//! The server checks size, act and distance (50). Cancellation resets the interaction (0x58 action 1).
//! A valid staff is consumed and opens the tomb (action 5, byte 6 set). Action 5 clears the cursor,
//! plays a drop or error cue according to byte 6 and closes. Action 4 returns to the placed state.
//! Actions 1, 6 and 7 also close the slot.
//!
//! - [`ItemSlot`] keeps the dialog: the object, the classic display state (1 empty, 2 item placed, 3 waiting) and the
//!   placed item; [`ItemSlotView`] is `WireView::item_slot` for the window (`presentation::imbue`).
//! - The window's clicks come back as local commands (`WireCommand::SlotClick`, `SlotAccept`, `SlotCancel`), which
//!   [`Wire::item_slot_command`] turns into the 0x44 (`WireCommand::Orifice`).
//! - NPC rewards cover Charsi's imbue (0xFB1), Larzuk's sockets and Anya's personalization.
//!   Selecting a reward hides the menu without sending 0x30. Require an identified cursor item
//!   accepted by [`service_accepts`]. Tab 0 sends 0x38 (action 0, NPC, item) and waits.
//!   Tab 1, Esc and 0x58 actions 6 and 7 end the interaction with 0x30 via [`ItemSlot::take_npc_close`].
//!   The server validates the cursor item and pending reward. Success replaces the item (action 6).
//!   Refusal can drop the cursor item (action 7).
//! - Sounds: the result's drop / error cue and the click cues are published as [`SlotCue`]s; playing them is the
//!   sound owner's (not wired here).

use d2_gs::d2gs_messages::s2c::UnitActionResult;
use d2_items::items::{ItemFlags, ItemQuality};
use d2_gs::npc_menu::MenuEntry;

use super::commands::WireCommand;
use crate::live_items::{InstanceTail, LiveItem, LiveItems};

/// The code the object mode accepts (`0x20747368`, "hst ").
pub const STAFF_CODE: &str = "hst";
/// Minimum delay between accepted clicks.
pub const CLICK_MS: u64 = 400;

/// Slot display state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SlotState {
    #[default]
    Closed,
    /// 1: open, the slot empty.
    Empty,
    /// 2: the cursor item shown in the slot (it stays the server's cursor item).
    Placed,
    /// 3: the 0x44 state 3 is out; the waiting text shows.
    Waiting,
}

/// A cue for the sound owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotCue {
    /// The item went into the slot (the item's own sound).
    ItemIn { item: u32 },
    /// Return the item to the hand.
    ItemOut,
    /// Reject the item or report a failed result.
    Error,
    /// Accept the placed item.
    Select,
    /// Confirm a successful result.
    Drop,
}

/// The NPC mode's owner: the interacted NPC and the reward row that opened the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NpcService {
    pub npc: u32,
    pub entry: MenuEntry,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemSlotView {
    /// The object of the open dialog (0x58 unit id); None in the NPC mode.
    pub object: Option<u32>,
    /// The NPC mode (Imbue / Add Sockets / Personalize); None in the object mode.
    pub service: Option<NpcService>,
    pub state: SlotState,
    /// Item displayed in the slot.
    pub item: Option<u32>,
    /// Cues since the last publish, oldest first, with a running count so a consumer can take each once.
    pub cues: Vec<(u64, SlotCue)>,
}

#[derive(Clone, Debug, Default)]
pub struct ItemSlot {
    pub view: ItemSlotView,
    /// Time of opening or the last accepted click.
    last_click_ms: Option<u64>,
    cue_count: u64,
    /// An NPC interaction the window ended (0x30 owed by the host; [`Self::take_npc_close`]).
    npc_close: Option<u32>,
    /// The game is an expansion game (the imbue check's throwable rule).
    pub expansion: bool,
    /// The item birth (`LiveItem::spawn`) of the placed item: a reused GUID is another item.
    placed_spawn: Option<u32>,
}

/// An identified Horadric Staff (the object mode's only accepted item).
fn is_staff(item: &LiveItem) -> bool {
    item.flags.is_some_and(|f| f.identified()) && item.code.as_ref().is_some_and(|c| c.as_str().trim().eq_ignore_ascii_case(STAFF_CODE))
}

impl ItemSlot {
    fn cue(&mut self, cue: SlotCue) {
        self.cue_count += 1;
        self.view.cues.push((self.cue_count, cue));
        if self.view.cues.len() > 16 {
            self.view.cues.remove(0);
        }
    }

    fn close(&mut self) {
        if let Some(service) = self.view.service.take() {
            self.npc_close = Some(service.npc);
        }
        self.view.object = None;
        self.view.state = SlotState::Closed;
        self.view.item = None;
        self.placed_spawn = None;
    }

    /// Cursor custody for both the Horadric Orifice and NPC item-service modes: a placed item stays placed only while
    /// it is the same local cursor item birth and still accepted by the open dialog. Otherwise the placement clears to
    /// the empty slot, so no submit can name an item the player no longer holds. The waiting phase keeps its item until
    /// the server's 0x58 answers it. Returns whether the view changed.
    pub fn sync_custody(&mut self, items: &LiveItems) -> bool {
        if self.view.state != SlotState::Placed {
            return false;
        }
        let held = items.cursor().is_some_and(|c| {
            Some(c.id) == self.view.item
                && self.placed_spawn == Some(c.spawn)
                && match self.view.service {
                    None => is_staff(c),
                    Some(service) => service_accepts(service.entry, c, items.entry(c), self.expansion).is_ok(),
                }
        });
        if held {
            return false;
        }
        self.view.state = SlotState::Empty;
        self.view.item = None;
        self.placed_spawn = None;
        true
    }

    /// Open the NPC reward slot unless another dialog is already open.
    pub fn open_npc(&mut self, npc: u32, entry: MenuEntry, now_ms: u64) -> bool {
        if self.view.state != SlotState::Closed {
            return false;
        }
        self.view = ItemSlotView { object: None, service: Some(NpcService { npc, entry }), state: SlotState::Empty, item: None, cues: std::mem::take(&mut self.view.cues) };
        self.last_click_ms = Some(now_ms);
        self.npc_close = None;
        true
    }

    /// The NPC interaction the window ended (cancel, Esc, 0x58 action 6 / 7): the host writes its 0x30 once.
    pub fn take_npc_close(&mut self) -> Option<u32> {
        self.npc_close.take()
    }

    /// The NPC left or the act changed: the window closes without a message (the interaction is gone).
    pub fn drop_npc(&mut self, npc: Option<u32>) -> bool {
        if self.view.service.is_some_and(|s| npc.is_none_or(|n| n == s.npc)) {
            self.close();
            self.npc_close = None;
            return true;
        }
        false
    }

    fn cancel_command(&self) -> Option<WireCommand> {
        Some(WireCommand::Orifice { object: self.view.object?, item: None, state: 2 })
    }

    /// The 0x58 receiver at `now_ms`; returns (changed, a 0x44 to send).
    pub fn on_unit_action(&mut self, m: &UnitActionResult, now_ms: u64) -> (bool, Option<WireCommand>) {
        match m.action {
            0 => {
                if self.view.state != SlotState::Closed {
                    // Opening the dialog twice cancels it.
                    let cancel = self.cancel_command();
                    self.close();
                    return (true, cancel);
                }
                self.view.object = Some(m.unit_id as u32);
                self.view.state = SlotState::Empty;
                self.view.item = None;
                self.last_click_ms = Some(now_ms);
                (true, None)
            }
            4 => {
                if self.view.state == SlotState::Closed {
                    return (false, None);
                }
                self.view.state = SlotState::Placed;
                (true, None)
            }
            5 => {
                self.cue(if m.success != 0 { SlotCue::Drop } else { SlotCue::Error });
                self.close();
                (true, None)
            }
            // Service results identify the NPC by its full 32-bit GUID.
            // A matching refusal also closes a service outside the Waiting phase.
            6 | 7 if self.view.service.map(|s| s.npc) != Some(m.unit_id as u32) => (false, None),
            6 => {
                let was = self.view.state != SlotState::Closed;
                if was {
                    self.cue(SlotCue::Drop);
                }
                self.close();
                (was, None)
            }
            7 => {
                let was = self.view.state != SlotState::Closed;
                if was {
                    self.cue(SlotCue::Error);
                }
                self.close();
                (was, None)
            }
            1 => {
                let was = self.view.state != SlotState::Closed;
                self.close();
                (was, None)
            }
            a => {
                eprintln!("clientwire: 0x58 action {a} (the classic client halts); ignored");
                (false, None)
            }
        }
    }

    /// Handle a drop box click and report whether the view changed.
    pub fn click(&mut self, items: &LiveItems, now_ms: u64) -> bool {
        if !matches!(self.view.state, SlotState::Empty | SlotState::Placed) {
            return false;
        }
        if self.last_click_ms.is_some_and(|t| now_ms.saturating_sub(t) < CLICK_MS) {
            return false;
        }
        self.last_click_ms = Some(now_ms);
        let Some(item) = items.cursor() else { return false };
        let accepted = match self.view.service {
            None => is_staff(item),
            Some(service) => service_accepts(service.entry, item, items.entry(item), self.expansion).is_ok(),
        };
        if !accepted {
            self.cue(SlotCue::Error);
            return true;
        }
        if self.view.state == SlotState::Empty {
            self.view.state = SlotState::Placed;
            self.view.item = Some(item.id);
            self.placed_spawn = Some(item.spawn);
            self.cue(SlotCue::ItemIn { item: item.id });
        } else {
            self.view.state = SlotState::Empty;
            self.view.item = None;
            self.placed_spawn = None;
            self.cue(SlotCue::ItemOut);
        }
        true
    }

    /// Tab 0 "ok": with an item in the slot the 0x44 state 3.
    pub fn accept(&mut self) -> Option<WireCommand> {
        if self.view.state != SlotState::Placed {
            return None;
        }
        let command = match self.view.service {
            // Submit 0x38 {0, npc, item}.
            Some(service) => WireCommand::ItemService { npc: service.npc, item: self.view.item? },
            None => WireCommand::Orifice { object: self.view.object?, item: Some(self.view.item?), state: 3 },
        };
        self.view.state = SlotState::Waiting;
        self.cue(SlotCue::Select);
        Some(command)
    }

    /// Tab 1 "close", Esc: the 0x44 state 2, and the dialog closes. In the NPC mode no 0x44: the window closes and
    /// the NPC interaction ends ([`Self::take_npc_close`]). Any placed item stays on the server cursor and returns to
    /// the hand visually without loss.
    pub fn cancel(&mut self) -> Option<WireCommand> {
        if self.view.state == SlotState::Closed {
            return None;
        }
        if self.view.state == SlotState::Placed {
            self.cue(SlotCue::ItemOut);
        }
        let command = self.cancel_command();
        self.close();
        command
    }
}

/// Why the NPC mode refuses a cursor item (the classic client plays the error sound; the server answers 0x58 action 7
/// and drops the item for anything this check lets through).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceRefusal {
    NotIdentified,
    Gold,
    NoSell,
    Broken,
    Quest,
    Socketed,
    Quality,
    NotImbueable,
    Throwable,
    Personalized,
    NotNameable,
    NoSockets,
    NotAService,
}

/// Check the drop box item using the installed items.txt row. Missing columns do not cause
/// refusal. The server decides eligibility.
///
/// - Imbue: not gold, not no-sell, items.txt `bitfield1` bit 0, not a throwing type in a classic game, not a quest
///   item (except `leg`), nothing socketed, and low, normal or superior quality.
///   The quality check follows installed string 0x275C. Server parity is unconfirmed.
/// - Add Sockets: not gold, not no-sell, not a quest item (except `leg`), not broken, nothing socketed, and a
///   gemsockets / itemtypes socket limit above 0 at the item's level.
/// - Personalize: not gold, a quiver or a body part, not no-sell, not broken, not personalized, not compact, and
///   items.txt `nameable`.
pub fn service_accepts(entry: MenuEntry, item: &LiveItem, row: Option<&d2r_assets::item_catalog::ItemEntry>, expansion: bool) -> Result<(), ServiceRefusal> {
    use ServiceRefusal as R;
    let flags = item.flags.unwrap_or(ItemFlags(0));
    if !flags.identified() {
        return Err(R::NotIdentified);
    }
    let code = item.code.as_ref().map(|c| c.as_str().trim().to_ascii_lowercase()).unwrap_or_default();
    let type_code = row.map(|r| r.type_code.as_str()).unwrap_or("");
    if code == "gld" || type_code == "gold" {
        return Err(R::Gold);
    }
    if flags.has(ItemFlags::NO_SELL) {
        return Err(R::NoSell);
    }
    let columns = row.map(|r| r.services).unwrap_or_default();
    let quest_item = columns.quest.is_some_and(|q| q != 0) && code != "leg";
    let filled = matches!(item.tail, InstanceTail::Decoded { sockets_filled, .. } if sockets_filled > 0);
    match entry {
        MenuEntry::Imbue => {
            if flags.ear() || flags.compact() || columns.compact_save == Some(true) || columns.bitfield1.is_some_and(|b| b & 1 == 0) {
                return Err(R::NotImbueable);
            }
            if !expansion && columns.throwable == Some(true) {
                return Err(R::Throwable);
            }
            if quest_item {
                return Err(R::Quest);
            }
            if filled || flags.has(ItemFlags::SOCKETED) || flags.has(ItemFlags::RUNEWORD) {
                return Err(R::Socketed);
            }
            if item.quality.is_some_and(|q| !matches!(q, ItemQuality::Inferior | ItemQuality::Normal | ItemQuality::Superior)) {
                return Err(R::Quality);
            }
            Ok(())
        }
        MenuEntry::AddSockets => {
            if quest_item {
                return Err(R::Quest);
            }
            if flags.has(ItemFlags::BROKEN) {
                return Err(R::Broken);
            }
            if filled || flags.has(ItemFlags::SOCKETED) || flags.has(ItemFlags::RUNEWORD) {
                return Err(R::Socketed);
            }
            if flags.ear() || flags.compact() || columns.compact_save == Some(true) {
                return Err(R::NoSockets);
            }
            let level = match item.tail {
                InstanceTail::Decoded { item_level, .. } => Some(item_level),
                _ => None,
            };
            // An unknown item level checks the top level bracket (the limits only grow with the level).
            if let Some(row) = row
                && row.max_sockets(level.unwrap_or(u8::MAX)) == Some(0)
            {
                return Err(R::NoSockets);
            }
            Ok(())
        }
        MenuEntry::Personalize => {
            if flags.ear() || matches!(type_code, "bowq" | "xboq" | "play") {
                return Err(R::NotNameable);
            }
            if flags.has(ItemFlags::BROKEN) {
                return Err(R::Broken);
            }
            if flags.has(ItemFlags::PERSONALIZED) {
                return Err(R::Personalized);
            }
            if quest_item && columns.nameable != Some(true) {
                return Err(R::Quest);
            }
            if flags.compact() || columns.compact_save == Some(true) || columns.nameable == Some(false) {
                return Err(R::NotNameable);
            }
            Ok(())
        }
        _ => Err(R::NotAService),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use d2_items::items::{BodyLoc, ItemAction, ItemBase, ItemBits, ItemCode, ItemFlags, ItemLocation, ItemMode, ItemPacket, ItemStop};

    fn action(unit_id: i32, action: u8, success: u8) -> UnitActionResult {
        UnitActionResult { unit_id, action, success }
    }

    /// Synthetic 0x9C cursor item with `code` and `flags`.
    fn on_cursor(items: &mut LiveItems, id: u32, code: &[u8; 4], flags: u32) {
        let item = ItemBits {
            flags: Some(ItemFlags(flags)),
            format: Some(101),
            mode: Some(ItemMode::OnCursor),
            location: Some(ItemLocation::Stored { body_loc: BodyLoc::None, x: 0, y: 0, page: None }),
            base: Some(ItemBase::Code(ItemCode(*code))),
            stop: Some(ItemStop::Tables),
            ..ItemBits::default()
        };
        items.apply(&ItemPacket { opcode: 0x9c, action: ItemAction::ToCursor, length: 0, component: 0, item_id: id, owner: None, item });
    }

    #[test]
    fn wire_item_slot_takes_only_an_identified_staff() {
        const ID: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        let mut items = LiveItems::new(None);
        items.set_player(1);
        let mut s = ItemSlot::default();
        s.on_unit_action(&action(77, 0, 0), 1000);
        on_cursor(&mut items, 30, b"vip ", ID);
        assert_eq!(items.cursor().map(|c| c.id), Some(30));
        assert!(!s.click(&items, 1200), "within 400 ms of the open");
        assert!(s.click(&items, 1401));
        assert_eq!((s.view.state, s.view.cues.last().map(|c| c.1)), (SlotState::Empty, Some(SlotCue::Error)), "the amulet is refused");
        items.remove(30);
        on_cursor(&mut items, 31, b"hst ", ItemFlags::ITEM);
        assert!(s.click(&items, 1900));
        assert_eq!(s.view.state, SlotState::Empty, "an unidentified staff is refused");
        items.remove(31);
        on_cursor(&mut items, 32, b"hst ", ID);
        assert!(s.click(&items, 2400));
        assert_eq!((s.view.state, s.view.item), (SlotState::Placed, Some(32)));
        assert_eq!(s.view.cues.last().map(|c| c.1), Some(SlotCue::ItemIn { item: 32 }));
        assert!(!s.click(&items, 2500), "the throttle");
        assert!(s.click(&items, 2900));
        assert_eq!((s.view.state, s.view.item, s.view.cues.last().map(|c| c.1)), (SlotState::Empty, None, Some(SlotCue::ItemOut)));
        assert!(s.click(&items, 3300));
        assert_eq!(s.accept(), Some(WireCommand::Orifice { object: 77, item: Some(32), state: 3 }));
        assert!(!s.click(&items, 3800), "no click while waiting");
    }

    /// town: the NPC checks against the INSTALLED items tables, and the installed texts of the window and rows
    /// (skipped without game files). The codes are retail rows: `axe` (hand axe), `jav` (javelin, throwing type),
    /// `aqv` (arrows, a quiver), `rin` (ring, no sockets), `gld` (gold), `leg` (Wirt's Leg, the quest exception),
    /// `bks` (Scroll of Inifuss, a quest item).
    #[test]
    fn town_service_checks_read_the_installed_tables_and_texts() {
        let files = d2r_assets::gamefiles::require();
        let catalog = std::sync::Arc::new(d2r_assets::item_catalog::ItemCatalog::load(files, "enUS"));
        let mut items = LiveItems::new(Some(catalog));
        items.set_player(1);
        const ID: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        let mut next = 100;
        let mut check = |code: &[u8; 4], flags: u32, entry: MenuEntry, expansion: bool| {
            next += 1;
            on_cursor(&mut items, next, code, flags);
            let item = items.cursor().unwrap();
            let got = service_accepts(entry, item, items.entry(item), expansion);
            items.remove(next);
            got
        };
        use ServiceRefusal as R;
        assert_eq!(check(b"axe ", ID, MenuEntry::Imbue, true), Ok(()));
        assert_eq!(check(b"axe ", ID, MenuEntry::AddSockets, true), Ok(()));
        assert_eq!(check(b"axe ", ID, MenuEntry::Personalize, true), Ok(()));
        assert_eq!(check(b"jav ", ID, MenuEntry::Imbue, false), Err(R::Throwable), "classic game: no throwing weapons");
        assert_eq!(check(b"jav ", ID, MenuEntry::Imbue, true), Ok(()), "an expansion item passes the throwable rule");
        assert_eq!(check(b"aqv ", ID, MenuEntry::Personalize, true), Err(R::NotNameable));
        assert_eq!(check(b"hp1 ", ID, MenuEntry::Imbue, true), Err(R::NotImbueable), "bitfield1 bit 0 is clear on potions");
        assert_eq!(check(b"rin ", ID, MenuEntry::Imbue, true), Ok(()), "rings pass bitfield1; their magic quality refuses them");
        assert_eq!(check(b"key ", ID, MenuEntry::Personalize, true), Err(R::NotNameable), "installed `Nameable` 0");
        assert_eq!(check(b"rin ", ID, MenuEntry::AddSockets, true), Err(R::NoSockets));
        assert_eq!(check(b"gld ", ID, MenuEntry::Imbue, true), Err(R::Gold));
        assert_eq!(check(b"bks ", ID, MenuEntry::AddSockets, true), Err(R::Quest));
        assert_eq!(check(b"leg ", ID, MenuEntry::AddSockets, true), Ok(()), "Wirt's Leg is the quest exception");
        assert_eq!(check(b"axe ", ID | ItemFlags::SOCKETED, MenuEntry::Imbue, true), Err(R::Socketed));
        assert_eq!(check(b"axe ", ID | ItemFlags::NO_SELL, MenuEntry::AddSockets, true), Err(R::NoSell));
        assert_eq!(check(b"axe ", ID | ItemFlags::BROKEN, MenuEntry::Personalize, true), Err(R::Broken));
        let strings = crate::wire::strings::ClassicStrings::installed();
        for id in [0x0FB1u16, 0x58DC, 0x58DD, 0x275C, 0x58DE, 0x58DB, 0x0D19] {
            let text = strings.get(id);
            eprintln!("town string {id:#06x} = {text:?}");
            assert!(text.is_some_and(|t| !t.is_empty()), "installed string {id:#06x}");
        }
    }

    #[cfg(d2r_private_overlay)]
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/wire/_hook_item_slot_tests.rs"));

    #[test]
    fn service_results_compare_the_full_high_bit_npc_guid() {
        let npc = 0x8000_0007_u32;
        for code in [6, 7] {
            let mut s = ItemSlot::default();
            assert!(s.open_npc(npc, MenuEntry::Imbue, 1000));
            let before = s.view.clone();
            assert_eq!(s.on_unit_action(&action(7, code, 0), 1001), (false, None));
            assert_eq!(s.view, before);
            assert_eq!(s.take_npc_close(), None);
            assert_eq!(s.on_unit_action(&action(npc as i32, code, 0), 1002), (true, None));
            assert_eq!(s.view.state, SlotState::Closed);
            assert_eq!(s.take_npc_close(), Some(npc));
            assert_eq!(s.take_npc_close(), None);
        }
    }

    #[test]
    fn stale_service_results_preserve_an_object_with_the_same_guid() {
        for code in [6, 7] {
            let mut s = ItemSlot::default();
            assert!(s.open_npc(7, MenuEntry::Imbue, 1000));
            assert_eq!(s.cancel(), None);
            assert_eq!(s.take_npc_close(), Some(7));
            assert_eq!(s.on_unit_action(&action(7, 0, 0), 2000), (true, None));
            s.view.state = SlotState::Placed;
            s.view.item = Some(42);
            let before = s.view.clone();
            assert_eq!(s.on_unit_action(&action(7, code, 0), 2001), (false, None));
            assert_eq!(s.view, before);
            assert_eq!(s.take_npc_close(), None);
            assert_eq!(s.accept(), Some(WireCommand::Orifice { object: 7, item: Some(42), state: 3 }));
            assert_eq!(s.on_unit_action(&action(7, 1, 0), 2002), (true, None));
            assert_eq!(s.view.state, SlotState::Closed);
            assert_eq!(s.take_npc_close(), None);
        }
    }

    /// NET.client-wiring.c2s.44: the placement follows the held staff birth; the waiting phase is the server's.
    #[test]
    fn orifice_placement_follows_the_held_staff_birth() {
        const ID: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        let mut items = LiveItems::new(None);
        items.set_player(1);
        let mut s = ItemSlot::default();
        s.on_unit_action(&action(77, 0, 0), 1000);
        on_cursor(&mut items, 32, b"hst ", ID);
        assert!(s.click(&items, 1401));
        assert!(!s.sync_custody(&items), "the staff is still held");
        assert_eq!((s.view.state, s.view.item), (SlotState::Placed, Some(32)));
        // The same GUID born again (removed and re-sent) is another item.
        items.remove(32);
        on_cursor(&mut items, 32, b"hst ", ID);
        assert!(s.sync_custody(&items));
        assert_eq!((s.view.state, s.view.item), (SlotState::Empty, None));
        assert_eq!(s.accept(), None);
        // A replaced cursor item and an empty cursor clear the placement too.
        assert!(s.click(&items, 1900));
        items.remove(32);
        on_cursor(&mut items, 33, b"hst ", ID);
        assert!(s.sync_custody(&items));
        assert!(s.click(&items, 2400));
        assert_eq!(s.view.item, Some(33));
        items.remove(33);
        assert!(s.sync_custody(&items));
        assert_eq!(s.view.state, SlotState::Empty);
        // Waiting keeps its item until the server's 0x58 answers.
        on_cursor(&mut items, 34, b"hst ", ID);
        assert!(s.click(&items, 2900));
        assert_eq!(s.accept(), Some(WireCommand::Orifice { object: 77, item: Some(34), state: 3 }));
        items.remove(34);
        assert!(!s.sync_custody(&items));
        assert_eq!((s.view.state, s.view.item), (SlotState::Waiting, Some(34)));
        // An action 4 that reaches an empty reopened slot leaves no item-less placement behind.
        assert_eq!(s.on_unit_action(&action(77, 0, 0), 3000), (true, Some(WireCommand::Orifice { object: 77, item: None, state: 2 })));
        assert_eq!(s.on_unit_action(&action(77, 0, 0), 3100), (true, None));
        assert_eq!(s.on_unit_action(&action(77, 4, 0), 3200), (true, None));
        assert!(s.sync_custody(&items));
        assert_eq!((s.view.state, s.view.item), (SlotState::Empty, None));
    }

    /// NET.client-wiring.c2s.44 late replies: 0x58 carries the object GUID and the action, no opening serial. The
    /// stream is ordered, so a result of an earlier opening arrives before the server's next action 0. A same-GUID
    /// result after the client's own cancel finds the slot closed; it changes no later opening and writes no 0x44.
    #[test]
    fn orifice_same_guid_results_after_a_cancel_touch_no_later_opening() {
        const ID: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        let mut items = LiveItems::new(None);
        items.set_player(1);
        let mut s = ItemSlot::default();
        s.on_unit_action(&action(77, 0, 0), 1000);
        on_cursor(&mut items, 32, b"hst ", ID);
        assert!(s.click(&items, 1401));
        assert_eq!(s.accept(), Some(WireCommand::Orifice { object: 77, item: Some(32), state: 3 }));
        // Esc while waiting: the client's cancel goes out and the slot closes.
        assert_eq!(s.cancel(), Some(WireCommand::Orifice { object: 77, item: None, state: 2 }));
        // The server answers the state 3 first (refused: action 4), then the cancel (action 1).
        assert_eq!(s.on_unit_action(&action(77, 4, 0), 1500), (false, None));
        assert_eq!(s.on_unit_action(&action(77, 1, 0), 1510), (false, None));
        assert_eq!(s.view.state, SlotState::Closed);
        // The next opening starts empty and keeps its own placement.
        assert_eq!(s.on_unit_action(&action(77, 0, 0), 2000), (true, None));
        assert_eq!((s.view.state, s.view.item), (SlotState::Empty, None));
        assert!(s.click(&items, 2401));
        assert!(!s.sync_custody(&items));
        assert_eq!(s.accept(), Some(WireCommand::Orifice { object: 77, item: Some(32), state: 3 }));
    }

    #[test]
    fn wire_item_slot_follows_the_classic_dialog() {
        let mut s = ItemSlot::default();
        let items = LiveItems::new(None);
        // A result or an action 4 with no dialog changes nothing.
        assert_eq!(s.on_unit_action(&action(77, 4, 0), 0), (false, None));
        assert_eq!(s.on_unit_action(&action(77, 0, 0), 1000), (true, None));
        assert_eq!((s.view.object, s.view.state), (Some(77), SlotState::Empty));
        // No accept with an empty slot; a click with no cursor item does nothing.
        assert!(s.accept().is_none());
        assert!(!s.click(&items, 1500));
        // A second open closes it with the cancel.
        assert_eq!(s.on_unit_action(&action(77, 0, 0), 2000), (true, Some(WireCommand::Orifice { object: 77, item: None, state: 2 })));
        assert_eq!(s.view.state, SlotState::Closed);
        // Placed by hand: accept sends state 3 and waits; action 4 returns to placed; 5 closes with a cue.
        s.on_unit_action(&action(77, 0, 0), 3000);
        s.view.state = SlotState::Placed;
        s.view.item = Some(9);
        assert_eq!(s.accept(), Some(WireCommand::Orifice { object: 77, item: Some(9), state: 3 }));
        assert_eq!(s.view.state, SlotState::Waiting);
        assert!(s.accept().is_none(), "one accept per placement");
        assert_eq!(s.on_unit_action(&action(77, 4, 0), 3100), (true, None));
        assert_eq!(s.view.state, SlotState::Placed);
        assert!(s.accept().is_some());
        assert_eq!(s.on_unit_action(&action(77, 5, 1), 3200), (true, None));
        assert_eq!(s.view.state, SlotState::Closed);
        assert_eq!(s.view.cues.last().map(|c| c.1), Some(SlotCue::Drop));
        // Cancel: state 2 and closed; no cancel when closed.
        s.on_unit_action(&action(78, 0, 0), 4000);
        assert_eq!(s.cancel(), Some(WireCommand::Orifice { object: 78, item: None, state: 2 }));
        assert!(s.cancel().is_none());
        // The server's close (action 1) after a cancel changes nothing more.
        assert_eq!(s.on_unit_action(&action(78, 1, 0), 4100), (false, None));
        assert_eq!(s.on_unit_action(&action(78, 9, 0), 4200), (false, None));
    }

    /// Tiny authored catalog for deterministic CPU testing of `service_accepts` without game files.
    fn synthetic_service_catalog() -> std::sync::Arc<d2r_assets::item_catalog::ItemCatalog> {
        use d2r_assets::item_catalog::{ARMOR, CatalogFiles, ITEMS_JSON, ITEMSTATCOST, ITEMTYPES, ItemCatalog, MISC, STRING_FILES, WEAPONS};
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
        let head = "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\tstackable\tmaxstack\tgemsockets\tnodurability\tdurability\tbitfield1\tcompactsave\tnameable\tquest\n";
        let mut f = HashMap::new();
        f.insert(
            WEAPONS,
            format!(
                "{head}\
                 Hand Axe\taxe\taxe\taxe\t1\t3\tinvaxe\t0\t0\t2\t0\t28\t3\t0\t1\t0\n\
                 Javelin\tjave\tjav\tjav\t1\t3\tinvjav\t1\t60\t0\t0\t6\t3\t0\t1\t0\n\
                 Wirt's Leg\tclub\tleg\tleg\t1\t3\tinvleg\t0\t0\t3\t0\t66\t3\t0\t1\t4\n"
            ),
        );
        f.insert(ARMOR, format!("{head}Cap\thelm\tcap\tcap\t2\t2\tinvcap\t0\t0\t2\t0\t12\t3\t0\t1\t0\n"));
        f.insert(
            MISC,
            format!(
                "{head}\
                 Gold\tgold\tgld\tgld\t1\t1\tinvgld\t0\t0\t0\t1\t0\t0\t1\t0\t0\n\
                 Ring\tring\trin\trin\t1\t1\tinvrin\t0\t0\t0\t1\t0\t1\t0\t0\t0\n\
                 Minor Healing Potion\thpot\thp1\thp1\t1\t1\tinvhp1\t0\t0\t0\t1\t0\t0\t1\t0\t0\n\
                 Arrows\tbowq\taqv\taqv\t1\t3\tinvaqv\t0\t0\t0\t1\t0\t0\t0\t0\t0\n\
                 Scroll of Inifuss\tques\tbks\tbks\t2\t2\tinvbks\t0\t0\t0\t1\t0\t0\t0\t0\t4\n"
            ),
        );
        f.insert(ITEMS_JSON, "[]".to_owned());
        f.insert(STRING_FILES[0], "[]".to_owned());
        f.insert(
            ITEMTYPES,
            "Code\tEquiv1\tThrowable\tMaxSockets1\tMaxSocketsLevelThreshold1\tMaxSockets2\tMaxSocketsLevelThreshold2\tMaxSockets3\n\
             axe\tweap\t0\t2\t25\t2\t40\t2\n\
             club\tweap\t0\t2\t25\t3\t40\t3\n\
             jave\tweap\t1\t0\t25\t0\t40\t0\n\
             helm\tarmo\t0\t2\t25\t2\t40\t2\n\
             weap\t\t0\t0\t25\t0\t40\t0\n\
             armo\t\t0\t0\t25\t0\t40\t0\n\
             gold\t\t0\t0\t25\t0\t40\t0\n\
             ring\t\t0\t0\t25\t0\t40\t0\n\
             hpot\t\t0\t0\t25\t0\t40\t0\n\
             bowq\t\t0\t0\t25\t0\t40\t0\n\
             ques\t\t0\t0\t25\t0\t40\t0\n"
                .to_owned(),
        );
        f.insert(ITEMSTATCOST, "Stat\t*ID\tSave Bits\tSave Add\tSave Param Bits\tValShift\top\top stat1\top stat2\top stat3\n".to_owned());
        std::sync::Arc::new(ItemCatalog::load(&Files(f), "enUS"))
    }

    #[test]
    fn service_accepts_covers_ethereal_socketed_runeword_unique_normal_and_edge_cases() {
        use d2_items::items::ItemQuality;
        use ServiceRefusal as R;
        const ID: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        let mut items = LiveItems::new(Some(synthetic_service_catalog()));
        items.set_player(1);
        let mut next = 500u32;
        let mut eval = |code: &[u8; 4], flags: u32, quality: Option<ItemQuality>, sockets_filled: u8, entry: MenuEntry, exp: bool| {
            next += 1;
            on_cursor(&mut items, next, code, flags);
            let mut item = items.cursor().unwrap().clone();
            item.quality = quality;
            if sockets_filled > 0 {
                item.tail = InstanceTail::Decoded {
                    item_level: 45,
                    sockets_filled,
                    tail: Default::default(),
                    stats: Default::default(),
                };
            }
            let got = service_accepts(entry, &item, items.entry(&item), exp);
            items.remove(next);
            got
        };

        // Normal, Inferior, Superior, and Ethereal white equipment:
        for q in [ItemQuality::Inferior, ItemQuality::Normal, ItemQuality::Superior] {
            assert_eq!(eval(b"axe ", ID, Some(q), 0, MenuEntry::Imbue, true), Ok(()), "Imbue accepts {q:?}");
            assert_eq!(eval(b"axe ", ID | ItemFlags::ETHEREAL, Some(q), 0, MenuEntry::Imbue, true), Ok(()), "Imbue accepts ethereal {q:?}");
            assert_eq!(eval(b"axe ", ID | ItemFlags::ETHEREAL, Some(q), 0, MenuEntry::AddSockets, true), Ok(()), "Larzuk accepts ethereal {q:?}");
            assert_eq!(eval(b"axe ", ID | ItemFlags::ETHEREAL, Some(q), 0, MenuEntry::Personalize, true), Ok(()), "Anya accepts ethereal {q:?}");
        }

        // Magic, Rare, Set, Unique, Crafted: refused by Imbue, accepted by Larzuk & Anya.
        for q in [ItemQuality::Magic, ItemQuality::Set, ItemQuality::Rare, ItemQuality::Unique, ItemQuality::Crafted] {
            assert_eq!(eval(b"cap ", ID, Some(q), 0, MenuEntry::Imbue, true), Err(R::Quality), "Imbue refuses {q:?}");
            assert_eq!(eval(b"cap ", ID, Some(q), 0, MenuEntry::AddSockets, true), Ok(()), "Larzuk accepts {q:?}");
            assert_eq!(eval(b"cap ", ID, Some(q), 0, MenuEntry::Personalize, true), Ok(()), "Anya accepts {q:?}");
        }

        // Socketed (flag or filled) & Runeword: refused by Imbue & Larzuk, accepted by Anya.
        for (flags, filled, why) in [
            (ID | ItemFlags::SOCKETED, 0, "empty socketed"),
            (ID, 1, "filled socket"),
            (ID | ItemFlags::RUNEWORD, 0, "runeword flag"),
            (ID | ItemFlags::SOCKETED | ItemFlags::RUNEWORD, 2, "full runeword"),
        ] {
            assert_eq!(eval(b"axe ", flags, Some(ItemQuality::Normal), filled, MenuEntry::Imbue, true), Err(R::Socketed), "Imbue {why}");
            assert_eq!(eval(b"axe ", flags, Some(ItemQuality::Normal), filled, MenuEntry::AddSockets, true), Err(R::Socketed), "Larzuk {why}");
            assert_eq!(eval(b"axe ", flags, Some(ItemQuality::Normal), filled, MenuEntry::Personalize, true), Ok(()), "Anya {why}");
        }

        // Unidentified, Broken, Already Personalized, Compact, Ear, Gold, NoSell, Quest vs Wirt's Leg, Throwable:
        assert_eq!(eval(b"axe ", ItemFlags::ITEM, Some(ItemQuality::Normal), 0, MenuEntry::Imbue, true), Err(R::NotIdentified));
        assert_eq!(eval(b"axe ", ItemFlags::ITEM, Some(ItemQuality::Unique), 0, MenuEntry::AddSockets, true), Err(R::NotIdentified));
        assert_eq!(eval(b"axe ", ItemFlags::ITEM, Some(ItemQuality::Unique), 0, MenuEntry::Personalize, true), Err(R::NotIdentified));
        assert_eq!(eval(b"axe ", ID | ItemFlags::BROKEN, Some(ItemQuality::Normal), 0, MenuEntry::AddSockets, true), Err(R::Broken));
        assert_eq!(eval(b"axe ", ID | ItemFlags::BROKEN, Some(ItemQuality::Unique), 0, MenuEntry::Personalize, true), Err(R::Broken));
        assert_eq!(eval(b"axe ", ID | ItemFlags::PERSONALIZED, Some(ItemQuality::Unique), 0, MenuEntry::Personalize, true), Err(R::Personalized));
        assert_eq!(eval(b"axe ", ID | ItemFlags::COMPACT_SAVE, None, 0, MenuEntry::Imbue, true), Err(R::NotImbueable));
        assert_eq!(eval(b"axe ", ID | ItemFlags::COMPACT_SAVE, None, 0, MenuEntry::AddSockets, true), Err(R::NoSockets));
        assert_eq!(eval(b"axe ", ID | ItemFlags::COMPACT_SAVE, None, 0, MenuEntry::Personalize, true), Err(R::NotNameable));
        assert_eq!(eval(b"axe ", ID | ItemFlags::EAR, None, 0, MenuEntry::Imbue, true), Err(R::NotImbueable));
        assert_eq!(eval(b"axe ", ID | ItemFlags::EAR, None, 0, MenuEntry::AddSockets, true), Err(R::NoSockets));
        assert_eq!(eval(b"axe ", ID | ItemFlags::EAR, None, 0, MenuEntry::Personalize, true), Err(R::NotNameable));
        assert_eq!(eval(b"gld ", ID, None, 0, MenuEntry::Imbue, true), Err(R::Gold));
        assert_eq!(eval(b"axe ", ID | ItemFlags::NO_SELL, Some(ItemQuality::Normal), 0, MenuEntry::Imbue, true), Err(R::NoSell));
        assert_eq!(eval(b"bks ", ID, Some(ItemQuality::Normal), 0, MenuEntry::Imbue, true), Err(R::NotImbueable));
        assert_eq!(eval(b"bks ", ID, Some(ItemQuality::Normal), 0, MenuEntry::AddSockets, true), Err(R::Quest));
        assert_eq!(eval(b"bks ", ID, Some(ItemQuality::Normal), 0, MenuEntry::Personalize, true), Err(R::Quest));
        assert_eq!(eval(b"leg ", ID, Some(ItemQuality::Normal), 0, MenuEntry::Imbue, true), Ok(()), "Wirt's Leg imbueable");
        assert_eq!(eval(b"leg ", ID, Some(ItemQuality::Normal), 0, MenuEntry::AddSockets, true), Ok(()), "Wirt's Leg socketable");
        assert_eq!(eval(b"leg ", ID, Some(ItemQuality::Normal), 0, MenuEntry::Personalize, true), Ok(()), "Wirt's Leg personalizable");
        assert_eq!(eval(b"jav ", ID, Some(ItemQuality::Normal), 0, MenuEntry::Imbue, false), Err(R::Throwable));
        assert_eq!(eval(b"jav ", ID, Some(ItemQuality::Normal), 0, MenuEntry::Imbue, true), Ok(()));
        assert_eq!(eval(b"jav ", ID, Some(ItemQuality::Normal), 0, MenuEntry::AddSockets, true), Err(R::NoSockets));
        assert_eq!(eval(b"rin ", ID, Some(ItemQuality::Rare), 0, MenuEntry::AddSockets, true), Err(R::NoSockets));
        assert_eq!(eval(b"aqv ", ID, Some(ItemQuality::Normal), 0, MenuEntry::Personalize, true), Err(R::NotNameable));
        assert_eq!(eval(b"axe ", ID, Some(ItemQuality::Normal), 0, MenuEntry::Trade, true), Err(R::NotAService));
    }

    #[test]
    fn npc_service_custody_tracks_cursor_birth_cancel_refund_and_result_cues() {
        const ID: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        let mut items = LiveItems::new(Some(synthetic_service_catalog()));
        items.set_player(1);
        let mut s = ItemSlot { expansion: true, ..Default::default() };
        assert!(s.open_npc(90, MenuEntry::Imbue, 1000));
        on_cursor(&mut items, 41, b"axe ", ID);
        assert!(s.click(&items, 1500));
        assert_eq!((s.view.state, s.view.item), (SlotState::Placed, Some(41)));
        assert!(!s.sync_custody(&items), "same cursor birth stays placed");

        // Dropping the cursor item clears the placed slot so Accept cannot submit a phantom item.
        items.remove(41);
        assert!(s.sync_custody(&items));
        assert_eq!((s.view.state, s.view.item), (SlotState::Empty, None));
        assert_eq!(s.accept(), None);

        // Respawning the same GUID (new birth) also invalidates stale placement.
        on_cursor(&mut items, 41, b"axe ", ID);
        assert!(s.click(&items, 2000));
        assert_eq!(s.view.state, SlotState::Placed);
        items.remove(41);
        on_cursor(&mut items, 41, b"axe ", ID);
        assert!(s.sync_custody(&items), "reused GUID with new spawn clears placement");
        assert_eq!(s.view.state, SlotState::Empty);

        // Replacing cursor item with an ineligible item clears placement.
        assert!(s.click(&items, 2500));
        items.remove(41);
        on_cursor(&mut items, 42, b"hp1 ", ID);
        assert!(s.sync_custody(&items));
        assert_eq!(s.view.state, SlotState::Empty);

        // Cancel while placed emits ItemOut, ends NPC interaction (take_npc_close), and leaves cursor item intact.
        items.remove(42);
        on_cursor(&mut items, 43, b"cap ", ID);
        assert!(s.click(&items, 3000));
        assert_eq!(s.cancel(), None);
        assert_eq!(s.view.state, SlotState::Closed);
        assert_eq!(s.view.cues.last().map(|c| c.1), Some(SlotCue::ItemOut));
        assert_eq!(s.take_npc_close(), Some(90));
        assert_eq!(items.cursor().map(|c| c.id), Some(43), "cancel never deletes the held cursor item");

        // Server 0x58 action 6 emits Drop; action 7 emits Error.
        assert!(s.open_npc(91, MenuEntry::AddSockets, 4000));
        assert!(s.click(&items, 4500));
        assert_eq!(s.accept(), Some(WireCommand::ItemService { npc: 91, item: 43 }));
        assert_eq!(s.on_unit_action(&action(91, 6, 0), 4600), (true, None));
        assert_eq!(s.view.cues.last().map(|c| c.1), Some(SlotCue::Drop));
        assert_eq!(s.take_npc_close(), Some(91));

        assert!(s.open_npc(92, MenuEntry::Personalize, 5000));
        assert!(s.click(&items, 5500));
        assert_eq!(s.accept(), Some(WireCommand::ItemService { npc: 92, item: 43 }));
        assert_eq!(s.on_unit_action(&action(92, 7, 0), 5600), (true, None));
        assert_eq!(s.view.cues.last().map(|c| c.1), Some(SlotCue::Error));
        assert_eq!(s.take_npc_close(), Some(92));
    }
}
