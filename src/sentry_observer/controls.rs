use crate::monsters::MonsterRegistry;
use crate::sentry_observer::{Aim, ArmedShot, Body, Family, SentryObserver};
use crate::world::ClientWorld;
use d2r_assets::monster_catalog::{MONSTATS, MonsterCatalog, MonsterFiles};
use d2_gs::d2gs::{Position, WorldEvent, decode_world_typed};
use d2_gs::monsters::{ServerUnitId, UNIT_MONSTER, UnitRef};
use d2_gs::skill_casts::CastPacket;
use std::sync::Arc;

const OWNER: u32 = 8;
const PET: u32 = 0x8123_4567;
const TARGET: u32 = 39;
const FAMILIES: [(u16, u16, Family, u16); 3] = [
    (261, 411, Family::ChargedBolt, 306),
    (271, 412, Family::Lightning, 313),
    (276, 416, Family::Death, 324),
];

struct Rows;

impl MonsterFiles for Rows {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        (path == MONSTATS)
            .then(|| {
                b"Id\t*hcIdx\nchargeboltsentry\t411\nlightningsentry\t412\ndeathsentry\t416\n"
                    .to_vec()
            })
            .ok_or_else(|| path.to_owned())
    }

    fn contains(&self, _: &str) -> bool {
        false
    }
}

fn assignment(id: u32, class: u8) -> Vec<u8> {
    let mut wire = vec![0; 26];
    wire[0] = 0x59;
    wire[1..5].copy_from_slice(&id.to_le_bytes());
    wire[5] = class;
    wire[6..10].copy_from_slice(b"Sage");
    wire
}

fn body(id: u32, class: u16) -> Vec<u8> {
    let mut wire = vec![0xac];
    wire.extend(id.to_le_bytes());
    wire.extend(class.to_le_bytes());
    wire.extend([10, 0, 20, 0, 128, 14, 1]);
    wire
}

fn pet(id: u32, added: bool, owner: u32, pet_type: u8, class: u16) -> Vec<u8> {
    let mut wire = vec![0x7a, u8::from(added), pet_type];
    wire.extend(class.to_le_bytes());
    wire.extend(owner.to_le_bytes());
    wire.extend(id.to_le_bytes());
    wire
}

fn add(class: u16) -> Vec<u8> {
    pet(PET, true, OWNER, 17, class)
}

fn remove(kind: u8) -> Vec<u8> {
    let mut wire = vec![0x0a, kind];
    wire.extend(PET.to_le_bytes());
    wire
}

fn point(skill: u32) -> CastPacket {
    CastPacket::AtPoint {
        queued: false,
        unit_type: UNIT_MONSTER,
        unit_id: PET,
        skill,
        level: 4,
        x: 410,
        y: 520,
        item_effect: 0,
    }
}

fn unit(skill: u16, queued: bool, target_type: u8) -> CastPacket {
    CastPacket::OnUnit {
        queued,
        unit_type: UNIT_MONSTER,
        unit_id: PET,
        skill,
        level: 4,
        target_type,
        target_id: TARGET,
        item_effect: 0,
    }
}

struct Stream {
    world: ClientWorld,
    observer: SentryObserver,
}

impl Stream {
    fn new() -> Self {
        let mut world = ClientWorld::new("Sage");
        world.monsters = MonsterRegistry::new(Some(Arc::new(MonsterCatalog::load(&Rows, "enUS"))));
        let mut stream = Self {
            world,
            observer: SentryObserver::default(),
        };
        stream.silent(&assignment(OWNER, 6));
        assert_eq!(stream.world.player_id, Some(OWNER));
        stream
    }

    fn bound(class: u16) -> Self {
        let mut stream = Self::new();
        stream.silent(&body(PET, class));
        stream.silent(&add(class));
        stream
    }

    fn receive(&mut self, wire: &[u8]) -> Option<Arc<ArmedShot>> {
        let (event, used) = decode_world_typed(wire).unwrap().unwrap();
        assert_eq!(used, wire.len());
        assert!(matches!(
            event,
            WorldEvent::PlayerAssigned { .. }
                | WorldEvent::ActLoaded { .. }
                | WorldEvent::UnloadComplete
                | WorldEvent::Pet(_)
                | WorldEvent::Monster(_)
                | WorldEvent::Cast(_)
        ));
        self.world.apply(&event);
        self.observer.after_reduce(&self.world, &event)
    }

