//! Unit presses only. The server decides whether a mark, sacrifice or binding succeeds.
use super::Network;
use crate::casts::{CastAim, FriendlyAim, UNIT_MONSTER, warlock_unit_skill};
use crate::monster_view::ActorKey;
use crate::skill_requirements::SkillSession;
use crate::wire::native::NativeView;
use crate::world::{ClientWorld, SkillOwner};
use d2_gs::monsters::ServerUnitId;
use d2_gs::skill_casts::CastHand;
use std::collections::HashMap;

#[derive(Default)]
struct Demons {
    present: bool,
    visible: HashMap<ActorKey, SkillOwner>,
}

fn caster(world: &ClientWorld, session: SkillSession) -> Option<(u32, SkillOwner)> {
    let player = world.player_id?;
    (session.allows_class(Some(7)) && world.hud.class == Some(7) && world.skills.player_id() == Some(player))
        .then_some((player, world.hud.skill_owner?))
}

// The demon pet type (20) and binddemon (21) are distinct despite sharing a pool.
// Once a full roster has been published for this owner, an empty replacement
// must also win over a lingering ordinary pet assignment.
fn demons(world: &ClientWorld, native: &NativeView, player: u32, owner: SkillOwner, uses_roster: bool) -> Demons {
    let mut result = Demons::default();
    let pets = world.pets.entries();
    let peer_owns = |id| {
        native
            .warlock_state
            .iter()
            .any(|(&other, state)| other != player && state.minions.iter().any(|m| m.unit_id == id))
    };
    let state = native.warlock_state.get(&player);
    let Some(state) = state.filter(|s| s.owner_id == player) else {
        if !uses_roster && state.is_none() {
            for pet in pets
                .iter()
                .filter(|p| p.owner == player && p.pet_type == 20 && matches!(p.monster_class, 742..=744))
            {
                let Some(unit) = world.monsters.get(ServerUnitId(pet.pet)) else {
                    continue;
                };
                if world.pets.assignment(pet.pet).is_some()
                    && unit.class.class.0 == pet.monster_class
                    && unit.alive()
                    && unit.life.0 > 0
                    && !peer_owns(pet.pet)
                {
                    result.present = true;
                    result.visible.insert(
                        ActorKey {
                            id: ServerUnitId(pet.pet),
                            spawn: unit.spawn,
                        },
                        owner,
                    );
                }
            }
        }
        return result;
    };
    for m in &state.minions {
        if m.bound
            || !matches!((m.skill_id, m.class_id), (373, 742) | (376, 743) | (377, 744))
            || state.minions.iter().filter(|other| other.unit_id == m.unit_id).count() != 1
            || peer_owns(m.unit_id)
            || pets
                .iter()
                .any(|p| p.pet == m.unit_id && (p.owner != player || p.monster_class != m.class_id || p.pet_type != 20))
        {
            continue;
        }
        let id = ServerUnitId(m.unit_id);
        if let Some(unit) = world.monsters.get(id) {
            if unit.class.class.0 != m.class_id || !unit.alive() || unit.life.0 == 0 {
                continue;
            }
            result.visible.insert(ActorKey { id, spawn: unit.spawn }, owner);
        }
        // A roster entry can satisfy requirespettype outside view, but cannot supply a cast position.
        result.present = true;
    }
    result
}

fn eligible(
    world: &ClientWorld,
    native: &NativeView,
    roster: &Demons,
    skill: u16,
    hand: CastHand,
    aim: CastAim,
    selectable: impl FnOnce(ActorKey, bool) -> bool,
) -> bool {
    match (skill, aim) {
        (381, CastAim::Friendly(target)) if hand == CastHand::Right => match target {
            FriendlyAim::WarlockMinion { actor, owner } => roster.visible.get(&actor) == Some(&owner),
            FriendlyAim::OwnedPet { actor, assignment } => {
                roster.visible.contains_key(&actor) && world.pets.assignment(actor.id.0) == Some(assignment)
            }
            FriendlyAim::Player { .. } => false,
        },
        (
            375 | 379 | 382,
            CastAim::Unit {
                unit_type: UNIT_MONSTER,
                unit_id,
            },
        ) => {
            if (skill != 382 && !roster.present)
                || (skill == 382 && hand != CastHand::Right)
                || world.pets.entries().iter().any(|p| p.pet == unit_id)
                || native
                    .warlock_state
                    .values()
                    .any(|state| state.minions.iter().any(|m| m.unit_id == unit_id))
            {
                return false;
            }
            let id = ServerUnitId(unit_id);
            let Some(unit) = world.monsters.get(id) else {
                return false;
            };
            // The life byte cannot establish the server's binding threshold or chance.
            if skill == 382 {
                let class = d2r_assets::monster_catalog::MonsterClassId(u32::from(unit.class.class.0));
                if !world.monsters.catalog().is_some_and(|c| c.titles().is_demon(class)) {
                    return false;
                }
            }
            selectable(ActorKey { id, spawn: unit.spawn }, skill == 379)
        }
        _ => false,
    }
}

