//! Item moves into, out of and inside our own trade grid, planned for the one item sequencer
//! (`crate::inventory_actions::InventoryActions`, the cube planner's shape on trade page 2). Nothing here sends; the
//! sequencer hands each command to the session after the guard (`d2_gs::item_commands::ItemInteraction`)
//! accepted it.
//!
//! Page 1 is the partner's display-only grid. Picking an item from it can end the session.
//! Use page 2 for our own offers. Pick up with 0x19 and place the cursor item with 0x18 and the page.
//!
//! Plans (`d2_gs::item_commands`):
//! - a bag cell or body location -> our grid cell ([`plan_trade_offer`]): pick up (0x19 / 0x1C), then 0x18 page 2;
//!   the inventory panel's local carry dropped on our grid;
//! - our grid item -> the cursor ([`plan_trade_pickup`]): one 0x19; the item then waits on the server cursor and the
//!   inventory panel's server cursor place puts it down (the classic cursor flow);
//! - the server cursor item -> our grid cell ([`plan_trade_cursor_place`]): one 0x18 page 2.
//!
//! Window state: only while the trade screen shows both grids (window states 3 to 7, `wire::player_trade`), the
//! guard's open page is `StoragePage::Trade`. Only then allow 0x18 and 0x19 for page 2.
//! The placement confirmation is 0x9C action 4 with page field 3.
//!
//! Checks, all before the first command is sent (a failed place on a page other than 0 aborts the client):
//! - the item is the character's (`LiveItems::is_local`) and where the request says, with an empty server cursor
//!   (the cursor place: the recorded cursor item is the named one);
//! - the target footprint lies inside our grid ([`GRID`]) and overlaps no other own trade item; an own trade item of
//!   unknown size blocks every trade target.
//!
//! KNOWN DIFFERENCE: a cursor item over exactly one own trade item is refused (`Overlaps`); the original's swap is
//! not planned here. UNRESOLVED: [`GRID`] is the installed trade panel's `grid_us` `cellCount` (10 x 4, the trade
//! presenter's layout); that the server's trade page has the same size (classic inventory.txt "Trade Page 1") is a
//! HYPOTHESIS until a live refusal test.

use d2_gs::item_commands::{BodyLoc, GridCell, ItemCommand, ItemGuid, StoragePage};

use crate::inventory_actions::{InventoryActions, Rejected, Request, Step};
use crate::live_items::{LiveItem, LiveItems, PANEL_BODY_LOCS, Place};
use crate::presentation::Location;

/// Our trade grid in cells (module note: UNRESOLVED server size).
pub const GRID: [u8; 2] = [10, 4];

/// Why a trade move is not planned. Nothing was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TradeMoveRejected {
    /// The trade screen (states 3 to 7) is not open.
    TradeClosed,
    UnknownItem,
    /// Another unit's item (the partner's offer is display only).
    NotTheCharacters,
    /// The item is not at the request's place any more.
    Stale,
    /// The server cursor holds this item.
    CursorBusy(u32),
    /// The server cursor holds no item, or another one than named.
    NotOnCursor,
    UnknownSize,
    /// An own trade item of unknown size blocks every target.
    BlockerSizeUnknown(u32),
    OutOfGrid,
    Overlaps(u32),
    NoSuchSlot(u8),
}

/// The command that puts the cursor item `item` on our trade cell (`column`, `row`): 0x18 page 2.
pub fn trade_place(item: ItemGuid, column: u8, row: u8) -> ItemCommand {
    ItemCommand::PlaceCursorItem { item, cell: GridCell { x: column.into(), y: row.into() }, page: StoragePage::Trade }
}

/// The guard's open page while the trade screen shows the grids (`play.rs` HOOK beside the stash and cube pages).
pub fn open_page(trade_page_open: bool) -> Option<StoragePage> {
    trade_page_open.then_some(StoragePage::Trade)
}

fn check_fit(items: &LiveItems, size: [u8; 2], x: u8, y: u8, ignore: u32) -> Result<(), TradeMoveRejected> {
    let (right, bottom) = (u16::from(x) + u16::from(size[0]), u16::from(y) + u16::from(size[1]));
    if right > u16::from(GRID[0]) || bottom > u16::from(GRID[1]) {
        return Err(TradeMoveRejected::OutOfGrid);
    }
    let mut ours: Vec<&LiveItem> = items.items().filter(|i| i.id != ignore && items.is_local(i) && matches!(i.place, Place::Trade { .. })).collect();
    ours.sort_unstable_by_key(|i| i.id);
    for other in ours {
        let Place::Trade { x: column, y: row } = other.place else { continue };
        let s = items.size_of(other).ok_or(TradeMoveRejected::BlockerSizeUnknown(other.id))?;
        let overlap_x = u16::from(x) < u16::from(column) + u16::from(s[0]) && u16::from(column) < right;
        let overlap_y = u16::from(y) < u16::from(row) + u16::from(s[1]) && u16::from(row) < bottom;
        if overlap_x && overlap_y {
            return Err(TradeMoveRejected::Overlaps(other.id));
        }
    }
    Ok(())
}

