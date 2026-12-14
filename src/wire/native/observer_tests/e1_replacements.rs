//! Exercise the installed portrait inputs through the negotiated observer, without a renderer.
use super::{Event, Observer, ServerUnitId};
use d2_gs::d2r::{WarlockMinion, WarlockState};
use std::sync::Arc;

mod summon_observations;

#[test]
fn blood_boil_ground_press_keeps_two_demon_bars_keyed_across_roster_reorder() {
    use crate::casts::{CastAim, CastFacts, CastGuard, active_skill_costs};
    use d2_gs::d2gs::{Position, WorldEvent};
    use d2_gs::skill_casts::CastHand;
    use d2_gs::skill_packets::{SkillEntry, SkillPacket};

    d2r_assets::gamefiles::require();
    let mut obs = Observer::new("Ash", 95032);
    let position = Position { x: 120, y: 130 };
    obs.world.apply(&WorldEvent::PlayerAssigned {
        id: 9,
        class: 7,
        name: b"Ash".to_vec(),
        position,
    });
    let vitals = |mana| WorldEvent::Vitals { life: 80, mana, stamina: 70, position };
    obs.world.apply(&vitals(100));
    obs.receive_frame(&SkillPacket::List { unit_id: 9, entries: vec![SkillEntry { skill: 380, hard: 1 }] }.encode());
    obs.receive_frame(&[0x23, 0, 9, 0, 0, 0, 0, 0x7c, 1, 0xff, 0xff, 0xff, 0xff]);
    assert_eq!(obs.world.hud.right_skill, Some(380));

    for (id, lo, x) in [(23, 0xe6, 121), (25, 0xe7, 122)] {
        obs.receive_frame(&[0x7a, 1, 20, lo, 2, 9, 0, 0, 0, id, 0, 0, 0]);
        obs.receive_frame(&[0xac, id, 0, 0, 0, lo, 2, x, 0, 133, 0, 128, 14, 1]);
    }
    let goat = (23, 742, 373);
    let tainted = (25, 743, 376);
    obs.receive_frame(&roster(9, &[goat, tainted]));
    let actors = |obs: &Observer| {
        [23, 25].map(|id| {
            let actor = obs.world.monsters.get(ServerUnitId(id)).unwrap();
            assert!(actor.alive());
            actor.spawn
        })
    };
    let original = actors(&obs);
    let world = &obs.world;
    let facts = CastFacts {
        player: world.player_id,
        position: world.position,
        left_skill: world.hud.left_skill,
        right_skill: world.hud.right_skill,
        mana: world.hud.mana,
        skills: &world.skills,
        unit_at: &|_, _| panic!("ground cast requested a unit"),
        in_town: false,
        granted: &[],
        skill_delay: false,
        charged_hand: [false; 2],
    };
    let mut guard = CastGuard::new(Some(active_skill_costs().unwrap().clone()));
    let plan = guard.plan(&facts, CastHand::Right, CastAim::Point { x: 126, y: 132 }, false).unwrap();
    assert_eq!(plan.skill, 380);
    assert_eq!(plan.command.encode(), [0x0c, 126, 0, 132, 0]);
    guard.sent(&plan, 100);

    let check = |obs: &mut Observer, mana, cards: &[(&str, Option<u16>)]| {
        assert_eq!(actors(obs), original);
        expect_hud(obs, cards);
        assert_eq!(obs.world.hud.mana, Some(mana));
        assert!(obs.wire.take_warlock_success().is_none());
        assert!(obs.wire.publish_current().native.warlock_successes.is_empty());
    };
    check(&mut obs, 100, &[("Khazra", Some(100)), ("Tainted", Some(100))]);
    // Independent observations. Neither percentage is derived from a skill cost.
    obs.receive_frame(&[0x7f, 0, 37, 0, 25, 0, 0, 0, 3, 0]);
    check(&mut obs, 100, &[("Khazra", Some(100)), ("Tainted", Some(37))]);
    obs.receive_frame(&roster(9, &[tainted, goat]));
    check(&mut obs, 100, &[("Tainted", Some(37)), ("Khazra", Some(100))]);
    obs.world.apply(&vitals(82));
    check(&mut obs, 82, &[("Tainted", Some(37)), ("Khazra", Some(100))]);
    obs.receive_frame(&[0x7f, 0, 73, 0, 23, 0, 0, 0, 2, 0]);
    check(&mut obs, 82, &[("Tainted", Some(37)), ("Khazra", Some(73))]);
}

fn observer(player: u32) -> Observer {
    d2r_assets::gamefiles::require();
    let mut obs = Observer::new("Ash", 93847);
    obs.world.player_id = Some(player);
    obs
}

fn roster(owner_id: u32, rows: &[(u32, u16, u16)]) -> Vec<u8> {
    Event::WarlockState(WarlockState {
        owner_id,
        minions: rows
            .iter()
            .map(|&(unit_id, class_id, skill_id)| WarlockMinion {
                unit_id,
                class_id,
                skill_id,
                skill_level: 1,
                bound: skill_id == 382,
            })
            .collect(),
    })
    .encode()
    .unwrap()
}

fn expect_hud(obs: &mut Observer, expected: &[(&str, Option<u16>)]) {
    let view = obs.wire.publish_current();
    let cards = crate::warlock_minions::inputs(&obs.world, &view.native);
    let rows: Vec<_> = cards.iter().map(|p| (p.icon.as_str(), p.life_percent)).collect();
    assert_eq!(rows, expected);
}

