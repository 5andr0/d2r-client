//! Open-game returns through the socket, decompressor, world reader and leave drain.
//! Each case owns its sink, without installing a process-wide ticket.

use super::{dir, return_parts};
use crate::open_game::{GAME_END, GAME_EXIT, SaveSink, SinkReport, drain_to_sink, sibling};
use d2_gs::d2gs::{GameLogon, Session};
use d2_gs::d2gs_compression::Codebook;
use d2_gs::d2gs_messages::{ClientMessage, ServerMessage, s2c};
use d2_gs::open_game::{GREETING, OPEN_GAME_ID, upload_parts};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(5);
const UPLOAD: &[u8] = b"uploaded";
const BACKUP: &[u8] = b"previous";
const CHECKPOINT: &[u8] = b"checkpoint";
const FINAL: &[u8] = &[7; 300];

fn connect(before: Vec<u8>, after: Vec<u8>) -> Session {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let logon = GameLogon {
        game_hash: 0,
        game_token: OPEN_GAME_ID,
        character_class: 0,
        locale: 0,
        character_name: "Hero",
    };
    let mut request = logon.encode().unwrap().to_vec();
    for part in upload_parts(UPLOAD).unwrap() {
        request.extend(ClientMessage::SaveUpload(part).encode());
    }

    let peer = thread::spawn(move || {
        let deadline = Instant::now() + TIMEOUT;
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(e) => panic!("open-game loopback accept: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(TIMEOUT)).unwrap();
        socket.set_write_timeout(Some(TIMEOUT)).unwrap();
        socket.write_all(&GREETING).unwrap();
        let mut received = vec![0; request.len()];
        socket.read_exact(&mut received).unwrap();
        assert_eq!(received, request);

        let book = Codebook::default();
        let mut flags = ServerMessage::GameFlags(s2c::GameFlags {
            difficulty: 0,
            arena_flags: 0,
            expansion: 1,
            ladder: 0,
        })
        .encode();
        flags.push(0x00); // ready
        socket
            .write_all(&book.deflate_frame(&flags).unwrap())
            .unwrap();
        let mut enter = [0];
        socket.read_exact(&mut enter).unwrap();
        assert_eq!(enter, [0x6B]);
        // Load success, the game loop's frames, then a separate frame for the drain.
        for packets in [&[0x02][..], before.as_slice(), after.as_slice()] {
            socket
                .write_all(&book.deflate_frame(packets).unwrap())
                .unwrap();
        }
        socket.shutdown(Shutdown::Write).unwrap();
    });
    let session = Session::connect_open(address, &logon, UPLOAD, TIMEOUT);
    peer.join().unwrap();
    session.unwrap()
}

fn frames(save: &[u8]) -> Vec<Vec<u8>> {
    return_parts(save)
        .into_iter()
        .map(|part| ServerMessage::SavePart(part).encode())
        .collect()
}

fn drain(name: &str, checkpoint: bool, tail: &[Vec<u8>]) -> Arc<SaveSink> {
    let sink = SaveSink::new(dir(name).join("Hero.d2s"));
    fs::write(&sink.path, UPLOAD).unwrap();
    fs::write(sibling(&sink.path, "bak"), BACKUP).unwrap();

    // On host shutdown the game loop consumes 0xB0, then the drain owns the reader.
    let mut before = if checkpoint {
        frames(CHECKPOINT)
    } else {
        Vec::new()
    };
    before.push(vec![GAME_END]);
    let mut session = connect(before.concat(), tail.concat());
    let mut raw = Vec::new();
    for expected in before {
        session.next_world_frame(&mut raw).unwrap().unwrap();
        assert_eq!(raw, expected);
        sink.frame(&raw);
    }
    assert_eq!(
        sink.report(),
        SinkReport {
            written: u32::from(checkpoint),
            ..Default::default()
        }
    );
    drain_to_sink(&mut session, &mut raw, &sink);
    if tail.last().unwrap().as_slice() == [GAME_EXIT] {
        assert_eq!(raw, [GAME_EXIT], "the reader must reach the exit packet");
    }
    sink
}

fn check_files(sink: &SaveSink, save: &[u8], backup: &[u8]) {
    assert_eq!(fs::read(&sink.path).unwrap(), save);
    assert_eq!(fs::read(sibling(&sink.path, "bak")).unwrap(), backup);
    assert!(!sibling(&sink.path, "tmp").try_exists().unwrap());
    fs::remove_dir_all(sink.path.parent().unwrap()).unwrap();
}

fn incomplete(written: u32) -> SinkReport {
    SinkReport {
        written,
        ended: true,
        errors: vec!["the game ended before all parts of the save arrived".into()],
        ..Default::default()
    }
}

#[test]
fn exit_mid_save_warns_once_and_preserves_both_files() {
    let parts = frames(FINAL);
    assert_eq!(parts.len(), 2);
    let sink = drain("socket-exit", false, &[parts[0].clone(), vec![GAME_EXIT]]);
    assert_eq!(sink.wait_ended(Duration::ZERO), incomplete(0));
    check_files(&sink, UPLOAD, BACKUP);
}

#[test]
fn eof_mid_save_warns_once_and_preserves_both_files() {
    let sink = drain("socket-eof-original", false, &frames(FINAL)[..1]);
    assert_eq!(sink.wait_ended(Duration::ZERO), incomplete(0));
    check_files(&sink, UPLOAD, BACKUP);
}

#[test]
fn eof_mid_save_warns_once_and_keeps_the_checkpoint() {
    let sink = drain("socket-eof", true, &frames(FINAL)[..1]);
    assert_eq!(sink.wait_ended(Duration::ZERO), incomplete(1));
    check_files(&sink, CHECKPOINT, UPLOAD);
}

#[test]
fn complete_save_then_exit_replaces_the_file_without_warning() {
    let mut tail = frames(FINAL);
    tail.push(vec![GAME_EXIT]);
    let sink = drain("socket-complete", false, &tail);
    assert_eq!(
        sink.wait_ended(Duration::ZERO),
        SinkReport {
            written: 1,
            after_leave: 1,
            ended: true,
            ..Default::default()
        }
    );
    check_files(&sink, FINAL, UPLOAD);
}

#[test]
fn exit_without_a_save_preserves_both_files_without_warning() {
    let sink = drain("socket-empty", false, &[vec![GAME_EXIT]]);
    assert_eq!(
        sink.wait_ended(Duration::ZERO),
        SinkReport {
            ended: true,
            ..Default::default()
        }
    );
    check_files(&sink, UPLOAD, BACKUP);
}
