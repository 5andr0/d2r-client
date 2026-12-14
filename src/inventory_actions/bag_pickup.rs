//! Receipt checks for an ordinary graphical bag pickup.

use d2_gs::item_commands::{Cursor, ItemGuid};
use d2_items::items::{ITEM_OWNED, ItemAction, ItemFlags, ItemLocation, ItemMode, ItemPacket};

use crate::live_items::{Holder, LiveItem, LiveItems, Place};
use crate::presentation::{Location, MoveRequest};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BagBirth {
    pub player: u32,
    pub id: u32,
    pub spawn: u32,
    pub cell: [u8; 2],
}

impl BagBirth {
    pub fn read(player: u32, item: &LiveItem) -> Option<Self> {
        let Place::Bag { x, y } = item.place else {
            return None;
        };
        owned(player, item).then_some(Self {
            player,
            id: item.id,
            spawn: item.spawn,
            cell: [x, y],
        })
    }

    pub fn matches_move(self, request: &MoveRequest) -> bool {
        let [column, row] = self.cell;
        request.item_id == self.id && request.from == (Location::Bag { column, row })
    }

    pub(crate) fn current(self, items: &LiveItems) -> bool {
        items.get(self.id).is_some_and(|item| {
            Self::read(self.player, item) == Some(self) && items.is_local(item)
        })
    }
}

pub(super) fn owned(player: u32, item: &LiveItem) -> bool {
    item.holder == Holder::Own || item.holder == (Holder::Unit { unit_type: 0, unit_id: player })
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Pickup {
    pub(super) birth: BagBirth,
    pub(super) written: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Receipt {
    Forward,
    Wait,
    Retire,
}

impl Pickup {
    pub(super) fn receipt(
        self, items: &LiveItems, cursor: Cursor, packet: &ItemPacket,
    ) -> Receipt {
        let birth = self.birth;
        let Some(item) = items.get(birth.id).filter(|item| {
            item.spawn == birth.spawn && owned(birth.player, item) && items.is_local(item)
        }) else {
            return Receipt::Retire;
        };
        if packet.item_id != birth.id || packet.action != ItemAction::RemoveFromContainer {
            return if birth.current(items) { Receipt::Forward } else { Receipt::Retire };
        }
        let removed = packet.item.flags.is_some_and(|flags| flags.has(ItemFlags::REMOVED_FROM_CONTAINER));
        let qualified = packet.opcode == ITEM_OWNED
            && packet.owner.is_some_and(|owner| owner.unit_type == 0 && owner.unit_id == birth.player)
            && packet.item.flags.is_some() && !removed
            && packet.item.mode == Some(ItemMode::OnCursor)
            && matches!(packet.item.location, Some(ItemLocation::Stored { .. }))
            && item.place == Place::Cursor;
        if qualified && self.written && cursor == Cursor::Empty {
            return Receipt::Forward;
        }
        if birth.current(items) && !removed && packet.item.mode.is_none() {
            return Receipt::Wait;
        }
        Receipt::Retire
    }

    // A header-only late action for the previous birth must not clear the replacement in the guard.
    pub(super) fn is_untyped_replacement_receipt(self, items: &LiveItems, packet: &ItemPacket) -> bool {
        packet.item_id == self.birth.id
            && packet.action == ItemAction::RemoveFromContainer
            && packet.item.mode.is_none()
            && packet.owner.is_some_and(|owner| owner.unit_type == 0 && owner.unit_id == self.birth.player)
            && items.get(self.birth.id).is_some_and(|item| item.spawn != self.birth.spawn && items.is_local(item))
    }

    pub(super) fn still_names(self, item: ItemGuid) -> bool {
        item.0 == self.birth.id
    }
}
