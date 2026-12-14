//! Ally aim on a normal window press.
//!
//! A free mouse press whose hand holds Enchant (52) or Holy Bolt (101) and whose drawn recipient is a living party
//! member of the local party (or the local player's owned pet) becomes one [`FriendlyPointerCast`]. The play side
//! rechecks the world, placement, skill and recipient before it writes the typed unit press.

use crate::casts::{CastPress, FriendlyAim, FriendlyPointerCast, SkillCosts};
use crate::presentation::Snapshot;
use d2_gs::skill_casts::CastHand;

/// The drawn other player of the winning box when its sample carries a confirmed generation.
fn rendered_player(player_pick: Option<u32>, snapshot: &Snapshot) -> Option<&crate::play::movement::others::OtherUnit> {
    let player = player_pick?;
    let (others, _) = super::other_player_frame(snapshot)?;
    let (unit, _) = others.units.iter().find(|(unit, _)| unit.id == player)?;
    (unit.generation != 0).then_some(unit)
}

/// A drawn living party member of the local party, not hostile either way.
pub(super) fn rendered_ally_target(player_pick: Option<u32>, snapshot: &Snapshot) -> Option<FriendlyAim> {
    use crate::play::movement::others::OtherLife;

    let unit = rendered_player(player_pick, snapshot)?;
    (unit.life == OtherLife::Alive && unit.corpse_of.is_none() && snapshot.party.as_ref()?.aim_ally(unit.id))
        .then_some(FriendlyAim::Player { id: unit.id, generation: unit.generation })
}

/// The friendly press of this frame, or None when the ordinary press paths own it.
pub(super) fn pointer_cast(
    press: CastPress,
    snapshot: &Snapshot,
    costs: Option<&SkillCosts>,
    target: Option<FriendlyAim>,
) -> Option<FriendlyPointerCast> {
    if !press.free || press.left_taken {
        return None;
    }
    let (hand, skill, source) = if press.right {
        (CastHand::Right, snapshot.hud.right_skill?, snapshot.hud.right_skill_source)
    } else if press.left && !press.force_move {
        (CastHand::Left, snapshot.hud.left_skill?, snapshot.hud.left_skill_source)
    } else {
        return None;
    };
    let target = target?;
    if source.is_some() || !target.allowed(costs, skill, hand) {
        return None;
    }
    Some(FriendlyPointerCast {
        hand,
        skill,
        target,
        stand: press.shift,
        world: snapshot.world_identity?,
        placement_epoch: snapshot.movement?.placement_epoch,
    })
}
