//! One presentation request per received Walk. Published views can be repeated or coalesced.
//! The network session owns both the sound queue and the camera lease.

use d2_gs::d2gs::WorldEvent;
use d2_gs::movement::ServerMotion;
#[cfg(feature = "world")]
use d2r_render::camera::shake::{Shake, viewer::SessionShake};

const WALK: u8 = 0x12;
const CUE: &str = "monster_diablo_taunt_ex";
#[cfg(feature = "world")]
const ENVELOPE: Shake = Shake::new(6, 4_000, 10_000, 4_000);

#[derive(Default)]
pub(crate) struct Walk {
    pending: usize,
    ended: bool,
    #[cfg(feature = "world")]
    camera: Option<SessionShake>,
}

impl Walk {
    pub(crate) fn for_window() -> Self {
        Self {
            #[cfg(feature = "world")]
            camera: Some(SessionShake::default()),
            ..Self::default()
        }
    }

    /// The session decoder keeps only the type. Check the original frame too.
    /// Color and the optional text parameters do not identify a Walk.
    pub(crate) fn receive(&mut self, event: &WorldEvent, raw: &[u8], end: bool) {
        if self.ended {
            return;
        }
        if end || matches!(event, WorldEvent::Motion(ServerMotion::Terminated)) {
            self.ended = true;
            self.pending = 0;
            #[cfg(feature = "world")]
            {
                self.camera = None;
            }
            return;
        }
        if matches!(event, WorldEvent::GameMessage(WALK)) && raw.len() == 40 && raw.starts_with(&[0x5a, WALK]) {
            self.pending += 1;
            eprintln!("realm clone: walk received (pending={})", self.pending);
            #[cfg(feature = "world")]
            if let Some(camera) = &mut self.camera {
                camera.arm(ENVELOPE);
            }
        }
    }

