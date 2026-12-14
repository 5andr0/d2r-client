//! Membership, actor identity, state and action are independent observations.
//! ActorSync checks the inputs to presentation, without a renderer.
use super::{Observer, ServerUnitId, expect_hud, observer, roster};
use crate::monster_view::{ActorKey, ActorSync, native_hover_status};
use crate::wire::Facts;
use d2_gs::monsters::mode;
use d2_gs::unit_states::StateMessage;

const OWNER: u32 = 9;
const OLD: u8 = 23;
const NEXT: u8 = 24;

struct Summon {
    skill: u16,
    class: u16,
    icon: &'static str,
    initial: u8,
    action: u8,
    active: u8,
}

impl Summon {
    fn list(&self, id: u8) -> Vec<u8> {
        roster(OWNER, &[(id.into(), self.class, self.skill)])
    }

    fn assign(&self, id: u8, life: u8, pose: u8) -> [u8; 14] {
        let [lo, hi] = self.class.to_le_bytes();
        [0xac, id, 0, 0, 0, lo, hi, 121, 0, 133, 0, life, 14, pose]
    }

    fn arrival(&self, id: u8) -> [u8; 12] {
        [0x69, id, 0, 0, 0, self.action, 121, 0, 133, 0, 0, 0]
    }

    #[track_caller]
    fn membership(&self, obs: &mut Observer, id: u8) {
        let view = obs.wire.publish_current();
        assert_eq!(view.native.warlock_state.len(), 1);
        let state = &view.native.warlock_state[&OWNER];
        assert_eq!(state.owner_id, OWNER);
        let [row] = state.minions.as_slice() else {
            panic!("expected one summon")
        };
        assert_eq!(
            (row.unit_id, row.class_id, row.skill_id),
            (u32::from(id), self.class, self.skill)
        );
        assert!(!row.bound);
        assert!(view.native.warlock_successes.is_empty());
    }
}

// Observer handles world and native packets. Forward the ordinary UnitState
// branch once, including effects, without changing global capabilities.
fn ground(obs: &mut Observer, id: u8) {
    let msg = StateMessage::All {
        unit_type: 1,
        unit_id: id.into(),
        states: vec![(214, None)],
    };
    let bytes = msg.clone().to_server_message(|_| None).unwrap().encode();
    obs.receive_frame(&bytes);
    let (effects, decoded) = obs.wire.on_state_frame(
        &bytes,
        &Facts {
            world: &obs.world,
            now_ms: 0,
        },
    );
    assert_eq!(decoded, Some(msg));
    assert!(
        obs.wire
            .apply_world_effects(&mut obs.world, effects)
            .is_none()
    );
    assert_eq!(obs.wire.states.unreadable, 0);
}

#[track_caller]
fn evidence(obs: &mut Observer, key: ActorKey, state: bool, level: Option<u8>) {
    let view = obs.wire.publish_current();
    let unit = (1, key.id.0);
    assert_eq!(
        view.unit_states
            .iter()
            .any(|(u, states)| *u == unit && states.contains(&214)),
        state
    );
    assert_eq!(
        native_hover_status(key, &view, obs.profile.capabilities),
        level.map(|n| (n, 0))
    );
}

#[track_caller]
fn pose(actors: &ActorSync, key: ActorKey, class: u16, mode: u8, action: Option<u8>) {
    let actor = actors.get(key).unwrap();
    assert_eq!(
        (actor.class.class.0, actor.mode, actor.action),
        (class, mode, action)
    );
}

