//! vendor_repair (classes): the smith's repair cursor and its Yes / No verify dialog, presenter side. It owns only
//! local UI state. The repair itself is the merchant transaction owner's (`crate::merchant_trade::TradeDesk::repair`,
//! reached through [`super::Action::VendorRepairItem`]).
//!
//! Repair mode handles one item per press of the smith's Repair button. A bag or equipped item opens a
//! Yes / No dialog with `VerifyTransaction8` and the computed cost when available. Only Yes sends a request.
//! The waiting dialog blocks further input. D2R parity is unconfirmed.
//!
//! - Displayed cost and transmitted durability stay apart. The dialog's "Gold:" number is classes's computed
//!   [`super::RepairTip::Cost`] (classic formula, `vendor_prices`), shown only. [`super::Action::VendorRepairItem`]
//!   carries the item and its panel location and nothing else; the owner writes the item's current durability, and
//!   the server computes the charge (with too little gold it repairs only part).
//! - The cursor starts only in a smith's store ([`super::VendorMode::Repair`]), with no transaction notice shown and
//!   with the installed `ConfirmationModal` read (the presenter checks the layout; without it the button falls back to
//!   the owner's no-request answer).
//! - A click picks the character's bag or worn item under the pointer (the open inventory panel's grid and slots; the
//!   window blocks the panel's own input while the cursor is on). The pick follows the item's repair line:
//!   - `Cost`: the dialog with "Gold: n";
//!   - unknown (a price fact is missing): the dialog without a number (the desk still decides);
//!   - `Unidentified` or `NoLine`: no dialog, the cursor stays (AUTHORED: the tooltip already says why; the desk would
//!     refuse an unidentified item and has no durability to repair for the rest).
//! - Yes (button or Enter) asks once while the same store is open and no notice is shown. The desk checks the item
//!   and its location. No (button or Esc) sends nothing.
//! - Hover in cursor mode: the bag or worn item under the pointer gets only its repair line
//!   (`vendor_prices::repair_appenders`), as the classic smith cursor did.
//!
//! AUTHORED / UNRESOLVED:
//! - The cursor candidate uses frame 1 of the installed HD buysell sheet. Handle placement and transitions
//!   remain unresolved. The window still draws its ordinary hand.
//! - What ends the cursor before a pick: pressing Repair again, closing the store or a new store open (AUTHORED). Esc
//!   closes the store as before. Whether a right click leaves it is UNRESOLVED (not done).
//! - No returns to normal mode. This choice and the presence of the confirmation dialog in D2R are unconfirmed.

use std::sync::Arc;
use std::time::Instant;

use crate::ui::cursor::HandCursor;
use d2r_ui::assets::{Files, Sheet};
use d2r_ui::hand_cursor::Art;
use d2r_ui::draw::Rect;
use d2r_ui::inventory::{Inventory, Location};
use d2r_ui::inventory_layout::InventoryLayout;
use d2r_ui::ui::{id, Ui};
use d2r_ui::vendor_panel::transaction::{ConfirmLayout, Verify, VerifyDialog, VerifyEvent, VerifyKeys};
use d2r_ui::vendor_panel::{Appender, VendorAction, VendorMode};

use super::vendor_prices::repair_appenders;
use super::{Action, RepairTip, VendorView};

/// Source art only. Multiple presenters can borrow the same decoded merchant strip.
pub(super) struct RepairPointerArt(Art);

impl RepairPointerArt {
    const PATH: &str = "data/hd/global/ui/cursor/buysell.sprite";
    // The classic smith's single Repair button selects buysell icon 1.
    const FRAME: usize = 1;

    pub(super) fn read(files: &dyn Files) -> Result<Arc<Self>, String> {
        let bytes = files.read(Self::PATH)?;
        let sheet = Sheet::decode(Self::PATH, &bytes)?;
        if (sheet.frame_w, sheet.h, sheet.frames) != (128, 128, 10) {
            return Err(format!("unexpected merchant cursor dimensions in {}", Self::PATH));
        }
        // A decoded SpA1 has a complete 40-byte header. Preserve its raw cursor coordinates.
        let hotspot = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
        if hotspot & 0xffff >= sheet.frame_w || hotspot >> 16 >= sheet.h {
            return Err(format!("invalid merchant cursor coordinates in {}", Self::PATH));
        }
        Ok(Arc::new(Self(Art { sheet, hotspot })))
    }
}

