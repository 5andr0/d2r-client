//! Two negotiated observers of the same monster. All masks are independent server
//! inputs. No inventory, skill, or resistance calculation supplies an expected bit.
use super::{Wire, checked_caps};
use crate::wire::{Facts, RAW_OPCODES};
use crate::world::ClientWorld;
use d2_gs::d2gs::{WorldEvent, decode_world_typed};
use d2_gs::d2r::{
    self, ALL_CAPABILITIES, CAP_HIRELING_SPEEDS, CAP_MONSTER_STATUS, Event, HIRELING_SPEEDS,
    MONSTER_STATUS, Profile,
};
use d2_gs::monsters::ServerUnitId;

mod e1_replacements;
mod native_e0_emitter;
mod warlock_level_tests;

const ID: u32 = 0xf123_4567;
const ASSIGN: [u8; 14] = [0xac, 0x67, 0x45, 0x23, 0xf1, 0, 0, 121, 0, 133, 0, 128, 14, 1];
const REMOVE: [u8; 6] = [0x0a, 1, 0x67, 0x45, 0x23, 0xf1];
const FULL: [u8; 7] = [0xe3, 0x67, 0x45, 0x23, 0xf1, 91, 0x3f];
const FIRE_BROKEN: [u8; 7] = [0xe3, 0x67, 0x45, 0x23, 0xf1, 91, 0x3b];
const COLD_BROKEN: [u8; 7] = [0xe3, 0x67, 0x45, 0x23, 0xf1, 91, 0x2f];
const NO_IMMUNITIES: [u8; 7] = [0xe3, 0x67, 0x45, 0x23, 0xf1, 91, 0];

struct Observer {
    profile: Profile,
    world: ClientWorld,
    wire: Wire,
}

impl Observer {
    fn new(name: &str, build: u32) -> Self {
        let profile = Profile::new(build, ALL_CAPABILITIES);
        let selection = profile.select(&profile.hello().unwrap()).unwrap();
        let (reply, accepted) = profile.answer(&selection).unwrap();
        assert!(accepted);
        profile.accepted(&reply).unwrap();
        Self { profile, world: ClientWorld::new(name), wire: Wire::new() }
    }

    // Supply the same Other tag as Session, keeping the negotiated profile local
    // to this observer. Forward complete frames only, including raw 0x0A cleanup.
    fn receive(&mut self, stream: &[u8]) -> usize {
        let (event, len) = if let Some(
            op @ (super::WARLOCK_STATE
            | super::WARLOCK_SUCCESS
            | MONSTER_STATUS
            | HIRELING_SPEEDS),
        ) = stream.first().copied()
        {
            let Some(len) = d2r::frame_len(stream).unwrap() else { return 0 };
            (WorldEvent::Other(op), len)
        } else {
            decode_world_typed(stream).unwrap().unwrap()
        };
        let raw = &stream[..len];
        self.world.apply(&event);
        self.wire.observe_native(&event, raw, checked_caps(self.profile.capabilities), &self.world.monsters, |_| {
            panic!("unexpected zone update")
        });
        if RAW_OPCODES.contains(&raw[0]) {
            let _ = self.wire.on_frame(raw, &Facts { world: &self.world, now_ms: 0 });
        }
        len
    }

    fn receive_frame(&mut self, frame: &[u8]) {
        assert_eq!(self.receive(frame), frame.len());
    }

    fn spawn(&self) -> u32 {
        self.world.monsters.get(ServerUnitId(ID)).unwrap().spawn
    }

    fn status(&mut self) -> Option<(u32, u8, u8)> {
        self.wire.publish_current().native.monster_status.get(&ID).map(|s| (s.spawn, s.level, s.immunities))
    }

    fn hireling_speeds(&mut self) -> Option<(u32, u8, u8)> {
        self.wire
            .publish_current()
            .native
            .hireling_speeds
            .get(&ID)
            .map(|s| (s.spawn, s.attack_speed, s.cast_speed))
    }
}

