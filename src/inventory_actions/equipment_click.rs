use super::CursorBirth;
use crate::live_items::{LiveItems, Place, PANEL_BODY_LOCS};
use crate::presentation::{Action, Location, WeaponSet};
use d2_gs::item_commands::{BodyLoc, Cursor};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Occupant {
    #[default]
    Empty,
    Worn { id: u32, spawn: u32 },
    Ambiguous,
}

#[derive(Clone, Debug)]
pub struct EquipmentFrame {
    cursor: CursorBirth,
    slots: [Occupant; BodyLoc::Gloves as usize],
    weapon_set: Option<WeaponSet>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EquipmentClick {
    cursor: CursorBirth,
    slot: u8,
    occupant: Occupant,
    weapon_set: Option<WeaponSet>,
}

impl EquipmentFrame {
    pub fn capture(player: Option<u32>, cursor: Cursor, items: &LiveItems, weapon_set: Option<WeaponSet>) -> Option<Self> {
        let cursor = CursorBirth::capture(player?, cursor, items)?;
        let mut slots = [Occupant::Empty; BodyLoc::Gloves as usize];
        for item in items.items() {
            if let Place::Equipped(slot) = item.place
                && PANEL_BODY_LOCS.contains(&slot) && items.is_local(item)
            {
                let current = &mut slots[usize::from(slot - 1)];
                *current = match current {
                    Occupant::Empty => Occupant::Worn { id: item.id, spawn: item.spawn },
                    _ => Occupant::Ambiguous,
                };
            }
        }
        Some(Self { cursor, slots, weapon_set })
    }

    fn click(&self, slot: u8) -> Option<EquipmentClick> {
        let loc = BodyLoc::from_raw(slot.into())?;
        let occupant = *self.slots.get(usize::from(slot.checked_sub(1)?))?;
        if occupant == Occupant::Ambiguous {
            return None;
        }
        let weapon_set = match loc {
            BodyLoc::LeftArm | BodyLoc::RightArm => self.weapon_set,
            _ => None,
        };
        Some(EquipmentClick { cursor: self.cursor, slot, occupant, weapon_set })
    }

    pub fn released(&self, pressed: &Self, item_id: u32, slot: u8, shown: Option<u32>) -> Option<EquipmentClick> {
        let click = self.click(slot)?;
        let occupant = match click.occupant {
            Occupant::Empty => None,
            Occupant::Worn { id, .. } => Some(id),
            Occupant::Ambiguous => return None,
        };
        (click.cursor.id == item_id && shown == occupant && pressed.click(slot) == Some(click)).then_some(click)
    }
}

impl EquipmentClick {
    pub fn admit(self, player: Option<u32>, cursor: Cursor, items: &LiveItems, set: Option<WeaponSet>) -> Option<Action> {
        let current = EquipmentFrame::capture(player, cursor, items, set)?;
        (current.click(self.slot) == Some(self)).then_some(Action::PlaceCursorItem {
            item_id: self.cursor.id, to: Location::Equipment(self.slot),
        })
    }
}