/// The item the dialog asks about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    npc: u32,
    opened: u32,
    item_id: u32,
    from: Location,
}

/// The repair cursor's local state (module note).
#[derive(Debug, Default)]
pub(super) struct RepairCursor {
    /// The store open the cursor was entered in; None: the normal mode.
    active: Option<u32>,
    dialog: VerifyDialog,
    target: Option<Target>,
    /// The character's item under the pointer last frame (cursor mode only).
    hovered: Option<u32>,
}

impl RepairCursor {
    /// Select only the source art. HD native handle placement and transitions await a retail reference.
    pub(super) fn pointer_frame<'a>(
        &self,
        hand: &HandCursor,
        now: Instant,
        hands: &'a [Art],
        repair: Option<&'a RepairPointerArt>,
    ) -> Option<(&'a Art, usize)> {
        if self.active() && let Some(repair) = repair {
            return Some((&repair.0, RepairPointerArt::FRAME));
        }
        let (clip, frame) = hand.hand_pose(now);
        Some((hands.get(clip)?, frame))
    }

    /// True while the cursor is on (the window then blocks the inventory panel's own input).
    pub(super) fn active(&self) -> bool {
        self.active.is_some()
    }

    /// True while the verify dialog is open (modal).
    pub(super) fn verifying(&self) -> bool {
        self.dialog.is_open()
    }

    /// The Repair button. True: the cursor took the press (entered or left); false: it cannot start (not a smith, a
    /// notice is shown, or no dialog can be drawn), and the caller keeps the owner's no-request answer.
    pub(super) fn press(&mut self, view: &VendorView, drawable: bool) -> bool {
        if self.active.is_some() {
            self.leave();
            return true;
        }
        if view.mode != VendorMode::Repair || view.notice.is_some() || self.dialog.is_open() || !drawable {
            return false;
        }
        self.active = Some(view.opened);
        true
    }

    /// A close, a new store open or a transaction notice ends the repair interaction.
    pub(super) fn follow(&mut self, view: Option<&VendorView>, shown: bool) {
        let opened = view.filter(|v| shown && v.notice.is_none()).map(|v| v.opened);
        if opened.is_none() || self.active.is_some_and(|o| Some(o) != opened) || self.target.is_some_and(|t| Some(t.opened) != opened) {
            self.leave();
        }
    }

    /// Back to the normal mode; an open dialog closes without a request.
    pub(super) fn leave(&mut self) {
        self.active = None;
        self.dialog.dismiss();
        self.target = None;
        self.hovered = None;
    }

    /// A left click on the character's item `item_id` at `from` while the cursor is on (module note). True: the
    /// dialog opened (the cursor is left).
    pub(super) fn pick(&mut self, view: &VendorView, item_id: u32, from: Location) -> bool {
        if self.active != Some(view.opened) || view.notice.is_some() || self.dialog.is_open() {
            return false;
        }
        let cost = match view.repair_tip(item_id) {
            Some(RepairTip::Cost(p)) => Some(p.gold),
            None => None,
            Some(RepairTip::Unidentified | RepairTip::NoLine) => return false,
        };
        self.active = None;
        self.hovered = None;
        self.target = Some(Target { npc: view.npc, opened: view.opened, item_id, from });
        self.dialog.open(Verify { request: VendorAction::Repair, cost });
        true
    }

    /// Yes asks for the picked item while the same store is open and no notice is shown.
    /// The transaction desk rechecks the item and its location. No sends no action.
    pub(super) fn on_verify(&mut self, event: VerifyEvent, view: Option<&VendorView>) -> Option<Action> {
        let target = self.target.take()?;
        let VerifyEvent::Confirm(VendorAction::Repair) = event else { return None };
        view.filter(|v| v.opened == target.opened && v.npc == target.npc && v.notice.is_none())?;
        Some(Action::VendorRepairItem { npc: target.npc, opened: target.opened, item_id: target.item_id, from: target.from })
    }

    /// Enter (Yes) / Esc (No) while the dialog is open (ui `VerifyDialog::keys`).
    pub(super) fn keys(&mut self, keys: VerifyKeys, view: Option<&VendorView>) -> Option<Action> {
        let event = self.dialog.keys(keys)?;
        self.on_verify(event, view)
    }

    /// Draws the open dialog (installed `ConfirmationModal`) over the panels; returns its request and its frame.
    pub(super) fn draw(&mut self, u: &mut Ui<'_>, layout: &ConfirmLayout, view: Option<&VendorView>) -> (Option<Action>, Option<Rect>) {
        if !self.dialog.is_open() {
            return (None, None);
        }
        let origin = u.anchored(layout.anchor, layout.frame.at);
        let size = u.sheet_px(&layout.frame.sheet);
        if size[0] <= 0. || size[1] <= 0. || u.sheet(&layout.confirm.sheet).is_none() || u.sheet(&layout.dismiss.sheet).is_none() {
            self.leave();
            return (None, None);
        }
        let frame = Rect::new(origin[0], origin[1], size[0], size[1]);
        // keys arrive through `keys` from the window's key path, before the bindings
        let action = self.dialog.draw(u, layout, VerifyKeys::default()).and_then(|e| self.on_verify(e, view));
        (action, Some(frame))
    }

    /// Cursor mode: records the character's item under the pointer in the open inventory panel (grid and slots, as
    /// the panel draws them) and returns a left click on it; `live` = the shop takes input (no modal box).
    pub(super) fn hit(&mut self, u: &mut Ui<'_>, layout: &InventoryLayout, inv: &Inventory<'_>, live: bool) -> Option<(u32, Location)> {
        self.hovered = None;
        if self.active.is_none() || !live {
            return None;
        }
        let origin = u.anchored(layout.anchor, [layout.rect.x, layout.rect.y]);
        let rect = |u: &Ui<'_>, r: d2r_ui::jsonc::LRect| Rect::new(origin[0] + u.px(r.x), origin[1] + u.px(r.y), u.px(r.w), u.px(r.h));
        let c = u.input.cursor;
        let mut picked = None;
        let grid = &layout.grid;
        let count = [grid.cells[0].min(inv.size[0]), grid.cells[1].min(inv.size[1])];
        let first = rect(u, grid.footprint(0, 0, [1, 1]));
        let bag = Rect::new(first.x, first.y, first.w * f32::from(count[0]), first.h * f32::from(count[1]));
        if bag.contains(c) {
            let cell = (((c[0] - first.x) / first.w.max(1e-3)).floor() as u8, ((c[1] - first.y) / first.h.max(1e-3)).floor() as u8);
            let item = bag_item_at(inv, cell);
            self.hovered = item.map(|i| i.0);
            if u.interact(id(&["vendor", "repair_cursor", "bag"]), bag, true).clicked {
                picked = item;
            }
        }
        for slot in &layout.slots {
            let area = rect(u, slot.rect);
            let location = Location::Equipment(slot.body_loc);
            let item = inv.items.iter().find(|i| i.location == location).map(|i| (i.id, location));
            if area.contains(c) {
                self.hovered = item.map(|i| i.0);
            }
            if u.interact(id(&["vendor", "repair_cursor", "slot"]) ^ u64::from(slot.body_loc), area, true).clicked {
                picked = item;
            }
        }
        picked
    }

    /// The hovered item's repair line in cursor mode (module note); None: not in cursor mode or nothing hovered.
    pub(super) fn hover(&self, view: Option<&VendorView>) -> Option<(u32, Vec<Appender>)> {
        let (id, v) = (self.hovered.filter(|_| self.active.is_some())?, view?);
        Some((id, repair_appenders(v.repair_tip(id))))
    }
}

