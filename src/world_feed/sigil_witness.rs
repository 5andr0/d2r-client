//! A peer's reported Sigil cast mode. The same 0x4D can arrive on assignment
//! partway through a cast. It gives no placement result, age or missile identity.
use crate::play::movement::others::{OtherLife, OthersTracker};
use d2_gs::d2gs::WorldEvent;
use d2_gs::skill_casts::CastPacket;

/// Metadata for the existing remote pose. Serial identifies a local observation
/// in this session. Reassignment can report the same use again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Witness {
    pub owner: u32,
    pub generation: u32,
    pub serial: u32,
    pub received_ms: u64,
    pub skill: u32,
    pub reported_level: u8,
    /// The mode packet can also carry a path point for an unseen target.
    pub reported_point: [u16; 2],
    /// What this level would select if unchanged at release. A later missile
    /// disclosure always supplies its own row and remaining clock.
    pub candidate_row: u16,
}

/// Call once in the same receive dispatch, after movement observed this packet.
/// Never reconstruct a witness from a pose snapshot or a local command.
pub fn observe(
    event: &WorldEvent,
    local: Option<u32>,
    players: &OthersTracker,
    now_ms: u64,
) -> Option<Witness> {
    observe_with_caps(
        event,
        local,
        players,
        now_ms,
        crate::ruleset::negotiated_caps(),
    )
}