fn exercise(s: Summon) {
    let mut owner = observer(OWNER);
    let mut peer = observer(10);
    let mut local = ActorSync::new();
    let mut remote = ActorSync::new();
    let status = |id, level| [0xe3, id, 0, 0, 0, level, 0];
    let remove = [0x0a, 1, OLD, 0, 0, 0];

    // Tainted can arrive in S1 before an action byte. Defiler starts neutral.
    owner.receive_frame(&s.assign(OLD, 96, s.initial));
    let old = ActorKey {
        id: ServerUnitId(OLD.into()),
        spawn: 1,
    };
    assert_eq!(local.sync(&owner.world.monsters, 1).spawned, [old]);
    pose(&local, old, s.class, s.initial, None);
    evidence(&mut owner, old, false, None);
    ground(&mut owner, OLD);
    local.sync(&owner.world.monsters, 2);
    pose(&local, old, s.class, s.initial, None);
    evidence(&mut owner, old, true, None);
    owner.receive_frame(&s.arrival(OLD));
    local.sync(&owner.world.monsters, 3);
    pose(&local, old, s.class, s.active, Some(s.action));
    owner.receive_frame(&status(OLD, 57));
    evidence(&mut owner, old, true, Some(57));
    assert!(owner.wire.publish_current().native.warlock_state.is_empty());
    expect_hud(&mut owner, &[]);
    owner.receive_frame(&s.list(OLD));
    s.membership(&mut owner, OLD);
    expect_hud(&mut owner, &[(s.icon, Some(75))]);

    // A foreign roster and a full ground baseline must not replay the
    // owner's action when a late observer receives only a neutral reveal.
    peer.receive_frame(&s.list(OLD));
    s.membership(&mut peer, OLD);
    assert!(remote.sync(&peer.world.monsters, 4).is_empty());
    expect_hud(&mut peer, &[]);
    peer.receive_frame(&s.assign(OLD, 64, mode::NEUTRAL));
    assert_eq!(remote.sync(&peer.world.monsters, 5).spawned, [old]);
    evidence(&mut peer, old, false, None);
    peer.receive_frame(&status(OLD, 57));
    evidence(&mut peer, old, false, Some(57));
    ground(&mut peer, OLD);
    remote.sync(&peer.world.monsters, 6);
    evidence(&mut peer, old, true, Some(57));
    pose(&remote, old, s.class, mode::NEUTRAL, None);
    expect_hud(&mut peer, &[]);

    // Opposite delivery orders. E1 moves the portrait immediately while
    // both actors can remain in view until the old one's own removal.
    let next = ActorKey {
        id: ServerUnitId(NEXT.into()),
        spawn: 1,
    };
    owner.receive_frame(&s.list(NEXT));
    s.membership(&mut owner, NEXT);
    expect_hud(&mut owner, &[(s.icon, None)]);
    local.sync(&owner.world.monsters, 7);
    assert!(local.get(next).is_none());
    pose(&local, old, s.class, s.active, Some(s.action));
    evidence(&mut owner, old, true, Some(57));
    peer.receive_frame(&s.assign(NEXT, 32, mode::NEUTRAL));
    assert_eq!(remote.sync(&peer.world.monsters, 7).spawned, [next]);
    s.membership(&mut peer, OLD);
    evidence(&mut peer, next, false, None);
    // A real mode packet can drive a visible peer actor before the roster changes.
    peer.receive_frame(&s.arrival(NEXT));
    remote.sync(&peer.world.monsters, 8);
    pose(&remote, next, s.class, s.active, Some(s.action));
    evidence(&mut peer, next, false, None);
    s.membership(&mut peer, OLD);
    peer.receive_frame(&s.list(NEXT));
    s.membership(&mut peer, NEXT);
    ground(&mut peer, NEXT);
    remote.sync(&peer.world.monsters, 8);
    pose(&remote, next, s.class, s.active, Some(s.action));
    evidence(&mut peer, next, true, None);
    expect_hud(&mut peer, &[]);

    owner.receive_frame(&s.assign(NEXT, 32, s.initial));
    assert_eq!(local.sync(&owner.world.monsters, 8).spawned, [next]);
    expect_hud(&mut owner, &[(s.icon, Some(25))]);
    owner.receive_frame(&s.arrival(NEXT));
    local.sync(&owner.world.monsters, 9);
    pose(&local, next, s.class, s.active, Some(s.action));
    evidence(&mut owner, next, false, None);
    ground(&mut owner, NEXT);
    owner.receive_frame(&status(NEXT, 58));
    evidence(&mut owner, next, true, Some(58));

    // Recycle the retired ID for the same class. Reports in the gap must
    // seed neither the new actor nor the still-listed replacement.
    owner.receive_frame(&remove);
    assert_eq!(local.sync(&owner.world.monsters, 10).despawned, [old]);
    owner.receive_frame(&s.arrival(OLD));
    owner.receive_frame(&status(OLD, 60));
    ground(&mut owner, OLD);
    evidence(&mut owner, old, false, None);
    owner.receive_frame(&s.assign(OLD, 128, mode::NEUTRAL));
    let reused = ActorKey { spawn: 2, ..old };
    assert_eq!(local.sync(&owner.world.monsters, 11).spawned, [reused]);
    assert!(local.get(old).is_none());
    pose(&local, reused, s.class, mode::NEUTRAL, None);
    evidence(&mut owner, reused, false, None);
    owner.receive_frame(&status(OLD, 61));
    evidence(&mut owner, reused, false, Some(61));
    evidence(&mut owner, old, false, None);
    s.membership(&mut owner, NEXT);
    expect_hud(&mut owner, &[(s.icon, Some(25))]);
    evidence(&mut owner, next, true, Some(58));
    pose(&local, next, s.class, s.active, Some(s.action));

    // Peer cleanup is independent, even when both actors have the same class.
    evidence(&mut peer, old, true, Some(57));
    peer.receive_frame(&remove);
    assert_eq!(remote.sync(&peer.world.monsters, 12).despawned, [old]);
    evidence(&mut peer, old, false, None);
    evidence(&mut peer, next, true, None);
    pose(&remote, next, s.class, s.active, Some(s.action));
    s.membership(&mut peer, NEXT);
    expect_hud(&mut peer, &[]);
    evidence(&mut owner, reused, false, Some(61));

    // Room exit alone keeps E1. Re-enter without another roster or action.
    peer.receive_frame(&[0x0a, 1, NEXT, 0, 0, 0]);
    assert_eq!(remote.sync(&peer.world.monsters, 13).despawned, [next]);
    s.membership(&mut peer, NEXT);
    evidence(&mut peer, next, false, None);
    peer.receive_frame(&s.assign(NEXT, 64, mode::NEUTRAL));
    let returned = ActorKey { spawn: 2, ..next };
    assert_eq!(remote.sync(&peer.world.monsters, 14).spawned, [returned]);
    evidence(&mut peer, returned, false, None);
    ground(&mut peer, NEXT);
    remote.sync(&peer.world.monsters, 15);
    pose(&remote, returned, s.class, mode::NEUTRAL, None);
    evidence(&mut peer, returned, true, None);
    expect_hud(&mut peer, &[]);
    expect_hud(&mut owner, &[(s.icon, Some(25))]);
    evidence(&mut owner, next, true, Some(58));
}

#[test]
fn tainted_376_owner_s1_late_peer_and_replacement() {
    exercise(Summon {
        skill: 376,
        class: 743,
        icon: "Tainted",
        initial: mode::SKILL1,
        action: 0x0c,
        active: mode::SKILL1,
    });
}

#[test]
fn defiler_377_owner_s3_late_peer_and_replacement() {
    exercise(Summon {
        skill: 377,
        class: 744,
        icon: "Defiler",
        initial: mode::NEUTRAL,
        action: 0x1a,
        active: mode::SKILL3,
    });
}
