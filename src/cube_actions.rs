//! The Horadric Cube's ordinary item placement and retrieval, planned for the one item sequencer
//! (`crate::inventory_actions::InventoryActions::on_cube_move` / `on_cube_cursor_place`, the stash planner's shape on
//! cube page 3). Nothing here sends; the sequencer hands each command to `Session::send_item` after the guard
//! (`d2_gs::item_commands::ItemInteraction`, page 3 only while it is the open page) accepted it.
//!
//! Plans (1.14d item commands, `d2_gs::item_commands`):
//! - cube cell, bag cell or body location -> cube cell: pick up (0x19 / 0x1C), then place on page 3 (0x18);
//! - cube cell -> bag cell: pick up, then place on page 0; cube cell -> empty body location: pick up, then equip (the
//!   equip gate applies, as for the stash);
//! - the server cursor item -> cube cell: one 0x18 on page 3, or one 0x1F when its footprint covers exactly one own
//!   cube item (that item comes to the cursor).
//!
//! Window state: only while the cube is the guard's open page (`InventoryActions::set_open_page(Some(Cube))`), which
//! the host derives from the server's open ([`open_page`]: 0x77 21, `CubeSession`). Unlike page 4 there is no town
//! rule.
//!
//! Checks, all before the pick-up is sent, because a failed place aborts the client:
//! - the item is the character's (`LiveItems::is_local`), at the request's `from`, with an empty server cursor (the
//!   cursor place: the recorded id is the local player's cursor item);
//! - the target footprint lies inside the server's cube grid (`horadric_cube_panel::SERVER_GRID`, installed
//!   inventory.txt "Transmogrify Box Page 1", 3 x 4) and overlaps no other own cube item; an own cube item of unknown
//!   size blocks every cube target;
//! - nothing whose base code is `box` (the Horadric Cube, installed misc.txt) or unknown goes to the cube page.
//!
//! Expected 1.14d behaviour, with D2R parity unconfirmed
//!
//! - 0x18 requires an active interaction for nonzero pages. Failed placements can be ignored silently.
//! - 0x19 requires an empty cursor, a known item and permission to move it.
//! - 0x1F silently refuses a `box` on the cursor when swapping onto the cube page. Whether 0x18 also refuses
//!   the cube itself on page 3 is unresolved, so the client never requests it.
//!
//! Not here: the cube's open (the existing item use, 0x20).
//!
//! [`CubeButtons`] uses `d2_gs::cube_commands::CubeGuard` for Close (0x4F 23) and Transmute (0x4F 24).
//! The client enables Transmute only for a confirmed open, nonempty cube with no trade, item, belt or
//! transmute request pending.
//!
//! A match removes each input with 0x9D action 5 (removed flag 0x20), triggers 0x2C event 4
//! (`cursor_convert_item` in `item_sounds`) and puts the outputs on page 3. The client treats a change in
//! the player's page 3 contents as success. An invalid recipe can receive no reply, so an unchanged cube
//! after `CONFIRM_TIMEOUT_MS` only suggests a failed recipe.
//!
//! The Horadric Staff (`hst`) and Khalim's Will (`qf2`) can trigger a cube animation once per quest step.
//! The installed `flourish` may be its HD counterpart. This module leaves it undrawn.

use d2r_ui::horadric_cube_panel::{CubeMove, CubePlace};
use d2_gs::cube_commands::{CubeCommand, CubeFacts, CubeGuard, CubeOutcome, CubeRefusal};
use d2_gs::item_commands::{BodyLoc, GridCell, ItemCommand, ItemGuid, StoragePage};

use crate::live_items::{LiveItem, LiveItems, MoveRejected, PANEL_BODY_LOCS, Place};
use crate::presentation::Location;

/// The installed misc.txt code of the Horadric Cube (`box`).
pub const CUBE_CODE: &str = "box";

