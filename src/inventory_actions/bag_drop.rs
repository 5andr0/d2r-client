//! Placement custody for the normal connected inventory bag.

use d2_gs::item_commands::{Cursor, GridCell, ItemCommand, ItemGuid, StoragePage};
use d2_items::items::{ITEM_OWNED, ITEM_WORLD, InvPage, ItemAction, ItemLocation, ItemMode, ItemPacket};

use crate::live_items::{LiveItem, LiveItems, Place};
use crate::presentation::Location;

use super::bag_pickup::{BagBirth, Receipt, owned};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorBirth {
    player: u32,
    pub(crate) id: u32,
    spawn: u32,
}

impl CursorBirth {
    pub fn capture(player: u32, cursor: Cursor, items: &LiveItems) -> Option<Self> {
        let Cursor::Holding(ItemGuid(id)) = cursor else { return None };
        let item = items.get(id)?;
        (item.place == Place::Cursor && owned(player, item) && items.is_local(item))
            .then_some(Self { player, id, spawn: item.spawn })
    }

    fn current(self, items: &LiveItems) -> Option<&LiveItem> {
        items.get(self.id).filter(|item| {
            item.spawn == self.spawn && owned(self.player, item) && items.is_local(item)
        })
    }
}

impl From<BagBirth> for CursorBirth {
    fn from(birth: BagBirth) -> Self {
        Self { player: birth.player, id: birth.id, spawn: birth.spawn }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BagDrop {
    birth: CursorBirth,
    cell: [u8; 2],
}

impl BagDrop {
    pub fn displayed(birth: CursorBirth, item_id: u32, at: Location) -> Option<Self> {
        let Location::Bag { column, row } = at else { return None };
        (birth.id == item_id).then_some(Self { birth, cell: [column, row] })
    }

    pub(super) fn for_command(birth: CursorBirth, command: ItemCommand) -> Option<Self> {
        let ItemCommand::PlaceCursorItem { item, cell, page: StoragePage::Inventory } = command
            else { return None };
        (item.0 == birth.id).then_some(Self {
            birth,
            cell: [u8::try_from(cell.x).ok()?, u8::try_from(cell.y).ok()?],
        })
    }

    pub(super) fn still_held(self, items: &LiveItems, cursor: Cursor) -> bool {
        cursor == Cursor::Holding(ItemGuid(self.birth.id))
            && self.birth.current(items).is_some_and(|item| item.place == Place::Cursor)
    }

    pub(super) fn admit(self, items: &LiveItems, cursor: Cursor) -> Option<ItemCommand> {
        if !self.still_held(items, cursor) {
            return None;
        }
        let [column, row] = self.cell;
        let command = ItemCommand::PlaceCursorItem {
            item: ItemGuid(self.birth.id),
            cell: GridCell { x: column.into(), y: row.into() },
            page: StoragePage::Inventory,
        };
        (items.plan_place_cursor(self.birth.id, self.destination()) == Ok(command)).then_some(command)
    }

    pub(super) fn item_id(self) -> u32 {
        self.birth.id
    }

    pub(super) fn birth(self) -> CursorBirth {
        self.birth
    }

    pub(super) fn destination(self) -> Location {
        let [column, row] = self.cell;
        Location::Bag { column, row }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Pending {
    pub(super) drop: BagDrop,
    pub(super) written: bool,
}

impl Pending {
    pub(super) fn receipt(self, items: &LiveItems, cursor: Cursor, packet: &ItemPacket) -> Receipt {
        let birth = self.drop.birth;
        let Some(item) = birth.current(items) else { return Receipt::Retire };
        let placing = packet.item_id == birth.id && packet.action == ItemAction::PutInContainer;
        let [x, y] = self.drop.cell;
        let locally_delivered = match packet.opcode {
            ITEM_WORLD => packet.owner.is_none(),
            ITEM_OWNED => packet.owner.is_some_and(|owner| owner.unit_type == 0 && owner.unit_id == birth.player),
            _ => false,
        };
        let held = cursor == Cursor::Holding(ItemGuid(birth.id));
        if placing && self.written && held && locally_delivered
            && packet.item.mode == Some(ItemMode::Stored)
            && matches!(packet.item.location, Some(ItemLocation::Stored {
                x: px, y: py, page: Some(InvPage::Inventory), ..
            }) if [px, py] == [x, y])
            && item.place == (Place::Bag { x, y })
        {
            return Receipt::Forward;
        }
        if held && item.place == Place::Cursor {
            if placing { Receipt::Wait } else { Receipt::Forward }
        } else {
            Receipt::Retire
        }
    }

    pub(super) fn is_untyped_cursor_receipt(self, items: &LiveItems, packet: &ItemPacket) -> bool {
        packet.item_id == self.drop.birth.id
            && packet.action == ItemAction::PutInContainer
            && packet.item.location.is_none()
            && items.get(packet.item_id).is_some_and(|item| item.place == Place::Cursor && items.is_local(item))
    }
}

/// Keep the intent from the press frame until the same free target releases.
#[derive(Default)]
pub struct BagDropPress(Option<BagDrop>);

pub enum Release {
    Legacy,
    Place(BagDrop),
    Ignore,
}

impl BagDropPress {
    pub fn press(&mut self, displayed: Option<BagDrop>) {
        self.0 = displayed;
    }

    pub fn release(&mut self, displayed: Option<BagDrop>) -> Release {
        match (self.0.take(), displayed) {
            (Some(start), Some(end)) if start == end => Release::Place(start),
            (None, None) => Release::Legacy,
            _ => Release::Ignore,
        }
    }
}
