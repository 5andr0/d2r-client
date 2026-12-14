//! Exercise the checked return path without a window, peer, shared ticket or save file.

use super::*;
use crate::open_game::SaveSink;
use crate::wire::{Wire, unit_facts::SessionEnd};
use d2_gs::d2gs::decode_world_typed;
use d2_gs::d2gs_messages::{ServerMessage, s2c};
use d2_gs::system_error::{code, system_error_key};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    BeforeFlags,
    Loading,
    AssignedBeforeSave,
}

#[test]
fn refused_joins_retire_only_the_matching_worker_and_preserve_the_save_verdict() {
    let mut network = AttachedNetwork::<u32, u32>::default();
    for (id, phase) in [
        (1, Phase::BeforeFlags),
        (2, Phase::Loading),
        (3, Phase::AssignedBeforeSave),
    ] {
        let owner = 100 + id;
        let (sink, upload) = SaveSink::synthetic_join_fixture();
        let receiver = sink.clone();
        let caller = std::thread::current();
        // Substitute only the worker's I/O. Use the same mailbox and checked join as the window.
        network
            .slot
            .start(
                id,
                (),
                move || caller.unpark(),
                move |(), control| {
                    let route = logon_route(AdmissionMode::NativeTcpip, 7, Some(&upload)).unwrap();
                    if phase == Phase::BeforeFlags {
                        let code = code::GAME_FULL;
                        let error = io::Error::new(
                            io::ErrorKind::ConnectionRefused,
                            format!(
                                "D2GS refused the join with code {code} ({}) while waiting for GameFlags",
                                system_error_key(code, false)
                            ),
                        );
                        let cleanup = open_logon_failed(&route, &receiver, &error);
                        return (
                            AttachedNetworkOutcome::Failed {
                                phase: AttachedNetworkPhase::Logon,
                                error,
                            },
                            WorkerReport {
                                attempts: 1,
                                startup_sent: false,
                                cleanup,
                            },
                        );
                    }

                    let (_, presenter, _) = crate::presentation::connected_channel();
                    assert!(control.send_start((presenter, Config::default())));
                    if phase == Phase::AssignedBeforeSave {
                        receiver.frame(
                            &ServerMessage::CreatePlayer(s2c::CreatePlayer {
                                unit_id: 1,
                                class_id: 7,
                                name: b"Hero".to_vec(),
                                x: 0,
                                y: 0,
                            })
                            .encode(),
                        );
                    }
                    // The very same error before and after the first assignment has different save semantics.
                    let raw = ServerMessage::SystemError(s2c::SystemError {
                        error_code: code::BAD_FILE,
                    })
                    .encode();
                    let (event, used) = decode_world_typed(&raw).unwrap().unwrap();
                    assert_eq!(used, raw.len());
                    receiver.frame(&raw);
                    let mut world = ClientWorld::new("Hero");
                    assert_eq!(
                        Wire::default().session_step(&mut world, &event, &raw, 0),
                        Some(SessionEnd::SystemError(code::BAD_FILE))
                    );
                    receiver.end();
                    (
                        AttachedNetworkOutcome::Ended { sent_leave: false },
                        WorkerReport {
                            attempts: 1,
                            startup_sent: true,
                            cleanup: Cleanup::Complete,
                        },
                    )
                },
            )
            .unwrap();
        network.binding = Some((id, owner));
        assert!(network.poll_checked(id, owner + 1).is_none());
        let mut started = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        let receipt = loop {
            assert!(Instant::now() < deadline, "worker did not retire during {phase:?}");
            match network.poll_checked(id, owner) {
                None => std::thread::park_timeout(Duration::from_millis(2)),
                Some(CheckedNetworkEvent::Started {
                    id: current,
                    owner: key,
                    ..
                }) => {
                    assert_eq!((current, key), (id, owner));
                    assert!(!started && phase != Phase::BeforeFlags);
                    started = true;
                }
                Some(CheckedNetworkEvent::Finished {
                    outcome,
                    d2gs_logon_attempts,
                    close,
                    ..
                }) => {
                    assert_eq!(d2gs_logon_attempts, Some(1));
                    match (phase, outcome) {
                        (
                            Phase::BeforeFlags,
                            AttachedNetworkOutcome::Failed {
                                phase: AttachedNetworkPhase::Logon,
                                error,
                            },
                        ) => assert_eq!(crate::open_game::refusal_code(&error), Some(code::GAME_FULL)),
                        (
                            Phase::Loading | Phase::AssignedBeforeSave,
                            AttachedNetworkOutcome::Ended { sent_leave: false },
                        ) => {}
                        unexpected => panic!("unexpected completion {unexpected:?}"),
                    }
                    break close.expect("a refused join must not poison subsequent joins");
                }
            }
        };
        assert_eq!(receipt.key(), (id, owner));
        assert_eq!(started, phase != Phase::BeforeFlags);
        assert_eq!(
            receipt.kind(),
            if started {
                NetworkCloseKind::JoinedAfterStartup
            } else {
                NetworkCloseKind::JoinedBeforeStartup
            }
        );
        assert!(!network.poisoned && !network.is_active() && network.binding.is_none());
        assert!(network.poll_checked(id, owner).is_none());

        let report = sink.wait_ended(Duration::ZERO);
        assert!(report.ended);
        assert_eq!((report.written, report.after_leave), (0, 0));
        match phase {
            Phase::BeforeFlags | Phase::Loading => {
                let expected = if started { code::BAD_FILE } else { code::GAME_FULL };
                assert_eq!(report.join_failed.as_ref().map(|(code, _)| *code), Some(Some(expected)));
                assert!(report.errors.is_empty());
            }
            Phase::AssignedBeforeSave => {
                assert!(report.join_failed.is_none());
                assert_eq!(
                    report.errors,
                    ["the server did not return a 3.4 save. Your local save is unchanged."]
                );
            }
        }
    }
}
