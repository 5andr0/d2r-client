use super::{Snapshot, Tables, character_sheet};
use crate::presentation::channel;
use crate::world::ClientWorld;
use d2_gs::d2gs::{Position, WorldEvent, decode_world};
use d2_gs::ui_commands::{CONFIRM_TIMEOUT_MS, Refusal, StatPointOffer, UiCommandGuard, UiCompletion, UiOutcome, stat};

fn connected() -> (ClientWorld, UiCommandGuard) {
    let mut world = ClientWorld::new("Sage");
    world.apply(&WorldEvent::PlayerAssigned { id: 9, class: 1, name: b"Sage".to_vec(), position: Position { x: 180, y: 200 } });
    let mut guard = UiCommandGuard::new();
    guard.set_player(world.player_id.unwrap());
    assert_eq!(feed(&mut world, &mut guard, &[0x1D, stat::STAT_POINTS, 2]), None);
    assert_eq!(feed(&mut world, &mut guard, &[0x1D, stat::STRENGTH, 25]), None);
    (world, guard)
}

// The ordinary Play host first applies the event to ClientWorld, then gives the same
// absolute attribute update to its action guard. The replay has no Session or writer.
fn feed(world: &mut ClientWorld, guard: &mut UiCommandGuard, packet: &[u8]) -> Option<UiCompletion> {
    let (event, length) = decode_world(packet).unwrap().unwrap();
    assert_eq!(length, packet.len());
    world.apply(&event);
    let WorldEvent::Attribute { id, raw } = event else { panic!("expected an absolute attribute update"); };
    guard.on_attribute(id, raw)
}

fn displayed(world: &ClientWorld, guard: &UiCommandGuard) -> ([Option<u32>; 2], Option<StatPointOffer>) {
    let (publisher, presenter, _) = channel();
    publisher.publish(Snapshot {
        hud: world.hud.clone(),
        stat_point_offers: guard.stat_point_offers(),
        ..Default::default()
    });
    let snapshot = presenter.shared.take_latest().unwrap();
    let tables = Tables::default();
    let sheet = character_sheet(&snapshot, &tables, &(None, None));
    ([sheet.stat_points, sheet.attributes[0]], snapshot.stat_point_offers[usize::from(stat::STRENGTH)])
}

const POINTS_ONE: &[u8] = &[0x1D, stat::STAT_POINTS, 1];
const STRENGTH_26: &[u8] = &[0x1E, stat::STRENGTH, 26, 0];

#[test]
fn connected_character_reconciles_late_second_attribute_after_timeout() {
    for (first, last, partial) in [(POINTS_ONE, STRENGTH_26, [1, 25]), (STRENGTH_26, POINTS_ONE, [2, 26])] {
        let (mut world, mut guard) = connected();
        let original = displayed(&world, &guard).1.unwrap();
        let sent = guard.spend_offered_stat_point(original, 0).unwrap();
        assert_eq!(sent.encode(), [0x3A, stat::STRENGTH, 0]);
        assert_eq!(feed(&mut world, &mut guard, first), None);
        assert_eq!(displayed(&world, &guard), (partial.map(Some), None));
        assert_eq!(guard.tick(CONFIRM_TIMEOUT_MS), Some(UiCompletion { command: sent, outcome: UiOutcome::TimedOut }));
        let (sheet, interim) = displayed(&world, &guard);
        assert_eq!(sheet, partial.map(Some));
        let interim = interim.expect("offer from the most recent known values");
        assert_ne!(original, interim);

        // A server update is still authoritative after the wait has expired.
        assert_eq!(feed(&mut world, &mut guard, last), None);
        assert_eq!(guard.pending(), None);
        let (sheet, reconciled) = displayed(&world, &guard);
        assert_eq!(sheet, [Some(1), Some(26)]);
        assert_eq!(guard.spend_offered_stat_point(interim, CONFIRM_TIMEOUT_MS + 1), Err(Refusal::StaleStatPointOffer));
        let retry = guard.spend_offered_stat_point(reconciled.unwrap(), CONFIRM_TIMEOUT_MS + 1).unwrap();
        assert_eq!(retry, sent);
        assert_eq!(feed(&mut world, &mut guard, &[0x1D, stat::STAT_POINTS, 0]), None);
        assert_eq!(feed(&mut world, &mut guard, &[0x1D, stat::STRENGTH, 27]),
            Some(UiCompletion { command: retry, outcome: UiOutcome::Confirmed }));
        assert_eq!(displayed(&world, &guard), ([Some(0), Some(27)], None));
    }
}

#[test]
fn connected_character_same_value_retry_matches_only_the_wire_values() {
    let (mut world, mut guard) = connected();
    let earlier = displayed(&world, &guard).1.unwrap();
    let first = guard.spend_offered_stat_point(earlier, 0).unwrap();
    assert_eq!(guard.tick(CONFIRM_TIMEOUT_MS), Some(UiCompletion { command: first, outcome: UiOutcome::TimedOut }));
    let (sheet, retry) = displayed(&world, &guard);
    assert_eq!(sheet, [Some(2), Some(25)]);
    let retry = retry.unwrap();
    assert_ne!(earlier, retry);
    let second = guard.spend_offered_stat_point(retry, CONFIRM_TIMEOUT_MS + 1).unwrap();
    assert_eq!(first.encode(), second.encode());

    // Either request could have caused this pair. Byte-identical updates carry no receipt ID.
    assert_eq!(feed(&mut world, &mut guard, POINTS_ONE), None);
    assert_eq!(feed(&mut world, &mut guard, STRENGTH_26),
        Some(UiCompletion { command: second, outcome: UiOutcome::Confirmed }));
    assert_eq!(displayed(&world, &guard).0, [Some(1), Some(26)]);
    // If the server eventually applies another spend, its absolute updates still win.
    assert_eq!(feed(&mut world, &mut guard, &[0x1D, stat::STAT_POINTS, 0]), None);
    assert_eq!(feed(&mut world, &mut guard, &[0x1D, stat::STRENGTH, 27]), None);
    assert_eq!(displayed(&world, &guard), ([Some(0), Some(27)], None));
}
