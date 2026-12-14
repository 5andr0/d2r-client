//! Replay waypoint and quest fixtures through `ClientWorld::apply`. Check that the client guards
//! produce the expected travel, NPC quest and quest log request bytes from confirmed world state.

use d2_gs::d2gs::decode_world;
use d2_gs::waypoints::{TravelOutcome, WaypointCommand, WaypointGuard, WaypointLevels, TRAVEL_TIMEOUT_MS};

use crate::world::ClientWorld;

const WAYPOINTS: &str = d2_gs::fixtures::D2GS_LIVE_WAYPOINTS;
const QUESTS: &str = d2_gs::fixtures::D2GS_LIVE_QUESTS;

fn unhex(h: &str) -> Vec<u8> {
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect()
}

/// Applies one server frame as `play.rs` does; returns whether it was a waypoint menu.
fn apply(world: &mut ClientWorld, frame: &[u8], at: &str) -> bool {
    let Some((event, used)) = decode_world(frame).unwrap_or_else(|e| panic!("{at}: {e:?}")) else { return false };
    assert_eq!(used, frame.len(), "{at}: one frame");
    let menu = matches!(event, d2_gs::d2gs::WorldEvent::WaypointMenu(_));
    world.apply(&event);
    menu
}

#[test]
fn wire_live_waypoint_travels_through_the_client_world() {
    // The destination rows of the five levels (the installed levels.txt `Waypoint` values, as in the protocol replay).
    let table = WaypointLevels::from_rows([(1, 0), (3, 1), (103, 27), (109, 30), (129, 38)]);
    let mut results = Vec::new();
    for name in ["frail", "smith", "uber", "duoA"] {
        let mut world = ClientWorld::new("Me");
        let mut guard = WaypointGuard::new();
        let (mut travel, mut arrived) = (None, None);
        for line in WAYPOINTS.lines().filter(|l| l.split(' ').next() == Some(name)) {
            let f: Vec<&str> = line.split(' ').collect();
            let tick: u64 = f[1].parse().unwrap();
            let frame = unhex(f[3]);
            let at = format!("{name} {tick}");
            assert!(guard.tick(tick).is_none(), "{at}: the guard timed out");
            match (f[2], frame[0]) {
                ("c2s", 0x13) => {
                    let WaypointCommand::Interact { object } = WaypointCommand::decode(&frame).unwrap() else { panic!("{at}") };
                    assert_eq!(guard.interact(&world.waypoints, object).unwrap().encode().to_vec(), frame, "{at}: 0x13");
                }
                ("c2s", 0x49) => {
                    let WaypointCommand::Travel { object, level } = WaypointCommand::decode(&frame).unwrap() else { panic!("{at}") };
                    let here = world.current_level();
                    let sent = guard.travel(&mut world.waypoints, &table, object, level, here, tick).unwrap();
                    assert_eq!(sent.encode().to_vec(), frame, "{at}: 0x49");
                    assert!(!world.waypoints.is_open(), "{at}: a sent travel closes the menu");
                    travel = Some((tick, level, here));
                }
                ("s2c", _) => {
                    if apply(&mut world, &frame, &at) {
                        assert_eq!(guard.on_menu(), None, "{at}");
                    }
                    let level = world.current_level();
                    world.waypoints.observe_level(level);
                    if let Some(done) = guard.on_level(level) {
                        assert_eq!(done.outcome, TravelOutcome::Arrived, "{at}");
                        arrived = Some((tick, done.level));
                    }
                }
                other => panic!("{at}: {other:?}"),
            }
        }
        let (sent_at, level, here) = travel.unwrap_or_else(|| panic!("{name}: no travel"));
        let (at, arrived_level) = arrived.unwrap_or_else(|| panic!("{name}: no arrival"));
        assert_eq!(arrived_level, level, "{name}");
        assert!(at - sent_at < TRAVEL_TIMEOUT_MS, "{name}: {} ms", at - sent_at);
        results.push((name, here, level));
    }
    assert_eq!(results, [("frail", Some(1), 129), ("smith", Some(1), 103), ("uber", Some(1), 109), ("duoA", Some(1), 3)]);
}

#[test]
fn wire_live_quest_talks_and_log_through_the_client_world() {
    use d2_gs::quest_status::{QuestEventKind, QuestMessage, QuestMessageRefused};
    let mut world = ClientWorld::new("Me");
    let (mut confirmed, mut requests) = (Vec::new(), Vec::new());
    for line in QUESTS.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split(' ').collect();
        let frame = unhex(f[2]);
        let at = format!("{} {:02x}", f[0], frame[0]);
        if f[1] == "c2s" {
            match frame[0] {
                // `Action::NpcQuestMessage` (play.rs): the confirm of the current offer gives the live bytes once.
                0x31 => {
                    let live = QuestMessage::decode(&frame).unwrap();
                    let offer = world.quest_texts.offer().expect("a quest text offer").offer;
                    let sent = world.quest_texts.confirm(live.npc, offer, live.message).unwrap();
                    assert_eq!(sent.encode().to_vec(), frame, "{at}");
                    assert_eq!(
                        world.quest_texts.confirm(live.npc, offer, live.message),
                        Err(QuestMessageRefused::AlreadySent(live.message)),
                        "{at}"
                    );
                    confirmed.push((live.npc, live.message));
                }
                // The Quest Log's request (play.rs `RequestQuestData`): the answer follows this sequence number.
                0x40 => requests.push(world.quests.last_seq()),
                _ => {}
            }
            continue;
        }
        apply(&mut world, &frame, &at);
    }
    assert_eq!(confirmed, [(6, 11), (10, 24), (11, 1)]);
    assert_eq!(world.quest_texts.offer(), None, "the later Kashya 0x27 had no text");
    assert_eq!(requests.len(), 2);
    for after in requests {
        let kinds: Vec<_> = world.quests.events_after(after).take(2).map(|e| &e.kind).collect();
        assert!(
            matches!(kinds[..], [QuestEventKind::Record28(_), QuestEventKind::Status52(_)]),
            "after seq {after}: {kinds:?}"
        );
    }
}
