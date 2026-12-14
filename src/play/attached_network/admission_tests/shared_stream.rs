//! Observe the actual shared Open join without using the stash wire codec as an oracle.
use super::*;
use d2_gs::d2gs_messages::{ServerMessage, s2c};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::thread;
use std::time::Instant;

const PROFILE: Profile = Profile::new(95032, d2_gs::d2r::STASH_CAPABILITIES);
const TIMEOUT: Duration = Duration::from_secs(5);

// Keep the file boundaries independent of the protocol's section splitter.
// Five item-free pages, materials, then the empty Chronicle.
fn sections(existing: bool) -> [Vec<u8>; 7] {
    std::array::from_fn(|i| {
        let len = if i == 6 { 148 } else { 68 };
        let mut bytes = vec![0; len];
        bytes[..12].copy_from_slice(&[0x55, 0xaa, 0x55, 0xaa, 2, 0, 0, 0, 105, 0, 0, 0]);
        if existing && i < 5 {
            bytes[12..16].copy_from_slice(&(1001 + i as u32).to_le_bytes());
        }
        bytes[16..18].copy_from_slice(&(len as u16).to_le_bytes());
        bytes[20] = i.saturating_sub(4) as u8;
        if i == 6 {
            bytes[64..70].copy_from_slice(&[0xc0, 0xed, 0xea, 0xc0, 1, 0]);
        } else {
            bytes[64..66].copy_from_slice(b"JM");
        }
        bytes
    })
}

fn check_peer(listener: TcpListener, character: &[u8], stash: &[Vec<u8>; 7]) -> io::Result<()> {
    let deadline = Instant::now() + TIMEOUT;
    let mut socket = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1))
            }
            Err(e) => return Err(e),
        }
    };
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.set_write_timeout(Some(TIMEOUT))?;
    d2_gs::d2r::negotiate_server(&mut socket, PROFILE)?;
    socket.write_all(&[0xaf, 0])?;
    let mut login = [0; 37];
    socket.read_exact(&mut login)?;
    assert_eq!(login[0], 0x68);
    assert_eq!(login[7], 7);

    let files = std::iter::once(character).chain(stash.iter().map(Vec::as_slice));
    for (file, bytes) in files.enumerate() {
        for (index, payload) in bytes.chunks(255).enumerate() {
            let mut frame = vec![0; 3 + payload.len()];
            socket.read_exact(&mut frame)?;
            let header = [0xe5, payload.len() as u8, u8::from(index == 0)];
            assert_eq!(&frame[..3], &header, "file {file}, chunk {index}");
            assert_eq!(&frame[3..], payload, "file {file}, chunk {index}");
        }
    }
    let mut end = [0; 3];
    socket.read_exact(&mut end)?;
    assert_eq!(end, [0xe5, 0, 0]);

    let mut ready = ServerMessage::GameFlags(s2c::GameFlags {
        difficulty: 0,
        arena_flags: 0x0800,
        expansion: 1,
        ladder: 0,
    })
    .encode();
    ready.push(0);
    socket.write_all(&ready)?;
    let mut act = [0];
    socket.read_exact(&mut act)?;
    assert_eq!(act, [0x6b], "unexpected bytes after the upload terminator");
    socket.write_all(&[0x02])
}

fn check_upload(existing: bool) {
    let (_sink, character) = SaveSink::synthetic_join_fixture();
    assert_eq!(character.len(), 1000); // Three full chunks and a 235-byte tail.
    let stash = sections(existing);
    let upload = if existing { stash.concat() } else { Vec::new() };

    // Shared admission is controlled by the process ruleset. Enter at the
    // production route and connect boundary without changing global settings.
    let route = logon_route(AdmissionMode::NativeTcpip, 7, Some(character.as_slice())).unwrap();
    let logon = GameLogon {
        game_hash: 0,
        game_token: d2_gs::open_game::OPEN_GAME_ID,
        character_class: 7,
        locale: 0,
        character_name: "Hero",
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let caps = SessionCaps::new(|_| {});
    thread::scope(|scope| {
        let peer = scope.spawn(|| check_peer(listener, character.as_slice(), &stash));
        let result = connect_profile(
            &route,
            address,
            &logon,
            || PROFILE,
            &caps,
            StashRoute::Upload(&upload),
        );
        peer.join().unwrap().unwrap();
        assert_eq!(result.unwrap().d2r_profile(), Some(PROFILE));
    });
}

#[test]
fn existing_stash_upload_preserves_each_file_on_the_wire() {
    check_upload(true);
}

#[test]
fn absent_stash_upload_sends_all_initialized_files_on_the_wire() {
    check_upload(false);
}
