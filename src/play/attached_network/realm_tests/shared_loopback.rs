//! Dedicated client transport regression. Only a scripted ephemeral loopback
//! peer is involved. No gateway, installation, account, save tree or service.
use super::*;
use crate::play::shared_session;
use d2_gs::stash::{BACKLIGHT, PORTAL, Snapshot, rewards_frame};

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/play/attached_network/realm_tests/shared_loopback/_hook_shared_loopback.rs"));

const SHARED: Profile = Profile::new(95032, d2_gs::d2r::STASH_CAPABILITIES);
const OWNER: u32 = 31;

fn ticket(slot: usize) -> GameLogon<'static> {
    GameLogon {
        game_hash: [0x1234_abcd, 0x5678_89ab][slot],
        game_token: [0x7654, 0x3210][slot],
        character_class: [7, 1][slot],
        locale: 0,
        character_name: ["Ash", "Elm"][slot],
    }
}

fn listener() -> TcpListener {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

fn accept(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match listener.accept() {
            Ok((socket, from)) => {
                assert!(from.ip().is_loopback());
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(TIMEOUT)).unwrap();
                socket.set_write_timeout(Some(TIMEOUT)).unwrap();
                return socket;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(e) => panic!("missing disposable client: {e}"),
        }
    }
}

fn admit(
    address: SocketAddr,
    slot: usize,
    offer: Profile,
    caps: &SessionCaps<impl Fn(u32)>,
) -> io::Result<Session> {
    let mode = AdmissionMode::NativeRealm;
    let local = mode.local_game(|| panic!("realm claimed a TCP/IP save"));
    let mut report = WorkerReport { attempts: 0, startup_sent: false, cleanup: Cleanup::Complete };
    let logon = ticket(slot);
    let shared = offer.shared_stash().then_some(offer);
    let (route, reservation, upload) =
        prepare_logon(mode, logon.character_class, local.as_ref(), &mut report, shared)?;
    assert_eq!(report.attempts, 1);
    assert_eq!(route, LogonRoute::NativeRealm);
    assert!(reservation.is_none() && upload.is_none());
    if let Some(profile) = shared {
        let stash = upload.as_deref().map_or(StashRoute::Realm, StashRoute::Upload);
        connect_profile(&route, address, &logon, || profile, caps, stash)
    } else {
        connect_game(&route, address, &logon, || offer, caps)
    }
}

fn image(slot: usize, generation: u64) -> Vec<u8> {
    let mut stash = d2_save::stash::Stash::empty();
    stash.pages[0].gold = [101, 202][slot] + generation as u32;
    stash.encode_native(&d2_tables::TxtSaveTables::default()).unwrap()
}

fn logon(socket: &mut TcpStream) -> usize {
    d2r::negotiate_server(&mut *socket, SHARED).unwrap();
    socket.write_all(&[0xaf, 0]).unwrap();
    let mut bytes = [0; 37];
    socket.read_exact(&mut bytes).unwrap();
    assert_eq!(bytes[0], 0x68);
    let slot = match &bytes[21..25] {
        b"Ash\0" => 0,
        b"Elm\0" => 1,
        other => panic!("unexpected synthetic character: {other:?}"),
    };
    let expected = ticket(slot);
    assert_eq!(&bytes[1..5], &expected.game_hash.to_le_bytes());
    assert_eq!(&bytes[5..7], &expected.game_token.to_le_bytes());
    assert_eq!(bytes[7], expected.character_class);
    let mut ready = ServerMessage::GameFlags(s2c::GameFlags {
        difficulty: 0, arena_flags: 0x0800, expansion: 1, ladder: 0,
    }).encode();
    ready.push(0x00);
    socket.write_all(&ready).unwrap();
    let mut act = [0];
    socket.read_exact(&mut act).unwrap();
    assert_eq!(act, [0x6b], "expected JoinAct without character or stash upload");
    slot
}

fn publish(socket: &mut TcpStream, slot: usize, generation: u64) {
    let snapshot = Snapshot {
        generation, final_save: generation == 2, character: Vec::new(), stash: image(slot, generation),
    };
    for frame in snapshot.frames().unwrap() {
        socket.write_all(&frame).unwrap();
    }
}

