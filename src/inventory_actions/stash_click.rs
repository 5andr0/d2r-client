//! A Personal Stash pick belongs to the displayed source and current Bank open.

use d2_gs::item_commands::{Cursor, ItemGuid};
use d2_items::items::{ITEM_OWNED, InvPage, ItemAction, ItemFlags, ItemLocation, ItemMode, ItemPacket};

use super::bag_pickup::{Receipt, owned};
use crate::live_items::{LiveItem, LiveItems, Place};
use crate::presentation::Location;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StashClick {
    pub(crate) opened: u32,
    pub id: u32,
    player: u32,
    pub(crate) spawn: u32,
    cell: [u8; 2],
}

impl StashClick {
    pub fn displayed(player: u32, opened: u32, item: &LiveItem, at: Location) -> Option<Self> {
        let Place::Stash { x, y } = item.place else { return None };
        (owned(player, item) && at == (Location::Bag { column: x, row: y }))
            .then_some(Self { opened, id: item.id, player, spawn: item.spawn, cell: [x, y] })
    }

    fn item(self, items: &LiveItems) -> Option<&LiveItem> {
        items.get(self.id).filter(|item| item.spawn == self.spawn && owned(self.player, item) && items.is_local(item))
    }

    pub(super) fn still_stored(self, items: &LiveItems) -> bool {
        let [x, y] = self.cell;
        self.item(items).is_some_and(|item| item.place == (Place::Stash { x, y }))
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Pending {
    pub(super) click: StashClick,
    pub(super) written: bool,
}

impl Pending {
    pub(super) fn receipt(self, items: &LiveItems, cursor: Cursor, opened: Option<u32>, packet: &ItemPacket) -> Receipt {
        let click = self.click;
        let Some(item) = click.item(items) else { return Receipt::Retire };
        let matches_pick = packet.item_id == click.id && packet.action == ItemAction::RemoveFromContainer;
        let local = packet.opcode == ITEM_OWNED
            && packet.owner.is_some_and(|owner| owner.unit_type == 0 && owner.unit_id == click.player);
        let consumed = packet.item.flags.is_some_and(|flags| flags.has(ItemFlags::REMOVED_FROM_CONTAINER));
        if self.written && opened == Some(click.opened) && cursor == Cursor::Empty
            && matches_pick && local && !consumed && packet.item.flags.is_some()
            && packet.item.mode == Some(ItemMode::OnCursor)
            && matches!(packet.item.location, Some(ItemLocation::Stored { x, y, page, .. })
                if page.is_none() || (page == Some(InvPage::Stash) && [x, y] == click.cell))
            && item.place == Place::Cursor
        {
            return Receipt::Forward;
        }
        if opened == Some(click.opened) && click.still_stored(items) && !consumed {
            if matches_pick { Receipt::Wait } else { Receipt::Forward }
        } else {
            Receipt::Retire
        }
    }

    pub(super) fn keep_stored_fact(self, items: &LiveItems, packet: &ItemPacket) -> bool {
        packet.item_id == self.click.id && packet.action == ItemAction::RemoveFromContainer
            && packet.item.mode.is_none() && packet.item.location.is_none()
            && packet.owner.is_some_and(|owner| owner.unit_type == 0 && owner.unit_id == self.click.player)
            && items.get(packet.item_id).is_some_and(|item| matches!(item.place, Place::Stash { .. }) && items.is_local(item))
    }

    pub(super) fn names(self, id: ItemGuid) -> bool {
        self.click.id == id.0
    }
}