#[test]
fn native_e7_hireling_speeds_split_coalesced_and_removal() {
    assert_eq!((HIRELING_SPEEDS, CAP_HIRELING_SPEEDS), (0xe7, 128));
    assert_ne!(ALL_CAPABILITIES & CAP_HIRELING_SPEEDS, 0);
    let first_ev = Event::HirelingSpeeds { unit_id: ID, attack_speed: 142, cast_speed: 0 };
    let second_ev = Event::HirelingSpeeds { unit_id: ID, attack_speed: 117, cast_speed: 150 };
    let first_bytes = first_ev.encode().unwrap();
    let second_bytes = second_ev.encode().unwrap();
    assert_eq!(first_bytes.len(), 7);
    assert_eq!(second_bytes.len(), 7);

    let mut observer = Observer::new("Ash", 95032);
    observer.receive_frame(&ASSIGN);
    let spawn = observer.spawn();
    for cut in 1..first_bytes.len() {
        assert_eq!(observer.receive(&first_bytes[..cut]), 0);
        assert_eq!(observer.hireling_speeds(), None);
    }
    let stream = [first_bytes.as_slice(), second_bytes.as_slice(), REMOVE.as_slice()].concat();
    let n1 = observer.receive(&stream);
    assert_eq!(n1, 7);
    assert_eq!(observer.hireling_speeds(), Some((spawn, 142, 0)));
    let n2 = observer.receive(&stream[n1..]);
    assert_eq!(n2, 7);
    assert_eq!(observer.hireling_speeds(), Some((spawn, 117, 150)));
    observer.receive_frame(&stream[n1 + n2..]);
    assert!(observer.world.monsters.get(ServerUnitId(ID)).is_none());
    assert_eq!(observer.hireling_speeds(), None);
}

#[test]
fn native_e3_controls_split_and_coalesced_removal() {
    assert_eq!((MONSTER_STATUS, CAP_MONSTER_STATUS), (0xe3, 16));
    assert_ne!(ALL_CAPABILITIES & CAP_MONSTER_STATUS, 0);
    let event = Event::MonsterStatus { unit_id: ID, level: 91, immunities: 0x3f };
    assert_eq!(event.encode().unwrap(), FULL);
    let mut observer = Observer::new("Ash", 93847);
    observer.receive_frame(&ASSIGN);
    let spawn = observer.spawn();
    for cut in 1..FULL.len() {
        assert_eq!(observer.receive(&FULL[..cut]), 0);
        assert_eq!(observer.status(), None);
    }
    let stream = [FULL.as_slice(), NO_IMMUNITIES.as_slice(), REMOVE.as_slice()].concat();
    let first = observer.receive(&stream);
    assert_eq!(first, 7);
    assert_eq!(observer.status(), Some((spawn, 91, 0x3f)));
    let second = observer.receive(&stream[first..]);
    assert_eq!(second, 7);
    assert_eq!(observer.status(), Some((spawn, 91, 0)));
    observer.receive_frame(&stream[first + second..]);
    assert!(observer.world.monsters.get(ServerUnitId(ID)).is_none());
    assert_eq!(observer.status(), None);
}

#[test]
fn native_e3_controls_sunder_perspectives_follow_visibility_independently() {
    let mut fire = Observer::new("Ember", 95032);
    let mut cold = Observer::new("Frost", 95032);
    fire.receive_frame(&ASSIGN);
    fire.receive_frame(&FIRE_BROKEN);
    let first = fire.spawn();
    assert_eq!(fire.status(), Some((first, 91, 0x3b)));

    // The second observer enters later. An early report cannot seed its assignment.
    cold.receive_frame(&FULL);
    assert_eq!(cold.status(), None);
    cold.receive_frame(&ASSIGN);
    assert_eq!(cold.status(), None);
    cold.receive_frame(&COLD_BROKEN);
    let other = cold.spawn();
    assert_eq!(cold.status(), Some((other, 91, 0x2f)));
    assert_eq!(fire.status(), Some((first, 91, 0x3b)));

    fire.receive_frame(&FULL);
    assert_eq!(fire.status(), Some((first, 91, 0x3f)));
    fire.receive_frame(&REMOVE);
    fire.receive_frame(&FIRE_BROKEN);
    assert_eq!(fire.status(), None);
    fire.receive_frame(&ASSIGN);
    let next = fire.spawn();
    assert_ne!(first, next);
    assert_eq!(fire.status(), None);
    assert_eq!(cold.status(), Some((other, 91, 0x2f)));

    fire.receive_frame(&NO_IMMUNITIES);
    cold.receive_frame(&[0x05]); // UnloadComplete affects only this observer.
    assert_eq!(cold.status(), None);
    assert_eq!(fire.status(), Some((next, 91, 0)));
}

mod enemy_status;
mod sunder_rolled;
mod sunder_variants;