fn client(address: SocketAddr, slot: usize, ready: std::sync::mpsc::Sender<usize>) {
    let visible = Cell::new(0);
    {
        let caps = SessionCaps::new(|mask| visible.set(mask));
        let mut game = admit(address, slot, SHARED, &caps).unwrap();
        assert_eq!(game.d2r_profile(), Some(SHARED));
        assert_eq!(visible.get(), d2_gs::d2r::STASH_CAPABILITIES);
        let _guard = shared_session::install(None);
        assert!(shared_session::current().is_none());
        crate::chronicle::set_local_player(Some(OWNER));
        let mut raw = Vec::new();
        let mut published = 0;
        let mut acknowledged = false;
        let deadline = Instant::now() + TIMEOUT;
        while published != 2 {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "client {slot} waiting after generation {published}");
            game.set_read_timeout(left).unwrap();
            raw.clear();
            game.next_world_frame(&mut raw).unwrap().expect("EOF before final checkpoint");
            crate::play::observe_save_frame(true, &raw).unwrap();
            shared_session::receive(&raw, game.dropped_frames()).unwrap();
            if let Some((generation, bytes, pending)) = shared_session::current() {
                assert!(!pending);
                assert!(generation == published || generation == published + 1);
                assert_eq!(bytes.as_ref(), image(slot, generation).as_slice());
                published = generation;
                if generation == 1 && !acknowledged && crate::chronicle::mask(OWNER) != 0 {
                    assert_eq!(crate::chronicle::mask(OWNER), [PORTAL, BACKLIGHT][slot]);
                    ready.send(slot).unwrap();
                    acknowledged = true;
                }
            }
        }
        assert_eq!(crate::chronicle::mask(OWNER), [PORTAL, BACKLIGHT][slot]);
        assert_eq!(crate::chronicle::portal_enabled(), slot == 0);
        crate::open_game::leave_before_play(&mut game, None).unwrap();
    }
    assert_eq!(visible.get(), 0);
    assert!(shared_session::current().is_none());
    assert!(crate::chronicle::owners().is_empty());
}

#[test]
#[ignore = "dedicated disposable IPv4 loopback only, two client sessions"]
fn shared_realm_tickets_keep_separate_snapshots_and_masks() {
    let listener = listener();
    let address = listener.local_addr().unwrap();
    thread::scope(|scope| {
        let (ready, received) = std::sync::mpsc::channel();
        let other = ready.clone();
        let a = scope.spawn(move || client(address, 0, ready));
        let b = scope.spawn(move || client(address, 1, other));
        // Hold both sessions at JoinAct before either receives a snapshot.
        let mut peers = [(); 2].map(|_| {
            let mut socket = accept(&listener);
            let slot = logon(&mut socket);
            (slot, socket)
        });
        assert_ne!(peers[0].0, peers[1].0);
        for (slot, socket) in &mut peers {
            socket.write_all(&[0x02]).unwrap();
            publish(socket, *slot, 1);
            socket.write_all(&rewards_frame(1, OWNER, [PORTAL, BACKLIGHT][*slot]).unwrap()).unwrap();
        }
        // Each client must have published its first image and mask while both
        // sessions are active. Never wait indefinitely for a failed client.
        let first = received.recv_timeout(TIMEOUT).unwrap();
        let second = received.recv_timeout(TIMEOUT).unwrap();
        assert_ne!(first, second);
        for (slot, socket) in peers.iter_mut().rev() {
            publish(socket, *slot, 2);
        }
        for (_, socket) in &mut peers {
            let mut command = [0];
            socket.read_exact(&mut command).unwrap();
            assert_eq!(command, [0x69], "unexpected upload or request before Leave");
        }
        a.join().unwrap();
        b.join().unwrap();
        assert!(matches!(listener.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
    });
}

#[test]
#[ignore = "dedicated disposable IPv4 loopback only, incompatible game profiles"]
fn neither_realm_client_retries_a_mismatched_offer() {
    for (offer, peer) in [(SHARED, PROFILE), (PROFILE, SHARED)] {
        let listener = listener();
        let address = listener.local_addr().unwrap();
        thread::scope(|scope| {
            let client = scope.spawn(|| {
                let caps = SessionCaps::new(|mask| assert_eq!(mask, 0));
                admit(address, 0, offer, &caps).err().expect("profile mismatch admitted")
            });
            let mut socket = accept(&listener);
            socket.write_all(&peer.hello().unwrap()).unwrap();
            let mut first = [0];
            match socket.read(&mut first) {
                Ok(0) => (),
                Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted) => (),
                other => panic!("unexpected selection, ticket or stalled refusal: {other:?}"),
            }
            assert_eq!(client.join().unwrap().kind(), io::ErrorKind::InvalidData);
            assert!(matches!(listener.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock),
                "unexpected fallback connection");
        });
    }
}
