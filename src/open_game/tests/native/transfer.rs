//! Exercise the real native Session with the synthetic v105 character used by the sink tests.
//! The scripted peer checks framing independently of the client's splitter.
use super::{EarlyLeave, TABLES, altered, character, check, dir, feed, native, validate_native};
use crate::open_game::{
    GAME_END, GAME_EXIT, SaveSink, SinkReport, drain_to_sink, leave_before_play, observe_with, refused, sibling,
};
use crate::wire::{Wire, unit_facts::SessionEnd};
use crate::world::ClientWorld;
use d2_gs::d2gs::{GameLogon, Session};
use d2_gs::d2gs_compression::Codebook;
use d2_gs::d2gs_messages::{ClientMessage, ServerMessage, s2c};
use d2_gs::d2r::{self, Profile};
use d2_gs::open_game::{GREETING, OPEN_GAME_ID, PART_MAX, UploadAssembler, join_request, return_parts};
use d2_gs::system_error::code;
use d2_save::d2r::{D2rError, D2rSave};
use std::fs;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(5);

fn read_upload(socket: &mut TcpStream, expected: &[u8]) {
    let mut request = [0; 37];
    socket.read_exact(&mut request).unwrap();
    let expected_join = ClientMessage::JoinGame(join_request(0, 7, true, 0, b"Hero")).encode();
    assert_eq!(request.as_slice(), expected_join.as_slice());

    let mut upload = UploadAssembler::new_d2r();
    for index in 0..=expected.len() / PART_MAX {
        let start = index * PART_MAX;
        let count = (expected.len() - start).min(PART_MAX);
        // Even a zero-length tail has a six-byte header and a pad byte.
        let mut frame = vec![0; count + 7];
        socket.read_exact(&mut frame).unwrap();
        assert_eq!(&frame[..2], &[0x6c, count as u8]);
        assert_eq!(&frame[2..6], &(expected.len() as u32).to_le_bytes());
        assert_eq!(&frame[6..6 + count], &expected[start..start + count]);
        assert_eq!(frame[6 + count], 0);
        let ClientMessage::SaveUpload(part) = ClientMessage::decode(&frame).unwrap() else {
            panic!("expected 0x6c")
        };
        assert_eq!(upload.push(&part), Ok(count < PART_MAX));
    }
    assert_eq!(upload.save(), Some(expected));
}

fn session(build: u32, upload: &[u8], early_refusal: bool, replies: Vec<Vec<u8>>) -> io::Result<Session> {
    let profile = Profile::new(build, d2r::ALL_CAPABILITIES);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    listener.set_nonblocking(true)?;
    thread::scope(|scope| {
        let peer = scope.spawn(move || {
            let deadline = Instant::now() + TIMEOUT;
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(1))
                    }
                    Err(e) => panic!("native fixture accept: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(TIMEOUT)).unwrap();
            socket.set_write_timeout(Some(TIMEOUT)).unwrap();
            d2r::negotiate_server(&mut socket, profile).unwrap();
            socket.write_all(&GREETING).unwrap();
            read_upload(&mut socket, upload);
            let book = Codebook::default();
            if !early_refusal {
                // Real open hosts deliver 0x02 with readiness, before checking the uploaded character.
                let mut ready = ServerMessage::GameFlags(s2c::GameFlags {
                    difficulty: 0,
                    arena_flags: 0x0800,
                    expansion: 1,
                    ladder: 0,
                })
                .encode();
                ready.extend([0x00, 0x02]);
                socket.write_all(&book.deflate_frame(&ready).unwrap()).unwrap();
                let mut act = [0];
                socket.read_exact(&mut act).unwrap();
                assert_eq!(act, [0x6b]);
            }
            for frame in replies {
                socket.write_all(&book.deflate_frame(&frame).unwrap()).unwrap();
            }
        });
        let logon = GameLogon {
            game_hash: 0,
            game_token: OPEN_GAME_ID,
            character_class: 7,
            locale: 0,
            character_name: "Hero",
        };
        let result = Session::connect_open_d2r(address, &logon, upload, TIMEOUT, profile);
        peer.join().unwrap();
        if let Ok(connected) = &result {
            assert_eq!(connected.d2r_profile(), Some(profile));
        }
        result
    })
}