    fn silent(&mut self, wire: &[u8]) {
        assert!(self.receive(wire).is_none());
    }
    fn arm(&mut self, skill: u32) -> Arc<ArmedShot> {
        self.receive(&point(skill).encode()).unwrap()
    }
    fn key(&self, id: u32) -> Body {
        let unit = self.world.monsters.get(ServerUnitId(id)).unwrap();
        Body {
            id: unit.id,
            spawn: unit.spawn,
        }
    }
    fn take(&mut self, key: Body, action: &Arc<ArmedShot>) -> bool {
        self.observer.take_for_drawn_actor(&self.world, key, action)
    }
}

#[test]
fn all_placements_require_their_owned_body_and_publish_one_typed_action_per_ordinary_cast() {
    for (placement, class, family, shot) in FAMILIES {
        let mut s = Stream::bound(class);
        s.silent(&body(TARGET, 0));
        let placement_echo = CastPacket::AtPoint {
            queued: false,
            unit_type: 0,
            unit_id: OWNER,
            skill: placement.into(),
            level: 4,
            x: 410,
            y: 520,
            item_effect: 0,
        };
        s.silent(&placement_echo.encode());
        let key = s.key(PET);
        let target = s.key(TARGET);
        let before = s.world.hud.clone();
        for (wire, aim) in [
            (
                unit(shot, false, 1).encode(),
                Aim::Unit {
                    target: UnitRef {
                        unit_type: 1,
                        id: target.id,
                    },
                    monster_spawn: Some(target.spawn),
                },
            ),
            (
                point(shot.into()).encode(),
                Aim::Point(Position { x: 410, y: 520 }),
            ),
        ] {
            let action = s.receive(&wire).unwrap();
            assert_eq!(
                (
                    action.sentry.owner,
                    action.sentry.owner_generation,
                    action.sentry.body
                ),
                (OWNER, 1, key)
            );
            assert_eq!(
                (
                    action.sentry.family,
                    action.sentry.family.shot(),
                    action.level,
                    action.aim
                ),
                (family, shot, 4, aim)
            );
            assert!(s.take(key, &action));
            assert!(!s.take(key, &action));
        }
        assert_eq!(s.world.hud, before);
    }
}

#[test]
fn early_add_and_reused_guid_each_need_new_ownership_proof() {
    for (_, class, _, shot) in FAMILIES {
        let mut s = Stream::new();
        s.silent(&add(class));
        s.silent(&body(PET, class));
        assert_eq!(s.world.pets.entries().len(), 1);
        s.silent(&point(shot.into()).encode());
        s.silent(&add(class));
        let old = s.arm(shot.into());
        s.silent(&body(PET, class));
        let new_body = s.key(PET);
        assert!(new_body.spawn > old.sentry.body.spawn);
        s.silent(&point(shot.into()).encode());
        s.silent(&add(class));
        let current = s.arm(shot.into());
        assert!(!s.take(new_body, &old));
        assert!(!s.take(old.sentry.body, &current));
        s.silent(&add(class));
        assert!(s.take(new_body, &current));
    }
}

#[test]
fn rival_owner_wrong_type_class_and_local_assignment_replacement_revoke_the_action() {
    let mut s = Stream::bound(411);
    let key = s.key(PET);
    for packet in [
        pet(PET, true, 9, 17, 411),
        pet(PET, true, OWNER, 7, 411),
        add(412),
    ] {
        let before = s.arm(306);
        s.silent(&packet);
        assert!(!s.take(key, &before));
        s.silent(&point(306).encode());
        s.silent(&add(411));
    }
    let before = s.arm(306);
    s.silent(&assignment(9, 6)); // A matching-name corpse does not replace the local assignment.
    assert!(s.take(key, &before));
    let old = s.arm(306);
    s.silent(&assignment(OWNER, 5));
    s.silent(&point(306).encode());
    s.silent(&add(411));
    let current = s.arm(306);
    assert_eq!(
        current.sentry.owner_generation,
        old.sentry.owner_generation + 1
    );
    assert!(!s.take(key, &old));
    assert!(s.take(key, &current));
}