/// Why a cube move or cube cursor place was not started. Nothing was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CubeMoveRejected {
    /// The cube is not the guard's open page (no confirmed server open).
    CubeClosed,
    /// Neither end is the cube (inventory moves are `Action::MoveItem`).
    NotACubeMove,
    UnknownItem,
    NotTheCharacters,
    /// The published place differs from the request's `from` (the panel acted on an old snapshot).
    Stale,
    /// The server cursor holds this item; it must be placed first.
    CursorBusy(u32),
    SameLocation,
    /// No catalog size for the moved item.
    UnknownSize,
    /// This own cube item has no known size, so no cube footprint can be checked against it.
    BlockerSizeUnknown(u32),
    /// The footprint leaves the server's cube grid.
    OutOfGrid,
    /// The footprint overlaps this own cube item.
    Overlaps(u32),
    /// The item is the Horadric Cube (`box`), or its base code is unknown: never put on the cube page.
    TheCube,
    /// The bag target, by `LiveItems`' bag check.
    Bag(MoveRejected),
    NoSuchSlot(u8),
    /// The body location holds this item (no swap through the cube).
    SlotOccupied(u32),
}

/// The guard's one open page from the confirmed sessions: the stash first, else the cube.
pub fn open_page(stash_open: bool, cube_open: bool) -> Option<StoragePage> {
    if stash_open {
        Some(StoragePage::Stash)
    } else if cube_open {
        Some(StoragePage::Cube)
    } else {
        None
    }
}

/// The command that puts the cursor item `item` on cube cell (`column`, `row`).
pub fn cube_place(item: ItemGuid, column: u8, row: u8) -> ItemCommand {
    ItemCommand::PlaceCursorItem { item, cell: GridCell { x: column.into(), y: row.into() }, page: StoragePage::Cube }
}

/// Where the panel sees `item` now: its cube cell, else its bag cell or body location.
fn place_of(items: &LiveItems, item: &LiveItem) -> Option<CubePlace> {
    match item.place {
        Place::Cube { x, y } => Some(CubePlace::Cube { column: x, row: y }),
        _ => items.panel_location(item).map(CubePlace::Inventory),
    }
}

/// True when the item may go to the cube page: a known base code that is not the cube.
fn may_enter_cube(item: &LiveItem) -> bool {
    item.code.as_ref().is_some_and(|c| c.as_str() != CUBE_CODE)
}

/// Plans a cube panel move (module note): the ordered commands, or why there are none. The window state is checked
/// by `InventoryActions::on_cube_move`; `grid` is the server's cube grid.
pub fn plan_cube_move(items: &LiveItems, request: CubeMove, grid: [u8; 2]) -> Result<Vec<ItemCommand>, CubeMoveRejected> {
    use CubeMoveRejected as R;
    let in_cube = |p: CubePlace| matches!(p, CubePlace::Cube { .. });
    if !in_cube(request.from) && !in_cube(request.to) {
        return Err(R::NotACubeMove);
    }
    let item = items.get(request.item_id).ok_or(R::UnknownItem)?;
    if !items.is_local(item) {
        return Err(R::NotTheCharacters);
    }
    if place_of(items, item) != Some(request.from) {
        return Err(R::Stale);
    }
    if let Some(cursor) = items.cursor() {
        return Err(R::CursorBusy(cursor.id));
    }
    if request.from == request.to {
        return Err(R::SameLocation);
    }
    let (id, guid) = (request.item_id, ItemGuid(request.item_id));
    let slot = |b: u8| PANEL_BODY_LOCS.contains(&b).then(|| BodyLoc::from_raw(b.into())).flatten().ok_or(R::NoSuchSlot(b));
    let pick = match request.from {
        CubePlace::Cube { .. } | CubePlace::Inventory(Location::Bag { .. }) => ItemCommand::PickUpStoredItem { item: guid },
        CubePlace::Inventory(Location::Equipment(b)) => ItemCommand::UnequipToCursor { loc: slot(b)? },
    };
    let put = match request.to {
        CubePlace::Cube { column, row } => {
            if !may_enter_cube(item) {
                return Err(R::TheCube);
            }
            let size = items.size_of(item).ok_or(R::UnknownSize)?;
            check_cube_fit(items, size, column, row, grid, &[id])?;
            cube_place(guid, column, row)
        }
        CubePlace::Inventory(Location::Bag { column, row }) => {
            let size = items.size_of(item).ok_or(R::UnknownSize)?;
            items.check_bag_fit(size, column, row, &[id]).map_err(R::Bag)?;
            ItemCommand::PlaceCursorItem { item: guid, cell: GridCell { x: column.into(), y: row.into() }, page: StoragePage::Inventory }
        }
        CubePlace::Inventory(Location::Equipment(b)) => {
            let loc = slot(b)?;
            if let Some(other) = items.items().find(|i| i.id != id && items.panel_location(i) == Some(Location::Equipment(b))) {
                return Err(R::SlotOccupied(other.id));
            }
            ItemCommand::EquipCursorItem { item: guid, loc }
        }
    };
    Ok(vec![pick, put])
}