impl Network {
    pub(super) fn warlock_unit_skill(&self, hand: CastHand) -> Option<u16> {
        let skill = match hand {
            CastHand::Left => self.world.hud.left_skill,
            CastHand::Right => self.world.hud.right_skill,
        }?;
        warlock_unit_skill(skill).then_some(skill)
    }

    pub(super) fn sync_warlock_targets(&mut self) {
        let visible = if let Some((player, owner)) = caster(&self.world, SkillSession::current()) {
            let view = self.wire.publish();
            // Ordinary assignments already have a separate spawn and assignment fence.
            if view.native.warlock_state.contains_key(&player) {
                self.pointer.uses_warlock_roster(owner, true);
                demons(&self.world, &view.native, player, owner, true).visible
            } else {
                HashMap::new()
            }
        } else {
            HashMap::new()
        };
        self.pointer.set_warlock_minions(visible);
    }

    pub(super) fn warlock_press_allowed(&mut self, skill: u16, hand: CastHand, aim: CastAim) -> bool {
        let Some((player, owner)) = caster(&self.world, SkillSession::current()) else {
            return false;
        };
        if self.casts.row(skill).is_none() {
            return false;
        }
        let view = self.wire.publish();
        let uses_roster = self
            .pointer
            .uses_warlock_roster(owner, view.native.warlock_state.contains_key(&player));
        let roster = demons(&self.world, &view.native, player, owner, uses_roster);
        eligible(&self.world, &view.native, &roster, skill, hand, aim, |key, corpse| {
            self.pointer.cast_position(&self.world, key, corpse).is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::casts::{
        CastFacts, CastGuard, CastPress, HeldPlan, PointerCast, PointerDispatch, PointerHoldKind,
        active_skill_costs,
    };
    use crate::world_pointer::{PointerProducer, owned_pet_cast_target};
    use d2_gs::d2gs::{Position, WorldEvent};
    use d2_gs::d2r::{ALL_CAPABILITIES, REQUIRED_CAPABILITIES, WarlockMinion, WarlockState};
    use d2_gs::monsters::{Life128, MonsterAssign, MonsterClassId, MonsterPacket, mode};
    use d2_gs::skill_packets::{SkillEntry, SkillPacket};
    use std::sync::Arc;

    const ORIGIN: Position = Position { x: 5000, y: 5100 };
    fn player() -> ClientWorld {
        let mut world = ClientWorld::new("Sage");
        world.apply(&WorldEvent::PlayerAssigned {
            id: 1,
            class: 7,
            name: b"Sage".to_vec(),
            position: ORIGIN,
        });
        world.apply(&WorldEvent::Skill(SkillPacket::List {
            unit_id: 1,
            entries: [375, 379, 381, 382].map(|skill| SkillEntry { skill, hard: 1 }).to_vec(),
        }));
        world
    }
    fn spawn(id: u32, class: u16, dead: bool) -> WorldEvent {
        WorldEvent::Monster(MonsterPacket::Assign(MonsterAssign {
            id: ServerUnitId(id),
            class: MonsterClassId(class),
            position: Position { x: 5004, y: 5102 },
            life: Life128(if dead { 0 } else { 64 }),
            bits: vec![if dead { mode::DEAD } else { mode::NEUTRAL }],
        }))
    }
    fn native() -> NativeView {
        let mut view = NativeView::default();
        view.warlock_state.insert(
            1,
            WarlockState {
                owner_id: 1,
                minions: vec![WarlockMinion {
                    unit_id: 27,
                    class_id: 742,
                    skill_id: 373,
                    skill_level: 1,
                    bound: false,
                }],
            },
        );
        view
    }

    #[test]
    fn warlock_guidance_roster_requires_confirmed_caster_and_matching_living_summon() {
        let mut world = player();
        let mut view = native();
        let (id, owner) = caster(&world, SkillSession::new(true, ALL_CAPABILITIES)).unwrap();
        for denied in [
            SkillSession::new(false, ALL_CAPABILITIES),
            SkillSession::new(true, REQUIRED_CAPABILITIES),
        ] {
            assert!(caster(&world, denied).is_none());
        }
        let roster = |world: &ClientWorld, view: &NativeView| demons(world, view, id, owner, true);
        assert!(roster(&world, &view).present);
        assert!(roster(&world, &view).visible.is_empty());
        world.apply(&spawn(27, 742, false));
        let current = roster(&world, &view);
        let actor = *current.visible.keys().next().unwrap();
        let aim = CastAim::Friendly(FriendlyAim::WarlockMinion { actor, owner });
        let consume = |world: &ClientWorld, view: &NativeView| {
            eligible(world, view, &roster(world, view), 381, CastHand::Right, aim, |_, _| {
                true
            })
        };
        assert!(consume(&world, &view));
        view.warlock_state.get_mut(&1).unwrap().minions[0].bound = true;
        assert!(!consume(&world, &view));
        view = native();
        view.warlock_state.get_mut(&1).unwrap().minions[0].skill_id = 376;
        assert!(!consume(&world, &view));
        view = native();
        let mut other = view.warlock_state[&1].clone();
        other.owner_id = 2;
        view.warlock_state.insert(2, other);
        assert!(!consume(&world, &view));
        view = native();
        world.apply(&spawn(27, 742, false));
        assert!(!consume(&world, &view));
        world.apply(&spawn(27, 742, true));
        assert!(!roster(&world, &view).present);
        world.apply(&spawn(27, 743, false));
        assert!(!roster(&world, &view).present);
        world.apply(&spawn(27, 742, false));
        let pet = |owner| {
            WorldEvent::Pet(d2_gs::hirelings::PetPacket::Update {
                added: true,
                pet_type: 20,
                monster_class: 742,
                owner,
                pet: 27,
            })
        };
        world.apply(&pet(1));
        let empty = NativeView::default();
        let ordinary = demons(&world, &empty, id, owner, false);
        let actor = *ordinary.visible.keys().next().unwrap();
        let assignment = world.pets.assignment(27).unwrap();
        let aim = CastAim::Friendly(FriendlyAim::OwnedPet { actor, assignment });
        assert!(eligible(
            &world,
            &empty,
            &ordinary,
            381,
            CastHand::Right,
            aim,
            |_, _| false
        ));
        assert!(!roster(&world, &empty).present);
        world.apply(&pet(2));
        assert!(!roster(&world, &view).present);
    }

    #[test]
    fn installed_warlock_guidance_routes_real_unit_presses_only() {
        d2r_assets::gamefiles::require();
        let mut world = player();
        let mut pointer = PointerProducer::from_active(None);
        let view = native();
        let owner = world.hud.skill_owner.unwrap();
        for event in [
            WorldEvent::ActLoaded {
                act: 0,
                area: 1,
                seed: 3101,
            },
            WorldEvent::WalkVerified {
                position: ORIGIN,
                stamina: 1,
                target_offset: [0, 0],
            },
            spawn(27, 742, false),
            spawn(28, 19, true),
            spawn(29, 19, false),
            spawn(30, 5, false),
        ] {
            world.apply(&event);
            pointer.on_event(&event, &world);
        }
        let key = |id| {
            let id = ServerUnitId(id);
            ActorKey {
                id,
                spawn: world.monsters.get(id).unwrap().spawn,
            }
        };
        let roster = demons(&world, &view, 1, owner, true);
        let town = Arc::new(crate::npc_pick::TownNpcList::default());
        pointer.set_warlock_minions(roster.visible.clone());
        world.hud.right_skill = Some(381);
        let snap = pointer.publish(&world, &town, 1);
        let target = owned_pet_cast_target(&snap, crate::stash_pick::WorldPick::Monster(key(27))).unwrap();
        assert_eq!(target, FriendlyAim::WarlockMinion { actor: key(27), owner });
        assert!(pointer.cast_position(&world, key(27), false).is_none());
        assert!(pointer.warlock_minion_position(&world, key(27), owner).is_some());
        let costs = active_skill_costs().unwrap();
        let mut guard = CastGuard::new(Some(costs.clone()));
        let select = |key, corpse| pointer.cast_position(&world, key, corpse).is_some();
        let unit = |unit_id| CastAim::Unit {
            unit_type: UNIT_MONSTER,
            unit_id,
        };
        for (skill, id, left) in [(375, 29, true), (379, 28, true), (381, 27, false), (382, 29, false)] {
            let row = costs.row(skill).unwrap();
            assert_eq!(
                (row.leftskill, row.target_corpse, row.intown, row.repeat),
                (left, skill == 379, skill == 381, false)
            );
            assert!(!costs.allows_left_ground_hold(skill));
            let press = CastPress {
                free: true,
                right: true,
                ..Default::default()
            };
            let mut cast = PointerCast::press(
                press,
                Some(key(id)),
                Some(ORIGIN),
                Some(skill),
                pointer.identity(),
                None,
            )
            .unwrap();
            cast.capture_corpse_revision(Some(&snap));
            assert!(PointerHoldKind::from_press_with(&cast, true).is_none());
            assert_eq!(
                cast.route(Some(skill), pointer.identity(), |_| false),
                PointerDispatch::Ignore
            );
            if skill == 379 {
                assert_eq!(
                    cast.with_death_revision(None)
                        .route_pointer(Some(skill), &pointer, &world, true),
                    PointerDispatch::Ignore
                );
            }
            let dispatch = cast.route_pointer(Some(skill), &pointer, &world, row.target_corpse);
            let aim = if skill == 381 {
                assert_eq!(dispatch, PointerDispatch::Ignore);
                CastAim::Friendly(target)
            } else {
                assert_eq!(dispatch, PointerDispatch::Cast(unit(id)));
                unit(id)
            };
            let allowed = |aim| eligible(&world, &view, &roster, skill, CastHand::Right, aim, select);
            assert!(allowed(aim));
            assert!(!allowed(CastAim::Point { x: 5004, y: 5102 }));
            assert!(!allowed(unit(27)));
            assert!(!allowed(unit(999)));
            assert_eq!(
                eligible(&world, &view, &Demons::default(), skill, CastHand::Right, aim, select),
                skill == 382
            );
            let unit_at = |kind, id| {
                (kind == UNIT_MONSTER)
                    .then(|| world.monsters.get(ServerUnitId(id)).map(|u| u.position))
                    .flatten()
            };
            let facts = CastFacts {
                player: world.player_id,
                position: Some(ORIGIN),
                left_skill: Some(skill),
                right_skill: Some(skill),
                mana: Some(200),
                skills: &world.skills,
                unit_at: &unit_at,
                in_town: skill == 381,
                granted: &[],
                skill_delay: false,
                charged_hand: [false; 2],
            };
            for (hand, stand, opcode) in [
                (CastHand::Right, false, 0x0d),
                (CastHand::Right, true, 0x0e),
                (CastHand::Left, false, 0x06),
                (CastHand::Left, true, 0x07),
            ] {
                let planned = guard.plan(&facts, hand, aim, stand);
                if hand == CastHand::Left && !left {
                    assert!(planned.is_err());
                    continue;
                }
                assert_eq!(
                    planned.unwrap().command.encode(),
                    [opcode, 1, 0, 0, 0, id as u8, 0, 0, 0]
                );
            }
            assert_eq!(
                guard.plan_held(&facts, CastHand::Right, Some(aim), false, false, 100),
                HeldPlan::Wait
            );
        }
        for (skill, id) in [(375, 28), (379, 29), (381, 29), (382, 30)] {
            assert!(!eligible(
                &world,
                &view,
                &roster,
                skill,
                CastHand::Right,
                unit(id),
                select
            ));
        }
        assert!(!pointer.uses_warlock_roster(owner, false));
        assert!(pointer.uses_warlock_roster(owner, true));
        assert!(pointer.uses_warlock_roster(owner, false));
        pointer.set_warlock_minions(HashMap::new());
        assert!(pointer.warlock_minion_position(&world, key(27), owner).is_none());
        let cleared = pointer.publish(&world, &town, 2);
        assert!(owned_pet_cast_target(&cleared, crate::stash_pick::WorldPick::Monster(key(27))).is_none());
    }
}