    /// The existing per-frame sound drain uses centered playback and reports missing rows or files.
    pub(crate) fn drain_into(&mut self, sounds: &mut Vec<String>) {
        for _ in 0..std::mem::take(&mut self.pending) {
            sounds.push(CUE.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_sounds::ItemSounds;
    use crate::wire::{Wire, chat_view::MessageLog, strings::table};
    use crate::world::ClientWorld;
    use d2_gs::d2gs::decode_world_typed;
    use d2_gs::d2gs_send::{EventMessage, system_message};

    fn notice(kind: u8, arg: u32) -> Vec<u8> {
        system_message(&EventMessage {
            message_type: kind,
            color: 4,
            arg,
            ..Default::default()
        })
        .unwrap()
    }

    fn decode(raw: &[u8]) -> WorldEvent {
        let (event, used) = decode_world_typed(raw).unwrap().expect("complete frame");
        assert_eq!(used, raw.len());
        event
    }

    fn feed(wire: &mut Wire, world: &mut ClientWorld, raw: &[u8]) {
        let event = decode(raw);
        wire.before_world(world, &event);
        world.apply(&event);
        let _ = wire.session_step(world, &event, raw, 50);
    }

    #[test]
    fn only_a_matching_complete_walk_frame_triggers_presentation() {
        let walk = notice(0x12, 0);
        let sale = notice(0x11, 0x12);
        let seal = [0x89, 12];
        let event = decode(&walk);
        let mut wrong_opcode = walk.clone();
        wrong_opcode[0] = 0x27;
        let mut trailing = walk.clone();
        trailing.push(0);
        let mut presentation = Walk::default();
        for (typed, raw) in [
            (&decode(&sale), sale.as_slice()),
            (&decode(&seal), seal.as_slice()),
            (&decode(&sale), walk.as_slice()),
            (&event, sale.as_slice()),
            (&event, &walk[..39]),
            (&event, wrong_opcode.as_slice()),
            (&event, trailing.as_slice()),
            (&event, &[][..]),
        ] {
            presentation.receive(typed, raw, false);
        }
        assert_eq!(presentation.pending, 0);
    }

    #[test]
    fn missing_text_does_not_suppress_the_received_cue() {
        let mut world = ClientWorld::new("Wren");
        let mut wire = Wire::new();
        wire.log = MessageLog::with_strings(table(&[]));
        feed(&mut wire, &mut world, &notice(0x12, 0));
        assert!(wire.publish().lines.is_empty());
        assert_eq!(wire.log.notes.len(), 1);
        assert_eq!(wire.take_sounds(), ["monster_diablo_taunt_ex"]);
    }

    #[test]
    fn each_walk_survives_batching_and_a_fresh_session_without_replaying_history() {
        let walk = notice(0x12, 0);
        let sale = notice(0x11, 70_001);
        for (frames, walks) in [(vec![&sale, &walk, &walk], 2), (vec![&walk], 1)] {
            let mut world = ClientWorld::new("Wren");
            let mut wire = Wire::new();
            wire.log = MessageLog::with_strings(table(&[
                (0x2afc, "SOJSold", "Sale %d"),
                (0x2afd, "DiabloWalksEarth", "A visitor arrives"),
            ]));
            let mut sounds = ItemSounds::silent("walk replay");
            assert!(wire.publish().lines.is_empty());
            for raw in &frames {
                feed(&mut wire, &mut world, raw);
            }
            for _ in 0..2 {
                let view = wire.publish();
                assert_eq!(view.lines.len(), frames.len());
                for (i, line) in view.lines.iter().enumerate() {
                    let text = if frames[i][1] == 0x11 {
                        "Sale 70001"
                    } else {
                        "A visitor arrives"
                    };
                    assert_eq!((line.seq, line.color, line.text.as_str()), (i as u64 + 1, 4, text));
                }
                for name in wire.take_sounds() {
                    sounds.play_resolved(&name);
                }
                assert_eq!(sounds.resolved_sounds().len(), walks);
                assert!(
                    sounds
                        .resolved_sounds()
                        .iter()
                        .all(|row| row == "monster_diablo_taunt_ex")
                );
            }
        }
    }

    #[test]
    fn ending_sale_only_session_preserves_other_sessions_pending_walk() {
        fn session(name: &str) -> (Wire, ClientWorld) {
            let mut wire = Wire::new();
            wire.log = MessageLog::with_strings(table(&[
                (0x2afc, "SOJSold", "Sale %d"),
                (0x2afd, "DiabloWalksEarth", "A visitor arrives"),
            ]));
            (wire, ClientWorld::new(name))
        }

        fn history(wire: &mut Wire, expected: &[&str]) {
            let view = wire.publish();
            let lines: Vec<_> = view.lines.iter().map(|line| line.text.as_str()).collect();
            assert_eq!(lines.as_slice(), expected);
        }

        let sale = notice(0x11, 70_001);
        let walk = notice(0x12, 0);
        let sold = ["Sale 70001"];
        let both = ["Sale 70001", "A visitor arrives"];
        for end_sale_only in [true, false] {
            let (mut a, mut world_a) = session("Wren");
            let (mut b, mut world_b) = session("Finch");
            feed(&mut a, &mut world_a, &sale);
            feed(&mut b, &mut world_b, &sale);
            feed(&mut b, &mut world_b, &walk);
            // Leave B's cue queued across publication and the other wire's drain.
            for _ in 0..2 {
                history(&mut a, &sold);
                history(&mut b, &both);
                assert!(a.take_sounds().is_empty());
            }

            let (ended, survivor) = if end_sale_only {
                ((a, world_a), (b, world_b))
            } else {
                ((b, world_b), (a, world_a))
            };
            let (mut closing, mut closing_world) = ended;
            feed(&mut closing, &mut closing_world, &[0x06]);
            assert!(closing.take_sounds().is_empty());
            drop((closing, closing_world));

            let (mut fresh, _) = session("Robin");
            history(&mut fresh, &[]);
            assert!(fresh.take_sounds().is_empty());
            let (mut wire, mut world) = survivor;
            if end_sale_only {
                history(&mut wire, &both);
                assert_eq!(wire.take_sounds(), ["monster_diablo_taunt_ex"]);
            } else {
                history(&mut wire, &sold);
                assert!(wire.take_sounds().is_empty());
                // Ending B must not disable later Walk delivery on A.
                feed(&mut wire, &mut world, &walk);
                assert_eq!(wire.take_sounds(), ["monster_diablo_taunt_ex"]);
            }
            history(&mut wire, &both);
            assert!(wire.take_sounds().is_empty());
            history(&mut fresh, &[]);
            assert!(fresh.take_sounds().is_empty());
        }
    }

    #[test]
    fn terminal_frames_retire_only_the_walk_and_a_new_wire_can_receive_it_again() {
        let walk = notice(0x12, 0);
        for end in [&[0x06][..], &[0xb0], &[0xb4, 3, 0, 0, 0]] {
            let mut world = ClientWorld::new("Wren");
            let mut wire = Wire::new();
            feed(&mut wire, &mut world, &walk);
            wire.states.sounds.push("other".to_owned());
            feed(&mut wire, &mut world, end);
            assert_eq!(wire.take_sounds(), ["other"]);
            feed(&mut wire, &mut world, &walk);
            assert!(wire.take_sounds().is_empty());

            let mut world = ClientWorld::new("Wren");
            let mut next = Wire::new();
            assert!(next.take_sounds().is_empty());
            feed(&mut next, &mut world, &walk);
            assert_eq!(next.take_sounds(), ["monster_diablo_taunt_ex"]);
        }
    }

    #[cfg(feature = "world")]
    #[test]
    fn play_step_drains_once_per_packet_and_keeps_the_walk_envelope() {
        let mut wire = Wire::new();
        let mut world = ClientWorld::new("Wren");
        let movement = crate::play::movement::MovementLane::new(None, false, false);
        let walk = notice(0x12, 0);
        for raw in [walk.as_slice(), &[0x05], walk.as_slice()] {
            let event = decode(raw);
            assert!(wire.play_step(&mut world, &event, raw, 50, &movement).is_none());
            let sounds = wire.take_sounds();
            if raw == [0x05] {
                assert!(sounds.is_empty());
            } else {
                assert_eq!(sounds, ["monster_diablo_taunt_ex"]);
            }
            assert!(wire.take_sounds().is_empty());
        }
        for (ms, amplitude) in [(0, 0), (2000, 3), (4000, 6), (14000, 6), (16000, 3), (18000, 0)] {
            assert_eq!(ENVELOPE.amplitude(ms), Some(amplitude));
        }
        assert_eq!(ENVELOPE.amplitude(18001), None);
    }
}
