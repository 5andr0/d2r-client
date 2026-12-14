//! Ally aim (Enchant 52, Holy Bolt 101) on a rendered party member or the local player's owned pet.
//!
//! The window builds a [`FriendlyPointerCast`] from the drawn pick. The client
//! rechecks it against the live world, placement, hand skill and recipient identity before the ordinary cast path
//! writes the typed unit press (0x0D / 0x0E right, 0x06 / 0x07 left, unit type 0 player or 1 monster).

use crate::casts::{CastAim, FriendlyAim, FriendlyPointerCast, UNIT_ITEM, UNIT_MONSTER, UNIT_OBJECT};
use d2_gs::d2gs::Position;
use d2_gs::skill_casts::CastHand;

use super::{Network, movement};

impl Network {
    /// A physical friendly press: dropped unless the hero is alive, the drawn placement is current and the hand still
    /// holds the pressed own skill in the same world.
    pub(super) fn friendly_pointer_cast(&mut self, press: FriendlyPointerCast, now: u64) {
        let (skill, source) = match press.hand {
            CastHand::Left => (self.world.hud.left_skill, self.world.hud.left_skill_source),
            CastHand::Right => (self.world.hud.right_skill, self.world.hud.right_skill_source),
        };
        if self.movement.life == movement::LifeState::Alive
            && self.movement.is_current_placement(press.placement_epoch)
            && press.matches(self.pointer.identity(), skill, source)
        {
            self.cast(press.hand, CastAim::Friendly(press.target), press.stand, now, true);
        }
    }

    /// The cast guard's unit position: a friendly aim resolves only its own recipient through the live party roster
    /// (player) or the current owner assignment (pet); every other aim reads a confirmed monster.
    pub(super) fn cast_unit_at(&self, aim: CastAim, unit_type: u8, id: u32) -> Option<Position> {
        if let CastAim::Friendly(target) = aim {
            if target.unit() != (unit_type, id) {
                return None;
            }
            return match target {
                FriendlyAim::Player { id, generation } => {
                    crate::party_feed::aim_ally_position(&self.world.party, &self.movement.players, id, generation)
                }
                FriendlyAim::OwnedPet { actor, assignment } => self.pointer.owned_pet_cast_position(&self.world, actor, assignment),
                FriendlyAim::WarlockMinion { actor, owner } => self.pointer.warlock_minion_position(&self.world, actor, owner),
            };
        }
        if unit_type == UNIT_ITEM {
            return self.world.items.get(id).and_then(|it| match it.place {
                crate::live_items::Place::Ground { x, y } if it.holder == crate::live_items::Holder::World => {
                    Some(Position { x, y })
                }
                _ => None,
            });
        }
        if unit_type == UNIT_OBJECT && crate::casts::telekinesis_object_on() {
            return self.approach.object_position(id)
                .or_else(|| self.pointer.object_position(id));
        }
        (unit_type == UNIT_MONSTER)
            .then(|| self.world.monsters.get(d2_gs::monsters::ServerUnitId(id)).map(|u| u.position))
            .flatten()
    }
}
