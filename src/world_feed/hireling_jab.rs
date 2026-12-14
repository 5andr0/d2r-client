use std::collections::BTreeMap;

use d2_gs::d2gs::WorldEvent;
use d2_gs::hirelings::PetPacket;
use d2_gs::monsters::{mode, MonsterPacket, ServerUnitId, UNIT_MONSTER};
use d2_gs::skill_casts::CastPacket;

use crate::monster_view::{ActorKey, ActorSync, HirelingJab};
use crate::monsters::{ACT2_HIRELING, HIRELING_JAB, MonsterUnit};
use crate::world::ClientWorld;

#[derive(Debug, Default)]
pub(super) struct HirelingJabFeed {
    pub(super) active: BTreeMap<ActorKey, HirelingJab>,
    revision: u64,
}

impl HirelingJabFeed {
    pub(super) fn clear(&mut self) {
        self.active.clear();
    }

    pub(super) fn observe(&mut self, event: &WorldEvent, world: &ClientWorld, actors: &mut ActorSync, now_ms: u64) {
        match event {
            WorldEvent::Cast(CastPacket::OnUnit {
                queued: false, unit_type: UNIT_MONSTER, unit_id, skill: HIRELING_JAB,
                target_type: UNIT_MONSTER, target_id, ..
            }) => self.start(world, actors, ServerUnitId(*unit_id), ServerUnitId(*target_id), now_ms),
            WorldEvent::Position { unit_type: UNIT_MONSTER, id, .. } if !self.active.is_empty() => {
                if let Some(unit) = world.monsters.get(ServerUnitId(*id)) {
                    let key = actor_key(unit);
                    if crate::monster_view::merc_teleport_place_on() {
                        self.active.remove(&key);
                    } else if let Some(jab) = self.active.get_mut(&key) {
                        jab.root = subtile(unit);
                    }
                }
            }
            WorldEvent::Monster(packet) if packet.is_monster() && !self.active.is_empty() => {
                let id = packet.unit_id();
                if matches!(packet, MonsterPacket::Assign(_) | MonsterPacket::Removed { .. }) {
                    self.active.retain(|key, _| key.id != id);
                    // A second reveal for the same owner can make a spawn-only association ambiguous.
                    if world.monsters.get(id).and_then(spawn_owner).is_some() {
                        self.revalidate(world);
                    }
                } else if let Some(unit) = world.monsters.get(id) {
                    let key = actor_key(unit);
                    if self.active.contains_key(&key) && !packet.modes().is_empty() {
                        self.active.remove(&key);
                    }
                }
            }
            WorldEvent::Pet(PetPacket::Update { .. } | PetPacket::Hireling(_)) => self.revalidate(world),
            WorldEvent::UnloadComplete => self.clear(),
            _ => {}
        }
    }

    fn revalidate(&mut self, world: &ClientWorld) {
        self.active.retain(|key, jab| {
            world.monsters.get(key.id).is_some_and(|unit| {
                unit.spawn == key.spawn && hireling_owner(world, unit) == Some(jab.owner)
            })
        });
    }

    fn start(&mut self, world: &ClientWorld, actors: &mut ActorSync, id: ServerUnitId, target: ServerUnitId, now_ms: u64) {
        let Some(caster) = world.monsters.get(id) else { return };
        let Some(owner) = hireling_owner(world, caster) else { return };
        let Some(target) = world.monsters.get(target).filter(|unit| unit.id != id && unit.alive()) else { return };
        let key = actor_key(caster);
        let server = subtile(caster);
        let held = self.active.get(&key).map(|jab| jab.root);
        let root = held.or_else(|| {
            let prev = actors.get(key)?;
            // Even a same-coordinate placement supersedes this spawn's previous path.
            if prev.place_rev != caster.place_rev
                || prev.subtile != server
                || !matches!(caster.mode, mode::WALK | mode::RUN)
            {
                return None;
            }
            prev.path.map(|path| path.at(now_ms))
        }).unwrap_or(server);
        actors.observe_jab_start(caster);
        self.revision += 1;
        self.active.insert(key, HirelingJab {
            owner,
            revision: self.revision,
            target: actor_key(target),
            target_position: target.position,
            root,
        });
    }
}

fn spawn_owner(unit: &MonsterUnit) -> Option<u32> {
    Some(unit.unique_info()?.hireling_owner?.0)
}

/// Check the roster for the caster's owner. An observer can also learn the owner from
/// the monster reveal before a pet assignment arrives, as in the hireling view.
fn hireling_owner(world: &ClientWorld, unit: &MonsterUnit) -> Option<u32> {
    if !unit.alive() || unit.class.class.0 != ACT2_HIRELING || unit.class.id.as_deref() != Some("act2hire") {
        return None;
    }
    let id = unit.id.0;
    let revealed = spawn_owner(unit);
    if let Some(pet) = world.pets.entries().iter().find(|pet| pet.pet == id) {
        let assigned = world.pets.local_hireling(pet.owner)?.entry;
        return (assigned.pet == id && assigned.monster_class == ACT2_HIRELING
            && revealed.is_none_or(|owner| owner == pet.owner)).then_some(pet.owner);
    }
    let owner = revealed?;
    if !world.pets.allows_hireling_owner_fallback(owner, id) {
        return None;
    }
    let ambiguous = world.monsters.units().any(|other| {
        other.id != unit.id && other.alive() && spawn_owner(other) == Some(owner)
            && world.pets.allows_hireling_owner_fallback(owner, other.id.0)
    });
    (!ambiguous).then_some(owner)
}

fn actor_key(unit: &MonsterUnit) -> ActorKey {
    ActorKey { id: unit.id, spawn: unit.spawn }
}

fn subtile(unit: &MonsterUnit) -> [f32; 2] {
    [f32::from(unit.position.x), f32::from(unit.position.y)]
}