fn assert_bad_file(sink: &SaveSink) {
    let report = sink.wait_ended(Duration::ZERO);
    let Some((Some(code::BAD_FILE), text)) = &report.join_failed else {
        panic!("missing save rejection: {report:?}");
    };
    assert_eq!(
        d2_gs::system_error::system_error_key(code::BAD_FILE, true),
        "strgamefailbadfile"
    );
    assert_eq!(
        text,
        "The server rejected your character save (error 14). Your local save is unchanged."
    );
    assert!(report.ended && report.errors.is_empty(), "{report:?}");
    assert_eq!((report.written, report.after_leave), (0, 0));
}

#[test]
fn refusal_before_flags_and_bad_checksum_after_ready_take_different_paths() {
    let error = |error_code| ServerMessage::SystemError(s2c::SystemError { error_code }).encode();
    let upload = character(33 * PART_MAX);
    let full = session(93847, &upload, true, vec![error(code::GAME_FULL)])
        .err()
        .unwrap();
    assert_eq!(full.kind(), io::ErrorKind::ConnectionRefused);
    let d = dir("native-refusal-phase");
    let path = d.join("Hero.d2s");
    let sink = native(&path, &upload);
    refused(&sink, &full);
    assert_eq!(sink.report().join_failed.unwrap().0, Some(code::GAME_FULL));
    assert!(sink.report().ended && !path.exists());

    // Corrupt only the copy sent by the protocol test.
    validate_native(&upload, "Hero", 7).unwrap();
    let backup = character(1000);
    fs::write(&path, &upload).unwrap();
    fs::write(sibling(&path, "bak"), &backup).unwrap();
    let sink = native(&path, &upload);
    let mut corrupt = upload.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    assert!(matches!(
        D2rSave::parse_native(&corrupt, &*TABLES),
        Err(D2rError::Checksum { .. })
    ));
    assert!(validate_native(&corrupt, "Hero", 7).is_err());
    let bad = error(code::BAD_FILE);
    assert_eq!(bad, [0xb4, 14, 0, 0, 0]);
    let mut connected = session(95032, &corrupt, false, vec![bad.clone()]).unwrap();
    let mut raw = Vec::new();
    let event = connected.next_world_frame(&mut raw).unwrap().unwrap();
    assert_eq!(raw, bad);
    observe_with(&raw, || Some(sink.clone()));
    assert_bad_file(&sink);
    let mut world = ClientWorld::new("Hero");
    let end = Wire::default().session_step(&mut world, &event, &raw, 0);
    assert_eq!(end, Some(SessionEnd::SystemError(code::BAD_FILE)));
    assert!(connected.next_world_frame(&mut raw).unwrap().is_none());
    drain_to_sink(&mut connected, &mut raw, &sink);
    sink.frame(&[GAME_EXIT]);
    feed(&sink, &character(1100));
    assert_bad_file(&sink);
    check(&path, &upload, &backup);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn early_drain_stops_on_save_rejection_even_if_leave_fails() {
    let d = dir("native-refused-drain");
    let path = d.join("Hero.d2s");
    let upload = character(1000);
    let backup = character(950);
    fs::write(&path, &upload).unwrap();
    fs::write(sibling(&path, "bak"), &backup).unwrap();
    let bad = ServerMessage::SystemError(s2c::SystemError {
        error_code: code::BAD_FILE,
    })
    .encode();
    for broken_write in [false, true] {
        let sink = native(&path, &upload);
        let mut peer = EarlyLeave {
            broken_write,
            ..Default::default()
        };
        peer.frames.push_back(Ok(bad.clone()));
        peer.frames.push_back(Ok(vec![GAME_EXIT]));
        let result = leave_before_play(&mut peer, Some(&sink));
        assert_eq!(
            result.err().map(|e| e.kind()),
            broken_write.then_some(io::ErrorKind::BrokenPipe)
        );
        assert_eq!(peer.frames.len(), 1, "the refusal terminates the drain");
        assert_bad_file(&sink);
        check(&path, &upload, &backup);
    }
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn only_a_complete_native_bad_file_before_admission_suppresses_missing_save() {
    let d = dir("native-refused-controls");
    let path = d.join("Hero.d2s");
    let upload = character(1000);
    let backup = character(950);
    fs::write(&path, &upload).unwrap();
    fs::write(sibling(&path, "bak"), &backup).unwrap();
    let error = |error_code| ServerMessage::SystemError(s2c::SystemError { error_code }).encode();
    let bad = error(code::BAD_FILE);
    let player = ServerMessage::CreatePlayer(s2c::CreatePlayer {
        unit_id: 1,
        class_id: 7,
        name: b"Hero".to_vec(),
        x: 0,
        y: 0,
    })
    .encode();
    for frames in [
        vec![],
        vec![vec![GAME_EXIT]],
        vec![bad[..4].to_vec()],
        vec![[bad.as_slice(), &[0]].concat()],
        vec![error(code::GAME_FULL)],
        vec![player, bad.clone()],
        vec![vec![GAME_END], bad.clone()],
    ] {
        let sink = native(&path, &upload);
        for frame in frames {
            observe_with(&frame, || Some(sink.clone()));
        }
        sink.end();
        let report = sink.report();
        assert!(report.ended && report.join_failed.is_none(), "{report:?}");
        assert_eq!(
            report.errors,
            ["the server did not return a 3.4 save. Your local save is unchanged."]
        );
        check(&path, &upload, &backup);
    }

    let partial = native(&path, &upload);
    let first = return_parts(&upload).remove(0);
    partial.frame(&ServerMessage::SavePart(first).encode());
    partial.frame(&bad);
    partial.end();
    let report = partial.report();
    assert!(report.join_failed.is_none());
    assert_eq!(report.errors, ["the game ended before all parts of the save arrived"]);
    check(&path, &upload, &backup);

    // A later system error must not suppress a final save after a valid checkpoint.
    let playing = native(&path, &upload);
    let checkpoint = character(1100);
    feed(&playing, &checkpoint);
    observe_with(&bad, || Some(playing.clone()));
    playing.left();
    let last = character(1200);
    feed(&playing, &last);
    playing.frame(&[GAME_EXIT]);
    assert_eq!(
        playing.report(),
        SinkReport {
            written: 2,
            after_leave: 1,
            ended: true,
            ..Default::default()
        }
    );
    check(&path, &last, &checkpoint);

    let classic = SaveSink::new(d.join("Classic.d2s"));
    classic.frame(&bad);
    classic.end();
    assert_eq!(
        classic.report(),
        SinkReport {
            ended: true,
            ..Default::default()
        }
    );
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn compressed_restart_duplicate_and_reconnect_keep_the_previous_distinct_save() {
    let d = dir("native-compressed-rejoin");
    let path = d.join("Hero.d2s");
    let original = character(33 * PART_MAX);
    let next = altered(&character(4 * PART_MAX), 0x1b, 43);
    fs::write(&path, &original).unwrap();
    let parts: Vec<_> = return_parts(&next)
        .into_iter()
        .map(|p| ServerMessage::SavePart(p).encode())
        .collect();
    assert_eq!(parts.len(), 4);
    for (i, frame) in parts.iter().enumerate() {
        assert_eq!(&frame[..3], &[0xb3, 255, u8::from(i == 0)]);
        assert_eq!(&frame[3..7], &(next.len() as u32).to_le_bytes());
        assert_eq!(&frame[7..], &next[i * PART_MAX..(i + 1) * PART_MAX]);
    }

    for retry in [false, true] {
        let upload = fs::read(&path).unwrap();
        assert_eq!(&upload, if retry { &next } else { &original });
        let sink = native(&path, &upload);
        let mut frames = vec![vec![GAME_END]];
        if !retry {
            // An interrupted checkpoint is replaced by a fresh first part. Split the new
            // header across two compression blocks, then repeat the complete checkpoint.
            frames.push(parts[0].clone());
            frames.push(parts[0][..2].to_vec());
            frames.push(parts[0][2..].to_vec());
            frames.extend_from_slice(&parts[1..]);
        }
        frames.extend_from_slice(&parts);
        frames.push(vec![GAME_EXIT]);
        let mut connected = session(93847, &upload, false, frames).unwrap();
        let mut raw = Vec::new();
        drain_to_sink(&mut connected, &mut raw, &sink);
        assert_eq!(raw, [GAME_EXIT]);
        let report = sink.report();
        let expected = if retry { 1 } else { 2 };
        assert_eq!(report.errors.len(), usize::from(!retry), "{report:?}");
        if !retry {
            assert!(report.errors[0].contains("interrupted an incomplete return"));
        }
        assert!(report.ended && report.join_failed.is_none(), "{report:?}");
        assert_eq!((report.written, report.after_leave), (expected, expected));
        check(&path, &next, &original);
    }
    fs::remove_dir_all(d).unwrap();
}

#[cfg(all(windows, feature = "world"))]
#[path = "../split_boundary.rs"]
mod split_boundary;
