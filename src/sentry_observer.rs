//! Ordered, post-reduction admission for ordinary shots by confirmed local sentries.
//! Keep one observer per connection and call it once per received world event.

use crate::world::ClientWorld;
use d2_gs::d2gs::{Position, WorldEvent};
use d2_gs::hirelings::PetPacket;
use d2_gs::monsters::{ServerUnitId, UNIT_MONSTER, UnitRef};
use d2_gs::skill_casts::CastPacket;
use std::collections::HashMap;
use std::sync::Arc;

#[cfg(test)]
mod controls;

const ASSASSIN_TRAP: u8 = 17;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Family {
    ChargedBolt,
    Lightning,
    Death,
}

impl Family {
    fn from_class(class: u16, row: &str) -> Option<Self> {
        match class {
            411 if row.eq_ignore_ascii_case("chargeboltsentry") => Some(Self::ChargedBolt),
            412 if row.eq_ignore_ascii_case("lightningsentry") => Some(Self::Lightning),
            416 if row.eq_ignore_ascii_case("deathsentry") => Some(Self::Death),
            _ => None,
        }
    }

    pub fn shot(self) -> u16 {
        match self {
            Self::ChargedBolt => 306,
            Self::Lightning => 313,
            Self::Death => 324,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Body {
    pub id: ServerUnitId,
    pub spawn: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OwnedSentry {
    pub owner: u32,
    pub owner_generation: u64,
    pub body: Body,
    pub family: Family,
}

impl OwnedSentry {
    fn reduced(world: &ClientWorld, id: ServerUnitId) -> Option<Self> {
        let owner = world.player_id?;
        let owner_generation = world.hud.skill_owner?.generation_for(owner)?;
        let unit = world.monsters.get(id)?;
        if !unit.alive() || unit.life.0 == 0 {
            return None;
        }
        let class = unit.class.class.0;
        let family = Family::from_class(class, unit.class.id.as_deref()?)?;
        world
            .pets
            .entries()
            .iter()
            .any(|entry| {
                entry.pet == id.0
                    && entry.owner == owner
                    && entry.pet_type == ASSASSIN_TRAP
                    && entry.monster_class == class
            })
            .then_some(Self {
                owner,
                owner_generation,
                body: Body {
                    id,
                    spawn: unit.spawn,
                },
                family,
            })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Aim {
    Point(Position),
    Unit {
        target: UnitRef,
        monster_spawn: Option<u32>,
    },
}

impl Aim {
    /// A later body with the target GUID cannot supply the original monster aim.
    pub fn matches_drawn_monster(self, world: &ClientWorld, drawn: Body) -> bool {
        matches!(self, Self::Unit { target, monster_spawn: Some(spawn) }
            if target.unit_type == UNIT_MONSTER && target.id == drawn.id && spawn == drawn.spawn
                && world.monsters.get(drawn.id).is_some_and(|unit| unit.spawn == spawn))
    }
}

#[derive(Debug)]
pub struct ArmedShot {
    pub sentry: OwnedSentry,
    pub level: u8,
    pub aim: Aim,
}

struct Binding {
    sentry: OwnedSentry,
    armed: Option<Arc<ArmedShot>>,
}

#[derive(Default)]
pub struct SentryObserver {
    owned: HashMap<ServerUnitId, Binding>,
    unloading: bool,
}

impl SentryObserver {
    pub fn after_reduce(
        &mut self,
        world: &ClientWorld,
        event: &WorldEvent,
    ) -> Option<Arc<ArmedShot>> {
        match event {
            WorldEvent::UnloadComplete | WorldEvent::ActLoaded { .. } => {
                self.owned.clear();
                self.unloading = matches!(event, WorldEvent::UnloadComplete);
            }
            _ if self.unloading => {}
            WorldEvent::PlayerAssigned { .. } => {
                self.owned.retain(|_, binding| {
                    let sentry = binding.sentry;
                    world.player_id == Some(sentry.owner)
                        && world
                            .hud
                            .skill_owner
                            .and_then(|owner| owner.generation_for(sentry.owner))
                            == Some(sentry.owner_generation)
                });
            }
            WorldEvent::Pet(PetPacket::Update {
                added,
                pet,
                owner,
                pet_type,
                monster_class,
            }) => {
                let id = ServerUnitId(*pet);
                let proof =
                    (*added && *pet_type == ASSASSIN_TRAP && Some(*owner) == world.player_id)
                        .then(|| world.monsters.get(id))
                        .flatten()
                        .filter(|unit| unit.class.class.0 == *monster_class)
                        .and_then(|_| OwnedSentry::reduced(world, id));
                match proof {
                    Some(sentry) if self.owned.get(&id).is_some_and(|b| b.sentry == sentry) => {}
                    Some(sentry) => {
                        self.owned.insert(
                            id,
                            Binding {
                                sentry,
                                armed: None,
                            },
                        );
                    }
                    None => {
                        self.owned.remove(&id);
                    }
                }
            }
            WorldEvent::Pet(PetPacket::Hireling(named)) => {
                self.revalidate(world, ServerUnitId(named.pet))
            }
            WorldEvent::Monster(packet) if packet.is_monster() => {
                self.revalidate(world, packet.unit_id())
            }
            WorldEvent::Cast(CastPacket::UnitHit {
                unit_type: UNIT_MONSTER,
                unit_id,
                ..
            }) => {
                self.revalidate(world, ServerUnitId(*unit_id));
            }
            WorldEvent::Cast(cast) => return self.arm(world, cast),
            _ => {}
        }
        None
    }

    fn revalidate(&mut self, world: &ClientWorld, id: ServerUnitId) {
        if self
            .owned
            .get(&id)
            .is_some_and(|b| Some(b.sentry) != OwnedSentry::reduced(world, id))
        {
            self.owned.remove(&id);
        }
    }

    fn arm(&mut self, world: &ClientWorld, cast: &CastPacket) -> Option<Arc<ArmedShot>> {
        let (id, skill, level, aim) = match *cast {
            CastPacket::OnUnit {
                queued: false,
                unit_type: UNIT_MONSTER,
                unit_id,
                skill,
                level,
                target_type,
                target_id,
                item_effect: 0,
            } => {
                let target = UnitRef {
                    unit_type: target_type,
                    id: ServerUnitId(target_id),
                };
                let monster_spawn = if target_type == UNIT_MONSTER {
                    world.monsters.get(target.id).map(|unit| unit.spawn)
                } else {
                    None
                };
                (
                    unit_id,
                    u32::from(skill),
                    level,
                    Aim::Unit {
                        target,
                        monster_spawn,
                    },
                )
            }
            CastPacket::AtPoint {
                queued: false,
                unit_type: UNIT_MONSTER,
                unit_id,
                skill,
                level,
                x,
                y,
                item_effect: 0,
            } => (unit_id, skill, level, Aim::Point(Position { x, y })),
            _ => return None,
        };
        let binding = self.owned.get_mut(&ServerUnitId(id))?;
        let sentry = binding.sentry;
        if level == 0 || Some(sentry) != OwnedSentry::reduced(world, sentry.body.id) {
            return None;
        }
        if sentry.family == Family::Death && skill == 312 {
            // A confirmed switch to the corpse action supersedes a pending lightning pose.
            binding.armed = None;
            return None;
        }
        if skill != u32::from(sentry.family.shot()) {
            return None;
        }
        let action = Arc::new(ArmedShot { sentry, level, aim });
        binding.armed = Some(Arc::clone(&action));
        Some(action)
    }

    /// Single-use handoff for a caller that independently established the drawn actor
    /// in this scene. The handoff conveys no pose sample, clock or projectile evidence.
    pub fn take_for_drawn_actor(
        &mut self,
        world: &ClientWorld,
        drawn: Body,
        action: &Arc<ArmedShot>,
    ) -> bool {
        let Some(binding) = self.owned.get_mut(&drawn.id) else {
            return false;
        };
        if drawn != binding.sentry.body
            || Some(binding.sentry) != OwnedSentry::reduced(world, drawn.id)
            || !binding
                .armed
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, action))
        {
            return false;
        }
        binding.armed = None;
        true
    }
}