#[test]
fn hidden_replacement_ignores_late_reveal_and_unlink_of_old_guid() {
    let mut obs = observer(9);
    obs.receive_frame(&[0x7a, 1, 20, 0xe7, 2, 9, 0, 0, 0, 23, 0, 0, 0]);
    obs.receive_frame(&[0x7f, 0, 37, 0, 23, 0, 0, 0, 3, 0]);
    let old = [0xac, 23, 0, 0, 0, 0xe7, 2, 121, 0, 133, 0, 128, 14, 1];
    obs.receive_frame(&old);
    obs.receive_frame(&[0xac, 25, 0, 0, 0, 0xe7, 2, 121, 0, 133, 0, 32, 14, 1]);
    expect_hud(&mut obs, &[]);
    obs.receive_frame(&roster(9, &[(23, 743, 376), (25, 743, 376)]));
    expect_hud(&mut obs, &[("Tainted", Some(37)), ("Tainted", Some(25))]);
    obs.receive_frame(&[0x0a, 1, 23, 0, 0, 0]);
    assert!(obs.world.monsters.get(ServerUnitId(23)).is_none());
    let before = obs.wire.publish_current();

    let replacement = roster(9, &[(24, 743, 376), (25, 743, 376)]);
    for cut in 1..replacement.len() {
        assert_eq!(obs.receive(&replacement[..cut]), 0);
        assert!(Arc::ptr_eq(&before, &obs.wire.publish_current()));
    }
    let peer = roster(10, &[(27, 742, 373)]);
    let stream = [replacement.as_slice(), peer.as_slice()].concat();
    let used = obs.receive(&stream);
    assert_eq!(used, replacement.len());
    assert_eq!(before.native.warlock_state[&9].minions[0].unit_id, 23);
    let after = obs.wire.publish_current();
    assert_eq!(after.native.warlock_state[&9].minions[0].unit_id, 24);
    assert_eq!(after.native.warlock_state.len(), 1);
    assert!(obs.world.monsters.get(ServerUnitId(24)).is_none());
    obs.receive_frame(&replacement);
    assert!(Arc::ptr_eq(&after, &obs.wire.publish_current()));
    obs.receive_frame(&stream[used..]);
    obs.receive_frame(&old);
    expect_hud(&mut obs, &[("Tainted", None), ("Tainted", Some(25))]);
    obs.receive_frame(&[0x7a, 0, 0, 0, 0, 0, 0, 0, 0, 23, 0, 0, 0]);
    obs.receive_frame(&[0xac, 24, 0, 0, 0, 0xe7, 2, 121, 0, 133, 0, 64, 14, 1]);
    expect_hud(&mut obs, &[("Tainted", Some(50)), ("Tainted", Some(25))]);
    obs.receive_frame(&roster(9, &[]));
    obs.receive_frame(&[0x7a, 1, 20, 0xe7, 2, 9, 0, 0, 0, 24, 0, 0, 0]);
    expect_hud(&mut obs, &[]);
    assert_eq!(
        obs.wire.publish_current().native.warlock_state[&10].minions[0].unit_id,
        27
    );
}

#[test]
fn bind_success_does_not_grant_membership_or_replay_on_roster_change() {
    let mut obs = observer(9);
    obs.receive_frame(&roster(9, &[(27, 742, 373)]));
    obs.receive_frame(&[0xac, 26, 0, 0, 0, 19, 0, 121, 0, 133, 0, 96, 14, 1]);
    let spawn = obs.world.monsters.get(ServerUnitId(26)).unwrap().spawn;
    obs.receive_frame(&[0x7a, 1, 21, 19, 0, 9, 0, 0, 0, 26, 0, 0, 0]);
    let bind = Event::WarlockSkillSuccess {
        owner_id: 9,
        skill_id: 382,
        serial: 1,
        target_id: 26,
    };
    obs.receive_frame(&bind.encode().unwrap());
    assert_eq!(obs.wire.take_warlock_success().unwrap().target_spawn, Some(spawn));
    expect_hud(&mut obs, &[("Khazra", None)]);
    obs.receive_frame(&roster(9, &[(26, 19, 382), (27, 742, 373)]));
    assert!(obs.wire.take_warlock_success().is_none());
    expect_hud(&mut obs, &[("Khazra", None), ("BindDemon", Some(75))]);
    obs.receive_frame(&[0x7a, 0, 0, 0, 0, 0, 0, 0, 0, 26, 0, 0, 0]);
    expect_hud(&mut obs, &[("Khazra", None)]);
    assert_eq!(obs.world.monsters.get(ServerUnitId(26)).unwrap().spawn, spawn);
}

#[test]
fn only_disputed_portraits_wait_for_other_owner_to_leave() {
    for (player, other, icon) in [(9, 10, "Khazra"), (10, 9, "Tainted")] {
        let mut obs = observer(player);
        obs.receive_frame(&roster(9, &[(27, 742, 373), (25, 744, 377), (26, 19, 382)]));
        obs.receive_frame(&roster(10, &[(24, 743, 376), (25, 744, 377), (26, 19, 382)]));
        expect_hud(&mut obs, &[(icon, None)]);
        obs.receive_frame(&[0x0a, 0, other, 0, 0, 0]);
        expect_hud(&mut obs, &[(icon, None)]);
        obs.receive_frame(&[0x5c, other, 0, 0, 0]);
        expect_hud(&mut obs, &[(icon, None), ("Defiler", None), ("BindDemon", None)]);
    }
}