/// Plans placing the server cursor item `item_id` at cube cell (`column`, `row`) (module note): one 0x18 on page 3,
/// one 0x1F over exactly one own cube item, or why there is none. The window state is checked by
/// `InventoryActions::on_cube_cursor_place`.
pub fn plan_cube_cursor_place(items: &LiveItems, item_id: u32, column: u8, row: u8, grid: [u8; 2]) -> Result<ItemCommand, CubeMoveRejected> {
    use CubeMoveRejected as R;
    let Some(cursor) = items.cursor() else {
        return Err(match items.get(item_id) {
            Some(item) if !items.is_local(item) => R::NotTheCharacters,
            _ => R::UnknownItem,
        });
    };
    if cursor.id != item_id {
        return Err(R::Stale);
    }
    if !may_enter_cube(cursor) {
        return Err(R::TheCube);
    }
    let size = items.size_of(cursor).ok_or(R::UnknownSize)?;
    match check_cube_fit(items, size, column, row, grid, &[item_id]) {
        Ok(()) => Ok(cube_place(ItemGuid(item_id), column, row)),
        Err(R::Overlaps(stored)) if check_cube_fit(items, size, column, row, grid, &[item_id, stored]).is_ok() => {
            let cell = GridCell { x: column.into(), y: row.into() };
            Ok(ItemCommand::SwapCursorWithStored { cursor: ItemGuid(item_id), stored: ItemGuid(stored), cell })
        }
        Err(why) => Err(why),
    }
}

/// A `size` footprint at (x, y) inside the cube `grid`, overlapping no own cube item except the `ignore`d ones.
fn check_cube_fit(items: &LiveItems, size: [u8; 2], x: u8, y: u8, grid: [u8; 2], ignore: &[u32]) -> Result<(), CubeMoveRejected> {
    let (right, bottom) = (u16::from(x) + u16::from(size[0]), u16::from(y) + u16::from(size[1]));
    if right > u16::from(grid[0]) || bottom > u16::from(grid[1]) {
        return Err(CubeMoveRejected::OutOfGrid);
    }
    let mut cubed: Vec<&LiveItem> = items.items().filter(|i| !ignore.contains(&i.id) && items.is_local(i) && matches!(i.place, Place::Cube { .. })).collect();
    cubed.sort_unstable_by_key(|i| i.id);
    for other in cubed {
        let Place::Cube { x: column, y: row } = other.place else { continue };
        let s = items.size_of(other).ok_or(CubeMoveRejected::BlockerSizeUnknown(other.id))?;
        let overlap_x = u16::from(x) < u16::from(column) + u16::from(s[0]) && u16::from(column) < right;
        let overlap_y = u16::from(y) < u16::from(row) + u16::from(s[1]) && u16::from(row) < bottom;
        if overlap_x && overlap_y {
            return Err(CubeMoveRejected::Overlaps(other.id));
        }
    }
    Ok(())
}

/// The character's own page 3 items as (id, column, row), sorted: what a transmute's answer changes.
pub fn cube_contents(items: &LiveItems) -> Vec<(u32, u8, u8)> {
    let mut v: Vec<(u32, u8, u8)> = items
        .items()
        .filter(|i| items.is_local(i))
        .filter_map(|i| match i.place {
            Place::Cube { x, y } => Some((i.id, x, y)),
            _ => None,
        })
        .collect();
    v.sort_unstable();
    v
}