fn observe_with_caps(
    event: &WorldEvent,
    local: Option<u32>,
    players: &OthersTracker,
    now_ms: u64,
    caps: u32,
) -> Option<Witness> {
    let WorldEvent::Cast(CastPacket::AtPoint {
        queued: false,
        unit_type: 0,
        unit_id,
        skill,
        level,
        x,
        y,
        item_effect: 0,
    }) = *event
    else {
        return None;
    };
    if !super::warlock_capable(caps) || local? == unit_id || x == 0 || y == 0 {
        return None;
    }
    let rows = match skill {
        393 => [699, 686, 702],
        396 => [700, 687, 703],
        400 => [701, 688, 704],
        _ => return None,
    };
    let tier = match level {
        0 => return None,
        1..=9 => 0,
        10..=19 => 1,
        20.. => 2,
    };
    let peer = players.units.get(&unit_id)?;
    let cast = peer.cast?;
    if peer.id != unit_id
        || peer.class != 7
        || peer.generation == 0
        || peer.corpse_of.is_some()
        || peer.life != OtherLife::Alive
        || cast.serial == 0
        || cast.at_ms != now_ms
        || cast.skill != skill
        || cast.target_unit.is_some()
        || cast.target != Some([f32::from(x), f32::from(y)])
    {
        return None;
    }
    Some(Witness {
        owner: unit_id,
        generation: peer.generation,
        serial: cast.serial,
        received_ms: now_ms,
        skill,
        reported_level: level,
        reported_point: [x, y],
        candidate_row: rows[tier],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::d2gs::Position;
    use d2_gs::d2r::{ALL_CAPABILITIES, CAP_WARLOCK, REQUIRED_CAPABILITIES};
    use d2_gs::skill_casts::parse_cast;

    const ME: u32 = 1;
    const PEER: u32 = 0xff00_0042;
    const CAPS: u32 = REQUIRED_CAPABILITIES | CAP_WARLOCK;

    fn point(skill: u32, level: u8) -> [u8; 17] {
        let mut bytes = [0; 17];
        bytes[0] = 0x4d;
        bytes[2..6].copy_from_slice(&PEER.to_le_bytes());
        bytes[6..10].copy_from_slice(&skill.to_le_bytes());
        bytes[10] = level;
        bytes[11..13].copy_from_slice(&110u16.to_le_bytes());
        bytes[13..15].copy_from_slice(&100u16.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> WorldEvent {
        let (cast, size) = parse_cast(bytes).unwrap();
        assert_eq!(size, bytes.len());
        WorldEvent::Cast(cast)
    }

    fn apply(players: &mut OthersTracker, event: &WorldEvent) -> Option<Witness> {
        players.observe(event, Some(ME), false, &|_| None, 123);
        observe_with_caps(event, Some(ME), players, 123, CAPS)
    }

    fn assign(players: &mut OthersTracker, class: u8) {
        let event = WorldEvent::PlayerAssigned {
            id: PEER,
            name: b"Peer".to_vec(),
            class,
            position: Position { x: 100, y: 100 },
        };
        assert_eq!(apply(players, &event), None);
    }

    #[test]
    fn unqueued_point_keeps_wire_rank_and_nonconsecutive_tiers() {
        let mut players = OthersTracker::default();
        assign(&mut players, 7);
        for (skill, [a, b, c]) in [
            (393, [699, 686, 702]),
            (396, [700, 687, 703]),
            (400, [701, 688, 704]),
        ] {
            for (level, expected) in [(1, a), (9, a), (10, b), (19, b), (20, c), (25, c)] {
                let w = apply(&mut players, &decode(&point(skill, level))).unwrap();
                assert_eq!((w.owner, w.generation, w.received_ms), (PEER, 1, 123));
                assert_eq!(
                    (w.skill, w.reported_level, w.candidate_row),
                    (skill, level, expected)
                );
                assert_eq!(w.reported_point, [110, 100]);
                assert_eq!(w.serial, players.units[&PEER].cast.unwrap().serial);
            }
        }
    }

    #[test]
    fn rejects_other_messages_and_ineligible_point_fields() {
        let mut players = OthersTracker::default();
        assign(&mut players, 7);
        for skill in [0, 395, 399, 403, 699, 0x10000 + 393] {
            assert_eq!(apply(&mut players, &decode(&point(skill, 10))), None);
        }
        let bytes = point(393, 10);
        for (offset, value) in [
            (0, 0x9a),
            (1, 1),
            (1, 2),
            (10, 0),
            (11, 0),
            (13, 0),
            (15, 1),
            (16, 1),
        ] {
            let mut changed = bytes;
            changed[offset] = value;
            assert_eq!(apply(&mut players, &decode(&changed)), None);
        }
        let unit = WorldEvent::Cast(CastPacket::OnUnit {
            queued: false,
            unit_type: 0,
            unit_id: PEER,
            skill: 393,
            level: 10,
            target_type: 1,
            target_id: 3,
            item_effect: 0,
        });
        assert_eq!(apply(&mut players, &unit), None);
    }

    #[test]
    fn room_gain_uses_the_missile_row_and_countdown_independently() {
        use d2_gs::d2gs_messages::ServerMessage;
        use std::time::{Duration, Instant};

        let mut players = OthersTracker::default();
        assign(&mut players, 7);
        let mode = decode(&point(393, 9));
        let first = apply(&mut players, &mode).unwrap();
        let repeated = apply(&mut players, &mode).unwrap();
        assert_ne!(first.serial, repeated.serial);
        assert_eq!(first.candidate_row, 699);
        // An existing flight can predate the observed mode and have another tier.
        let mut bytes = [0; 32];
        bytes[0] = 0x73;
        bytes[5..7].copy_from_slice(&686u16.to_le_bytes());
        bytes[7..11].copy_from_slice(&110i32.to_le_bytes());
        bytes[11..15].copy_from_slice(&100i32.to_le_bytes());
        bytes[23..25].copy_from_slice(&17i16.to_le_bytes());
        bytes[26..30].copy_from_slice(&PEER.to_le_bytes());
        bytes[30] = 10;
        let msg = ServerMessage::decode(&bytes).unwrap();
        let ServerMessage::Missile(m) = &msg else {
            panic!("missile")
        };
        let now = Instant::now();
        let view = super::super::MissileView::from_packet_with_caps(m, now, CAPS).unwrap();
        assert_eq!((view.missile, view.owner), (686, (0, PEER)));
        assert_eq!(view.expires - now, Duration::from_millis(680));
        assert_eq!(apply(&mut players, &WorldEvent::Message(msg)), None);
    }

    #[test]
    fn only_a_current_negotiated_peer_mode_is_a_witness() {
        let mut players = OthersTracker::default();
        let event = decode(&point(400, 20));
        assert_eq!(apply(&mut players, &event), None);
        assign(&mut players, 1);
        assert_eq!(apply(&mut players, &event), None);
        assign(&mut players, 7);
        let first = apply(&mut players, &event).unwrap();
        for caps in [
            0,
            CAP_WARLOCK,
            REQUIRED_CAPABILITIES,
            ALL_CAPABILITIES | (1 << 31),
        ] {
            assert_eq!(
                observe_with_caps(&event, Some(ME), &players, 123, caps),
                None
            );
        }
        for local in [None, Some(PEER)] {
            assert_eq!(observe_with_caps(&event, local, &players, 123, CAPS), None);
        }
        assert_eq!(
            observe_with_caps(&event, Some(ME), &players, 124, CAPS),
            None
        );
        assert_eq!(
            observe_with_caps(&event, Some(ME), &players, 123, ALL_CAPABILITIES),
            Some(first)
        );
        for life in [OtherLife::Dying(123), OtherLife::Dead] {
            players.units.get_mut(&PEER).unwrap().life = life;
            assert_eq!(apply(&mut players, &event), None);
        }
        let u = players.units.get_mut(&PEER).unwrap();
        u.life = OtherLife::Alive;
        u.corpse_of = Some(2);
        assert_eq!(apply(&mut players, &event), None);
        assign(&mut players, 7);
        assert_eq!(
            observe_with_caps(&event, Some(ME), &players, 123, CAPS),
            None
        );
        let next = apply(&mut players, &event).unwrap();
        assert_ne!(next.generation, first.generation);
        assert_ne!(next.serial, first.serial);
        assert_eq!(apply(&mut players, &WorldEvent::UnloadComplete), None);
        assert_eq!(
            observe_with_caps(&event, Some(ME), &players, 123, CAPS),
            None
        );
    }
}