/// The bag item covering `cell` and its panel location.
fn bag_item_at(inv: &Inventory<'_>, cell: (u8, u8)) -> Option<(u32, Location)> {
    inv.items.iter().find_map(|i| match i.location {
        Location::Bag { column, row }
            if (column..column.saturating_add(i.size[0])).contains(&cell.0) && (row..row.saturating_add(i.size[1])).contains(&cell.1) =>
        {
            Some((i.id, i.location))
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    //! AUTHORED store view (no game data, no layout): the cursor's states and the one request Yes asks for.
    use super::*;
    use crate::merchant_trade::TradeNotice;
    use crate::presentation::ComputedPrice;
    use d2r_ui::inventory::{Item, BODY_SLOTS};
    use d2r_ui::merchant_prices::Transaction;

    const BAG: Location = Location::Bag { column: 2, row: 1 };
    const WORN: Location = Location::Equipment(4);

    fn smith() -> VendorView {
        let cost = |gold| RepairTip::Cost(ComputedPrice { gold, transaction: Transaction::Repair });
        VendorView {
            npc: 31,
            opened: 2,
            repair_tips: vec![(7, cost(83)), (8, RepairTip::Unidentified), (9, RepairTip::NoLine), (10, cost(4258))],
            ..VendorView::empty(VendorMode::Repair)
        }
    }

    #[test]
    #[ignore = "reads the installed HD cursor sheets"]
    fn installed_repair_frame_follows_the_local_pick_and_borrows_the_live_hand() {
        use crate::ui::cursor::resample;
        use d2r_ui::assets::GameReader;
        use d2r_ui::hand_cursor::{load, FRAME};
        use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

        let merchant = RepairPointerArt::read(&GameReader::new().unwrap()).unwrap();
        let hands = load().unwrap();
        let mut hand = HandCursor::default();
        let now = Instant::now();
        hand.observe(&WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        }, now);
        let at = now + FRAME * 2;
        let check_hand = |cursor: &RepairCursor, repair: Option<&RepairPointerArt>| {
            let (art, frame) = cursor.pointer_frame(&hand, at, &hands, repair).unwrap();
            assert!(std::ptr::eq(art, &hands[3]));
            assert_eq!(frame, 2);
        };

        let smith = smith();
        let mut cursor = RepairCursor::default();
        check_hand(&cursor, Some(&merchant));
        assert!(cursor.press(&smith, true));
        check_hand(&cursor, None);
        let (art, frame) = cursor.pointer_frame(&hand, at, &hands, Some(&merchant)).unwrap();
        assert!(std::ptr::eq(art, &merchant.0));
        assert_eq!(frame, 1);
        assert_eq!(art.sheet.frame_rect(frame as u32), [130, 0, 128, 128]);
        assert_eq!((art.hotspot & 0xffff, art.hotspot >> 16), (12, 13));
        let rendered = resample(&art.sheet, frame, [128, 128]);
        assert_eq!(rendered.chunks_exact(4).filter(|pixel| pixel[3] != 0).count(), 6422);
        for y in 0..128 {
            let start = (y * 1300 + 130) * 4;
            let source = &art.sheet.rgba[start..start + 128 * 4];
            for (stored, output) in source.chunks_exact(4).zip(rendered[y * 512..].chunks_exact(4)) {
                if stored[3] == 0 { assert_eq!(output, [0; 4]); } else { assert_eq!(output, stored); }
            }
        }
        let mut second = RepairCursor::default();
        assert!(second.press(&smith, true));
        let (shared, _) = second.pointer_frame(&hand, at, &hands, Some(&merchant)).unwrap();
        assert!(std::ptr::eq(art, shared));
        assert!(!cursor.pick(&smith, 8, BAG));
        assert_eq!(cursor.pointer_frame(&hand, at, &hands, Some(&merchant)).unwrap().1, 1);
        assert!(cursor.pick(&smith, 7, BAG) && cursor.verifying());
        check_hand(&cursor, Some(&merchant));
        assert!(cursor.keys(VerifyKeys { enter: false, escape: true }, Some(&smith)).is_none());
        check_hand(&cursor, Some(&merchant));
        second.follow(None, false);
        check_hand(&second, Some(&merchant));
    }

    #[test]
    fn the_button_enters_only_a_smith_s_cursor_and_a_second_press_leaves_it() {
        let v = smith();
        let mut c = RepairCursor::default();
        assert!(!c.press(&VendorView { mode: VendorMode::Trade, ..smith() }, true) && !c.active(), "not a smith");
        assert!(!c.press(&v, false) && !c.active(), "no dialog layout: the owner's no-request answer");
        let waiting = VendorView { notice: Some(TradeNotice::Waiting { item: None }), ..smith() };
        assert!(!c.press(&waiting, true) && !c.active(), "a transaction waits");
        assert!(c.press(&v, true) && c.active());
        assert!(c.press(&v, true) && !c.active(), "pressed again: the normal mode");
    }

    #[test]
    fn a_pick_opens_the_dialog_with_the_computed_cost_and_only_yes_asks_once() {
        let v = smith();
        let mut c = RepairCursor::default();
        assert!(!c.pick(&v, 7, BAG), "not in cursor mode");
        c.press(&v, true);
        assert!(c.pick(&v, 7, BAG) && c.verifying() && !c.active(), "one repair per press");
        assert_eq!(c.dialog.current(), Some(Verify { request: VendorAction::Repair, cost: Some(83) }), "display only");
        assert_eq!(c.keys(VerifyKeys { enter: true, escape: false }, Some(&v)), Some(Action::VendorRepairItem { npc: 31, opened: v.opened, item_id: 7, from: BAG }));
        assert!(!c.verifying() && c.keys(VerifyKeys { enter: true, escape: false }, Some(&v)).is_none(), "asked once");
        // No: nothing, back to the normal mode
        c.press(&v, true);
        assert!(c.pick(&v, 10, WORN));
        assert_eq!(c.keys(VerifyKeys { enter: false, escape: true }, Some(&v)), None);
        assert!(!c.verifying() && !c.active());
        // the button event of the drawn dialog goes the same way
        c.press(&v, true);
        c.pick(&v, 10, WORN);
        assert_eq!(c.on_verify(VerifyEvent::Dismiss, Some(&v)), None);
        assert_eq!(c.on_verify(VerifyEvent::Confirm(VendorAction::Repair), Some(&v)), None, "no picked item any more");
    }

    #[test]
    fn unknown_unidentified_and_whole_items_follow_their_repair_line() {
        let v = smith();
        let mut c = RepairCursor::default();
        c.press(&v, true);
        assert!(!c.pick(&v, 8, BAG) && c.active(), "unidentified: no dialog, the cursor stays");
        assert!(!c.pick(&v, 9, BAG) && c.active(), "nothing to repair: no dialog");
        assert!(c.pick(&v, 11, WORN), "unknown line: the dialog without a number, the desk decides");
        assert_eq!(c.dialog.current().map(|d| d.cost), Some(None));
    }

    #[test]
    fn yes_after_the_store_changed_or_while_a_notice_is_shown_asks_nothing() {
        let v = smith();
        let yes = VerifyKeys { enter: true, escape: false };
        let mut c = RepairCursor::default();
        c.press(&v, true);
        c.pick(&v, 7, BAG);
        let waiting = VendorView { notice: Some(TradeNotice::Waiting { item: Some(3) }), ..smith() };
        assert_eq!(c.keys(yes, Some(&waiting)), None, "the waiting box blocks a confirmation");
        c.press(&v, true);
        c.pick(&v, 7, BAG);
        c.follow(Some(&waiting), true);
        assert!(!c.verifying() && c.keys(yes, Some(&v)).is_none(), "a notice replaces the open confirmation");
        c.press(&v, true);
        c.pick(&v, 7, BAG);
        assert_eq!(c.keys(yes, Some(&VendorView { opened: 3, ..smith() })), None, "another store open");
        c.press(&v, true);
        c.pick(&v, 7, BAG);
        c.follow(Some(&v), false);
        assert!(!c.verifying() && c.keys(yes, Some(&v)).is_none(), "closed locally: the dialog went without a request");
        c.press(&v, true);
        c.follow(Some(&VendorView { opened: 3, ..smith() }), true);
        assert!(!c.active(), "a new server open ends the cursor");
    }

    #[test]
    fn hover_shows_only_the_repair_line_in_cursor_mode() {
        let v = smith();
        let mut c = RepairCursor { hovered: Some(7), ..RepairCursor::default() };
        assert_eq!(c.hover(Some(&v)), None, "normal mode: the shop's own lines");
        c.press(&v, true);
        c.hovered = Some(7);
        assert_eq!(c.hover(Some(&v)), Some((7, vec![Appender { key: crate::presentation::vendor_prices::REPAIR_COST_LINE, number: Some(83) }])));
        c.hovered = Some(9);
        assert_eq!(c.hover(Some(&v)), Some((9, Vec::new())), "no line, and no sell line either");
    }

    #[test]
    fn bag_cells_name_the_covering_item_and_its_location() {
        let items = [
            Item { id: 7, label: "axe", size: [2, 3], location: BAG, icon: None },
            Item { id: 10, label: "sword", size: [1, 3], location: WORN, icon: None },
        ];
        let inv = Inventory { size: [10, 4], equipment: &BODY_SLOTS, items: &items };
        assert_eq!(bag_item_at(&inv, (3, 3)), Some((7, BAG)));
        assert_eq!(bag_item_at(&inv, (4, 1)), None);
        assert_eq!(bag_item_at(&inv, (0, 0)), None, "worn items are the slots'");
    }
}
