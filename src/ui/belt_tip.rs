//! clientui shows the item's tooltip when the pointer hovers over an occupied belt cell.
//!
//! - Which cell: the belt cells of the installed HUD layout (`hudpanelhd.json` `HUDPanel` / `Belt`: `cellOffsetInRow`,
//!   `cellSize`, `cellPadding`, through `belt_panel::BeltLayout::cell_rect`, the same rects the HUD draws and the belt
//!   clicks hit): the bottom row always, the popped rows while the belt is open. SOURCE (installed layout).
//! - Which item: the server-confirmed belt (`Snapshot::belt`, the item packets' belt slots). The description is built
//!   from the same item view as the inventory's (`live_items::resolve_view`: installed item tables and strings, the
//!   item's decoded stats), published beside the belt as `BeltView::tips` (clientui HOOK in live_items.rs), and
//!   drawn by the same box (`item_tooltip`, installed `TooltipStyle`). A potion drunk or moved leaves the belt view
//!   with its confirmed removal (clientwire's belt removal fix) and its description with it.
//! - Where: centred above the hovered cell and kept inside the window, the inventory's rule (`item_tooltip::place`
//!   over the item's rect). Belt placement follows the inventory layout until verified against a retail capture.
//! - When: nothing is carried (the inventory's rule), no modal or panel drawn above takes the pointer (`covered`, the
//!   window's occlusion list), and the pointer is not blocked.
//!
//! `D2R_CLIENT_BELT_TIP=0` turns it off.
use d2r_ui::belt_panel::{BeltLayout, BeltState, COLUMNS, HUD_PANEL};
use d2r_ui::draw::Rect;
use d2r_ui::item_tooltip::{self, Line, Tint};
use d2r_ui::ui::Ui;
use std::collections::HashMap;

/// The off switch (module note).
pub const ENV: &str = "D2R_CLIENT_BELT_TIP";

/// The installed ui.json format for additional slots on a belt item.
const STORAGE_KEY: &str = "BeltStorageModifierInfo";

pub fn storage_line(extra_slots: u8, ui_strings: &HashMap<String, String>) -> Option<Line<'static>> {
    let format = ui_strings.get(STORAGE_KEY)?;
    Some(Line::new(item_tooltip::fill(format, &[i64::from(extra_slots)]), Tint::Default))
}

/// The hovered belt item of this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeltHover {
    pub slot: u8,
    pub item_id: u32,
    /// the cell's screen rect (the description's anchor)
    pub cell: Rect,
}

/// The belt item under the pointer (module note); None while switched off, blocked, covered or over an empty cell.
pub fn hovered(ui: &Ui<'_>, open: bool, state: &BeltState<'_>, covered: &[Rect], blocked: bool) -> Option<BeltHover> {
    if !super::switch_on(ENV) || blocked || ui.pointer_blocked() {
        return None;
    }
    let layout = BeltLayout::cached_from_assets(ui.assets)?;
    hovered_in(&layout, ui, open, state, covered)
}

/// [`hovered`] over a known layout (tests).
pub fn hovered_in(layout: &BeltLayout, ui: &Ui<'_>, open: bool, state: &BeltState<'_>, covered: &[Rect]) -> Option<BeltHover> {
    let cursor = ui.input.cursor;
    if covered.iter().any(|r| r.contains(cursor)) || ui.list.clip().is_some_and(|clip| !clip.contains(cursor)) {
        return None;
    }
    let slots = if open { state.rows() * COLUMNS } else { COLUMNS };
    (0..slots).find_map(|slot| {
        let cell = layout.cell_rect(ui, slot);
        let item = state.item(slot).filter(|_| cell.contains(cursor))?;
        Some(BeltHover { slot, item_id: item.id, cell })
    })
}
