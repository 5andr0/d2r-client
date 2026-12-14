//! Native E0 sender sequences, including the distinction between an explicit
//! disabled announcement and losing the session. Use only observer-local state.
use super::{Observer, WorldEvent, checked_caps};
use crate::wire::native::active_levels;
use d2_gs::d2r::{self, CAP_TERROR_ZONES, Event, TERROR_ZONE};
use std::sync::Arc;

// Two-minute slot followed by a one-minute break. The sender drops level 0,
// preserves order, and uses the first nonzero level as the numeric identifier.
const CLEAR: [u8; 15] = [0xe0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const FIRST: [u8; 21] = [0xe0, 1, 19, 0, 0, 0, 120, 0, 0, 0, 0, 0, 0, 0, 2, 19, 0, 32, 2, 0, 32];
const NEXT: [u8; 21] = [0xe0, 1, 19, 0, 0, 0, 44, 1, 0, 0, 0, 0, 0, 0, 2, 19, 0, 33, 2, 0, 33];
const SUCCESSOR: [u8; 21] = [0xe0, 1, 19, 0, 0, 0, 44, 1, 0, 0, 0, 0, 0, 0, 2, 19, 0, 42, 2, 0, 42];
const RESUMED: [u8; 21] = [0xe0, 1, 19, 0, 0, 0, 148, 2, 0, 0, 0, 0, 0, 0, 2, 19, 0, 27, 2, 0, 27];

// Session checks the negotiated profile and supplies Other plus one raw frame.
// Inspect both the publication sent to the HUD and the independently cached wire view.
fn receive(peer: &mut Observer, stream: &[u8], end: u64, level: Option<i32>) -> usize {
    let len = d2r::frame_len(stream).unwrap().unwrap();
    let raw = &stream[..len];
    let expected: Vec<(u32, i32)> = level.map_or_else(Vec::new, |n| vec![(19, n), (2, n)]);
    let mut publications = Vec::new();
    let event = WorldEvent::Other(TERROR_ZONE);
    peer.world.apply(&event);
    peer.wire.observe_native(
        &event,
        raw,
        checked_caps(peer.profile.capabilities),
        &peer.world.monsters,
        |zone| {
            let zone = zone.expect("disabled E0 is still an announcement");
            publications.push((zone.expires_at, active_levels(zone)));
        },
    );
    assert_eq!(publications, [(end, expected)]);
    let view = peer.wire.publish_current();
    let zone = view.native.terror_zone.as_ref().unwrap();
    assert_eq!(zone.enabled, level.is_some());
    assert_eq!(zone.zone_id, if zone.enabled { 19 } else { 0 });
    assert_eq!(Event::TerrorZone(zone.clone()).encode().unwrap(), raw);
    len
}

#[test]
fn native_e0_emitter_creator_admitted_second_and_late_join_replays_frozen_slot() {
    for build in [93847, 95032] {
        let mut waiting = Observer::new("Ash", build);
        let mut creator = Observer::new("Elm", build);
        let mut late = Observer::new("Oak", build);
        // The waiting seat receives disabled at 40. The eligible creator
        // arrives at 41. At 119 a late join still gets the original level.
        assert_eq!(receive(&mut waiting, &CLEAR, 0, None), 15);
        assert!(creator.wire.publish_current().native.terror_zone.is_none());
        for peer in [&mut waiting, &mut creator, &mut late] {
            assert_eq!(receive(peer, &FIRST, 120, Some(32)), 21);
        }
        let frozen = late.wire.publish_current();
        // Both slot boundaries can be buffered together for a slow observer.
        let buffered = [&CLEAR[..], &NEXT, &[0x05]].concat();
        for peer in [&mut waiting, &mut creator, &mut late] {
            let n = receive(peer, &buffered, 0, None);
            let m = receive(peer, &buffered[n..], 300, Some(33));
            peer.receive_frame(&buffered[n + m..]);
            assert_eq!(peer.wire.publish_current().native.terror_zone.as_ref().unwrap().expires_at, 300);
        }
        assert_eq!(frozen.native.terror_zone.as_ref().unwrap().expires_at, 120);
    }
}

#[test]
fn native_e0_emitter_departure_skips_break_and_rotation_between_unload_and_act_survives() {
    let mut peer = Observer::new("Ash", 95032);
    receive(&mut peer, &FIRST, 120, Some(32));
    let before = peer.wire.publish_current();
    peer.receive_frame(&[0x5c, 1, 0, 0, 0]);
    peer.receive_frame(&[0x05]);
    assert_eq!(peer.wire.publish_current().native.terror_zone, before.native.terror_zone);

    // From 90 to 181 the server skips the break. No intermediate disabled
    // packet is required. This is the successor's frozen level, not our own.
    let act = [0x03, 1, 1, 2, 3, 4, 40, 0, 5, 6, 7, 8];
    let stream = [&SUCCESSOR[..], &act, &[0x04]].concat();
    let n = receive(&mut peer, &stream, 300, Some(42));
    let m = peer.receive(&stream[n..]);
    assert_eq!(m, act.len());
    peer.receive_frame(&stream[n + m..]);
    let current = peer.wire.publish_current();
    let zone = current.native.terror_zone.as_ref().unwrap();
    assert_eq!(active_levels(zone), [(19, 42), (2, 42)]);
    assert_eq!(zone.expires_at, 300);

    // No eligible reference at 360. Eligibility changes mid-slot do not
    // install another zone. The next selection at 540 ends at 660.
    receive(&mut peer, &CLEAR, 0, None);
    let dormant = peer.wire.publish_current();
    peer.receive_frame(&[0x07, 100, 0, 200, 0, 40]);
    assert_eq!(peer.wire.publish_current().native.terror_zone, dormant.native.terror_zone);
    receive(&mut peer, &RESUMED, 660, Some(27));
    let active = peer.wire.publish_current();
    let full = peer.profile.capabilities;
    let mut resets = 0;
    peer.wire.retain_native(checked_caps(full & !CAP_TERROR_ZONES), |zone| {
        assert!(zone.is_none());
        resets += 1;
    });
    assert_eq!(resets, 1);
    assert!(peer.wire.publish_current().native.terror_zone.is_none());
    peer.wire.retain_native(checked_caps(full), |_| panic!("unexpected replay"));
    assert!(peer.wire.publish_current().native.terror_zone.is_none());
    assert_eq!(active.native.terror_zone.as_ref().unwrap().expires_at, 660);
}

#[test]
fn native_e0_emitter_no_break_republishes_a_new_deadline_only_once() {
    let mut peer = Observer::new("Oak", 95032);
    receive(&mut peer, &FIRST, 120, Some(32));
    let old = peer.wire.publish_current();
    let mut renewed = FIRST;
    renewed[6..14].copy_from_slice(&240u64.to_le_bytes());
    receive(&mut peer, &renewed, 240, Some(32));
    let next = peer.wire.publish_current();
    assert!(!Arc::ptr_eq(&old, &next));
    peer.wire.observe_native(
        &WorldEvent::Other(TERROR_ZONE),
        &renewed,
        checked_caps(peer.profile.capabilities),
        &peer.world.monsters,
        |_| panic!("identical replay must not rearm the display clock"),
    );
    assert!(Arc::ptr_eq(&next, &peer.wire.publish_current()));
    assert_eq!(old.native.terror_zone.as_ref().unwrap().expires_at, 120);
    assert_eq!(next.native.terror_zone.as_ref().unwrap().expires_at, 240);
}