#[test]
fn pet_removal_body_removal_and_zero_life_invalidate_before_consumption() {
    let mut s = Stream::bound(412);
    let key = s.key(PET);
    let initial = s.arm(313);
    s.silent(&remove(2)); // Same number, other unit type.
    assert!(s.take(key, &initial));
    let old = s.arm(313);
    s.silent(&pet(PET, false, 0, 0, 0));
    s.silent(&point(313).encode());
    s.silent(&add(412));
    assert!(!s.take(key, &old));
    let old = s.arm(313);
    s.silent(&remove(1));
    assert!(s.world.monsters.get(key.id).is_none());
    s.silent(&point(313).encode());
    s.silent(&body(PET, 412));
    s.silent(&point(313).encode());
    s.silent(&add(412));
    let current = s.arm(313);
    assert!(!s.take(current.sentry.body, &old));
    s.silent(
        &CastPacket::UnitHit {
            unit_type: 1,
            unit_id: PET,
            message: 19,
            hit_class: 0,
            life: 0,
        }
        .encode(),
    );
    assert_eq!(s.world.monsters.get(key.id).unwrap().life.0, 0);
    s.silent(&add(412));
    s.silent(&point(313).encode());
    assert!(!s.take(current.sentry.body, &current));
}

#[test]
fn unload_and_act_load_drop_bindings_even_while_the_pet_list_survives() {
    let mut s = Stream::bound(416);
    let old = s.arm(324);
    s.silent(&[0x05]);
    assert_eq!(s.key(PET), old.sentry.body);
    s.silent(&add(416));
    s.silent(&point(324).encode());
    assert!(!s.take(old.sentry.body, &old));
    let act = [0x03, 1, 1, 2, 3, 4, 40, 0, 5, 6, 7, 8];
    s.silent(&act);
    assert!(s.world.monsters.get(ServerUnitId(PET)).is_none());
    assert_eq!(s.world.pets.entries().len(), 1);
    s.silent(&body(PET, 416));
    s.silent(&point(324).encode());
    s.silent(&add(416));
    let current = s.arm(324);
    assert!(!s.take(old.sentry.body, &current));
    s.silent(&act); // Direct load without a preceding unload.
    s.silent(&body(PET, 416));
    s.silent(&point(324).encode());
    assert!(!s.take(s.key(PET), &current));
}

#[test]
fn queued_invalid_and_corpse_inputs_do_not_publish_lightning() {
    let mut s = Stream::bound(416);
    let key = s.key(PET);
    let first = s.arm(324);
    for (queued, kind, skill, level, item) in [
        (true, 1, 324, 4, 0),
        (true, 1, 312, 4, 0),
        (false, 0, 324, 4, 0),
        (false, 1, 313, 4, 0),
        (false, 1, 0x1_0144, 4, 0),
        (false, 1, 324, 0, 0),
        (false, 1, 324, 4, 1),
    ] {
        s.silent(
            &CastPacket::AtPoint {
                queued,
                unit_type: kind,
                unit_id: PET,
                skill,
                level,
                x: 7,
                y: 8,
                item_effect: item,
            }
            .encode(),
        );
    }
    s.silent(&unit(324, true, 1).encode());
    assert!(s.take(key, &first));
    let shot = s.arm(324);
    s.silent(&unit(312, false, 1).encode());
    assert!(!s.take(key, &shot));
    let latest = s.arm(324);
    let next = s.arm(324);
    assert!(!s.take(key, &latest));
    assert!(s.take(key, &next));
}

#[test]
fn a_unit_aim_cannot_acquire_a_later_monster_with_the_same_number() {
    let mut s = Stream::bound(411);
    let absent = s.receive(&unit(306, false, 1).encode()).unwrap();
    s.silent(&body(TARGET, 0));
    let old = s.key(TARGET);
    assert!(!absent.aim.matches_drawn_monster(&s.world, old));
    let known = s.receive(&unit(306, false, 1).encode()).unwrap();
    assert!(known.aim.matches_drawn_monster(&s.world, old));
    let player = s.receive(&unit(306, false, 0).encode()).unwrap();
    assert!(!player.aim.matches_drawn_monster(&s.world, old));
    s.silent(&body(TARGET, 0));
    assert!(!known.aim.matches_drawn_monster(&s.world, old));
    assert!(!known.aim.matches_drawn_monster(&s.world, s.key(TARGET)));
}

#[test]
fn a_pet_add_refused_by_the_real_roster_cannot_supply_proof() {
    let mut s = Stream::new();
    for id in 0..d2_gs::hirelings::MAX_UNITS as u32 {
        s.silent(&pet(id, true, OWNER, 17, 411));
    }
    s.silent(&body(PET, 411));
    s.silent(&add(411));
    assert!(
        s.world
            .pets
            .entries()
            .iter()
            .all(|entry| entry.pet != PET)
    );
    s.silent(&point(306).encode());
    s.silent(&pet(0, false, 0, 0, 0));
    s.silent(&add(411));
    let accepted = s.arm(306);
    assert!(s.take(s.key(PET), &accepted));
}
