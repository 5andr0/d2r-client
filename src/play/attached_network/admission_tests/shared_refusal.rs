//! A shared open game must refuse an ordinary peer before sending even a profile selection.
use super::*;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::thread;
use std::time::Instant;

const SHARED: Profile = Profile::new(95032, d2_gs::d2r::STASH_CAPABILITIES);
const ORDINARY: Profile = Profile::new(95032, d2_gs::d2r::ALL_CAPABILITIES);
const TIMEOUT: Duration = Duration::from_secs(5);

fn ordinary_peer(listener: &TcpListener) {
    let deadline = Instant::now() + TIMEOUT;
    let mut socket = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(e) => panic!("shared fixture accept: {e}"),
        }
    };
    socket.set_nonblocking(false).unwrap();
    socket.set_read_timeout(Some(TIMEOUT)).unwrap();
    socket.set_write_timeout(Some(TIMEOUT)).unwrap();
    socket.write_all(&ORDINARY.hello().unwrap()).unwrap();
    let mut first = [0];
    match socket.read(&mut first) {
        Ok(0) => {}
        Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted) => {}
        Ok(_) => panic!("unexpected client byte {:#04x} before refusal", first[0]),
        Err(e) => panic!("expected disconnect after ordinary hello: {e}"),
    }
}

#[test]
#[ignore = "synthetic Windows TCP loopback and local save reservations"]
fn ordinary_95032_refused_before_shared_upload() {
    let scratch = Scratch::new();
    let path = scratch.0.join("Hero.d2s");
    let other = scratch.0.join("Copy.d2s");
    let stash = scratch.0.join("ModernSharedStashHardCoreV2.d2i");
    let game = OpenGame::synthetic_ticket(path.clone());
    let mut image = d2_save::stash::Stash::empty();
    image.pages[0].gold = 27;
    let bytes = image.encode_native(&d2_tables::TxtSaveTables::default()).unwrap();
    fs::write(&path, game.save.as_slice()).unwrap();
    fs::write(&other, game.save.as_slice()).unwrap();
    fs::write(&stash, &bytes).unwrap();

    let admission = NativeAdmission::acquire_shared_fixture(&game).unwrap();
    let upload = game.sink.shared_upload().unwrap();
    assert_eq!(upload, bytes);
    let route = logon_route(AdmissionMode::NativeTcpip, 7, Some(game.save.as_slice())).unwrap();
    assert_eq!(route, LogonRoute::NativeOpen(game.save.as_slice()));
    let logon = GameLogon {
        game_hash: 0,
        game_token: d2_gs::open_game::OPEN_GAME_ID,
        character_class: 7,
        locale: 0,
        character_name: &game.character,
    };
    let caps = SessionCaps::new(|mask| assert_eq!(mask, 0, "published capabilities on refusal"));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let error = thread::scope(|scope| {
        let peer = scope.spawn(|| ordinary_peer(&listener));
        let result = connect_profile(&route, address, &logon, || SHARED, &caps, StashRoute::Upload(&upload));
        let error = result.err().expect("ordinary peer admitted shared game");
        peer.join().unwrap();
        assert!(matches!(listener.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock), "fallback connection");
        error
    });
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert_eq!(error.to_string(), "incompatible D2R profile (status 4)");

    let guards = admission.into_writeback();
    let cleanup = open_logon_failed(&route, &game.sink, &error);
    assert!(matches!(cleanup, Cleanup::Unverified(NetworkUnverified::Logon)));
    // A different character in this directory contends only for the stash.
    assert!(NativeAdmission::acquire_shared_fixture(&OpenGame::synthetic_ticket(other)).is_err());
    assert!(NativeAdmission::acquire(&OpenGame::synthetic_ticket(path.clone())).is_err());
    drop(guards);

    let report = game.sink.wait_ended(Duration::ZERO);
    assert!(report.ended && report.errors.is_empty());
    assert_eq!(report.join_failed, Some((None, error.to_string())));
    assert_eq!((report.written, report.after_leave), (0, 0));
    assert_eq!(fs::read(&path).unwrap(), *game.save);
    assert_eq!(fs::read(&stash).unwrap(), bytes);
    // Keep the refused sink alive while a fresh ticket reacquires both slots.
    let retry = OpenGame::synthetic_ticket(path);
    let _retry = NativeAdmission::acquire_shared_fixture(&retry).unwrap();
    assert_eq!(retry.sink.shared_upload().unwrap(), bytes);
    assert!(game.sink.shared_upload().is_err());
}
