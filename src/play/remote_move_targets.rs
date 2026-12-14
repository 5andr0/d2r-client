//! Confirmed non-player targets for the remote player's 0x10 movement.

use d2_gs::d2gs::Position;
use d2_gs::merchant::{UNIT_ITEM, UNIT_MONSTER};

use super::movement::others::{MoveTargetSample, OthersTracker};
use crate::live_items::{Holder, LiveItems, Place};
use crate::monsters::MonsterRegistry;

/// Resolve against the owners after they have applied this event. The tracker
/// validates the same incarnation on later events and consumes a missing lookup.
pub(super) fn resolve(
    players: &mut OthersTracker,
    monsters: &MonsterRegistry,
    items: &LiveItems,
    now: u64,
) {
    players.resolve_unit_move_targets(now, &|target| match target.unit_type {
        UNIT_MONSTER => {
            let unit = monsters.get(target.id)?;
            Some(MoveTargetSample {
                generation: unit.spawn,
                point: unit.position,
            })
        }
        UNIT_ITEM => {
            let item = items.get(target.id.0)?;
            let (Holder::World, Place::Ground { x, y }) = (item.holder, item.place) else {
                return None;
            };
            Some(MoveTargetSample {
                generation: item.spawn,
                point: Position { x, y },
            })
        }
        _ => None,
    });
}