fn own<'a>(items: &'a LiveItems, item_id: u32) -> Result<&'a LiveItem, TradeMoveRejected> {
    let item = items.get(item_id).ok_or(TradeMoveRejected::UnknownItem)?;
    if !items.is_local(item) {
        return Err(TradeMoveRejected::NotTheCharacters);
    }
    Ok(item)
}

/// Plans a bag or body item onto our trade cell (`column`, `row`): pick up, then 0x18 page 2.
pub fn plan_trade_offer(items: &LiveItems, item_id: u32, from: Location, column: u8, row: u8) -> Result<Vec<ItemCommand>, TradeMoveRejected> {
    use TradeMoveRejected as R;
    let item = own(items, item_id)?;
    if items.panel_location(item) != Some(from) {
        return Err(R::Stale);
    }
    if let Some(cursor) = items.cursor() {
        return Err(R::CursorBusy(cursor.id));
    }
    let guid = ItemGuid(item_id);
    let pick = match from {
        Location::Bag { .. } => ItemCommand::PickUpStoredItem { item: guid },
        Location::Equipment(b) => {
            let loc = PANEL_BODY_LOCS.contains(&b).then(|| BodyLoc::from_raw(b.into())).flatten().ok_or(R::NoSuchSlot(b))?;
            ItemCommand::UnequipToCursor { loc }
        }
    };
    let size = items.size_of(item).ok_or(R::UnknownSize)?;
    check_fit(items, size, column, row, item_id)?;
    Ok(vec![pick, trade_place(guid, column, row)])
}

/// Plans picking our trade item up onto the server cursor: one 0x19 from page 2.
pub fn plan_trade_pickup(items: &LiveItems, item_id: u32) -> Result<ItemCommand, TradeMoveRejected> {
    let item = own(items, item_id)?;
    if !matches!(item.place, Place::Trade { .. }) {
        return Err(TradeMoveRejected::Stale);
    }
    if let Some(cursor) = items.cursor() {
        return Err(TradeMoveRejected::CursorBusy(cursor.id));
    }
    Ok(ItemCommand::PickUpStoredItem { item: ItemGuid(item_id) })
}

/// Plans the server cursor item `item_id` onto our trade cell (`column`, `row`): one 0x18 page 2.
pub fn plan_trade_cursor_place(items: &LiveItems, item_id: u32, column: u8, row: u8) -> Result<ItemCommand, TradeMoveRejected> {
    let cursor = items.cursor().filter(|c| c.id == item_id).ok_or(TradeMoveRejected::NotOnCursor)?;
    if !items.is_local(cursor) {
        return Err(TradeMoveRejected::NotTheCharacters);
    }
    let size = items.size_of(cursor).ok_or(TradeMoveRejected::UnknownSize)?;
    check_fit(items, size, column, row, item_id)?;
    Ok(trade_place(ItemGuid(item_id), column, row))
}

/// A trade grid request from the window (`presentation::Action::TradeItem`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TradeItemMove {
    /// The inventory panel's local carry dropped on our cell.
    Offer { item_id: u32, from: Location, column: u8, row: u8 },
    /// A click on our trade item: onto the server cursor.
    PickUp { item_id: u32 },
    /// A click on our cell with the server cursor item.
    PlaceCursor { item_id: u32, column: u8, row: u8 },
}

/// Starts `request` on the sequencer (one request at a time), only while the trade screen is open.
pub fn start(actions: &mut InventoryActions, request: TradeItemMove, trade_page_open: bool, items: &LiveItems, now_ms: u64) -> Result<Step, Rejected> {
    if let Some(fast) = actions.on_trade_offer_fast(request, trade_page_open, items, now_ms) {
        return fast;
    }
    if actions.busy() {
        return Err(Rejected::Busy);
    }
    if !trade_page_open {
        return Err(Rejected::Trade(TradeMoveRejected::TradeClosed));
    }
    let steps = match request {
        TradeItemMove::Offer { item_id, from, column, row } => plan_trade_offer(items, item_id, from, column, row),
        TradeItemMove::PickUp { item_id } => plan_trade_pickup(items, item_id).map(|c| vec![c]),
        TradeItemMove::PlaceCursor { item_id, column, row } => plan_trade_cursor_place(items, item_id, column, row).map(|c| vec![c]),
    }
    .map_err(Rejected::Trade)?;
    actions.start(Request::Trade(request), steps, now_ms)
}

/// The ui inventory grid's rule for the footprint a carried item of `size` takes when the pointer is over cell
/// `hit` (`inventory::footprint_from_hit`, crate private there): centred on the pointer, kept inside the grid.
pub fn footprint_from_hit(cursor: [f32; 2], hit: (u8, u8), centre: [f32; 2], size: [u8; 2]) -> (u8, u8) {
    let start = |cell: u8, pointer: f32, midpoint: f32, size: u8, count: u8| {
        let next = u8::from(size > 0 && size % 2 == 0 && pointer >= midpoint);
        cell.saturating_sub(size / 2 - next).min(count.saturating_sub(size))
    };
    (start(hit.0, cursor[0], centre[0], size[0], GRID[0]), start(hit.1, cursor[1], centre[1], size[1], GRID[1]))
}

#[cfg(test)]
mod tests;