/// How a sent transmute ended (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransmuteEnd {
    /// The own page 3 contents changed after the send: a recipe matched (the original item updates).
    Transmuted,
    /// No change within `CONFIRM_TIMEOUT_MS`. A silent failure is inferred.
    NoRecipe,
    /// The cube session ended while the transmute waited.
    CubeClosed,
}

/// The cube's close and Transmute buttons for the game state owner (module note).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CubeButtons {
    guard: CubeGuard,
    /// The own page 3 contents when the waiting transmute was sent.
    sent_over: Option<Vec<(u32, u8, u8)>>,
}

impl CubeButtons {
    /// The confirmed state the buttons are checked against; `items` counts the own page 3 items.
    pub fn facts(open: bool, trading: bool, item_pending: bool, items: &LiveItems) -> CubeFacts {
        CubeFacts { open, trading, item_pending, items: Some(cube_contents(items).len()) }
    }

    pub fn pending(&self) -> bool {
        self.guard.pending()
    }

    /// True when [`Self::transmute`] would send now: the host arms the panel's Transmute with it.
    pub fn transmute_ready(&self, facts: &CubeFacts) -> bool {
        self.guard.transmute_ready(facts)
    }

    /// Check the close without discarding a transmute still waiting on the server.
    pub fn prepare_close(&self, facts: &CubeFacts) -> Result<CubeCommand, CubeRefusal> {
        self.guard.prepare_close(facts)
    }

    /// Retire the pending transmute after the full close command was written.
    pub fn close_written(&mut self) {
        self.guard.cancel();
        self.sent_over = None;
    }

    /// Close for callers that perform their own write accounting.
    pub fn close(&mut self, facts: &CubeFacts) -> Result<CubeCommand, CubeRefusal> {
        let command = self.prepare_close(facts)?;
        self.close_written();
        Ok(command)
    }

    /// The Transmute button. On `Ok`, send it now; [`Self::tick`] reports its end.
    pub fn transmute(&mut self, facts: &CubeFacts, items: &LiveItems, now_ms: u64) -> Result<CubeCommand, CubeRefusal> {
        self.transmute_polished(facts, items, now_ms, false)
    }

    /// Like [`Self::transmute`], with optional tighter silent-refusal timeout.
    pub fn transmute_polished(
        &mut self,
        facts: &CubeFacts,
        items: &LiveItems,
        now_ms: u64,
        fast_polish: bool,
    ) -> Result<CubeCommand, CubeRefusal> {
        let timeout_ms = if fast_polish {
            d2_gs::cube_commands::TRANSMUTE_SILENT_TIMEOUT_MS
        } else {
            d2_gs::cube_commands::CONFIRM_TIMEOUT_MS
        };
        let command = self.guard.transmute_with_timeout(facts, now_ms, timeout_ms)?;
        self.sent_over = Some(cube_contents(items));
        Ok(command)
    }

    /// `Session::send_cube` failed for the transmute: nothing waits.
    pub fn send_failed(&mut self) {
        self.guard.cancel();
        self.sent_over = None;
    }

    /// Call once per loop turn with the confirmed open state and the item state after this turn's packets.
    pub fn tick(&mut self, open: bool, items: &LiveItems, now_ms: u64) -> Option<TransmuteEnd> {
        if !self.guard.pending() {
            self.sent_over = None;
            return None;
        }
        if !open {
            self.send_failed();
            return Some(TransmuteEnd::CubeClosed);
        }
        if self.sent_over.as_ref().is_some_and(|before| *before != cube_contents(items)) {
            self.sent_over = None;
            return self.guard.on_cube_items_changed().map(|_| TransmuteEnd::Transmuted);
        }
        match self.guard.tick(now_ms)? {
            CubeOutcome::TimedOut => {
                self.sent_over = None;
                Some(TransmuteEnd::NoRecipe)
            }
            CubeOutcome::Confirmed => Some(TransmuteEnd::Transmuted),
        }
    }
}

#[cfg(test)]
mod tests;
