//! Deterministic fault-injected tests for native two-host Chronicle transfers
//! and native save write-back interrupted by simulated power loss or process
//! termination. Every test runs inside fresh process-unique temporary folders.
use super::super::*;
use super::return_parts;
use crate::chronicle;
use crate::play::shared_session;
use d2_gs::d2gs::{Command, GameLogon, Session};
use d2_gs::d2gs_compression::Codebook;
use d2_gs::d2gs_messages::{ClientMessage, ServerMessage, s2c};
use d2_gs::d2r::{self, Profile};
use d2_gs::open_game::{GREETING, OPEN_GAME_ID, PART_MAX, UploadAssembler};
use d2_gs::stash::{
    Action, CHUNK, CONTROL, PORTAL, Request, Snapshot, Upload, rewards_frame,
};
use d2_save::stash::{ChronicleEntry, ChronicleKind, Stash};
use d2r_ui::chronicle::model::Kind;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const SHARED_PROFILE: Profile = Profile::new(95032, d2_gs::d2r::STASH_CAPABILITIES);
const NATIVE_PROFILE: Profile = Profile::new(95032, d2_gs::d2r::ALL_CAPABILITIES);
const STASH_HC: &str = "ModernSharedStashHardCoreV2.d2i";
const PREFS_NAME: &str = "chronicle-preferences.json";
const TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(10);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static TABLES: std::sync::LazyLock<TxtSaveTables> = std::sync::LazyLock::new(TxtSaveTables::default);

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "d2r-power-loss-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn seal(bytes: &mut [u8]) {
    let len = bytes.len() as u32;
    bytes[8..12].copy_from_slice(&len.to_le_bytes());
    let sum = d2_save::save_header::checksum(bytes);
    bytes[12..16].copy_from_slice(&sum.to_le_bytes());
}

fn hero_bytes(name: &str, progress: u8, tag: u8) -> Vec<u8> {
    let mut b = OpenGame::synthetic_ticket(PathBuf::new()).save.as_ref().clone();
    let preview = &mut b[0x12b..0x12b + 96];
    preview.fill(0);
    preview[..name.len()].copy_from_slice(name.as_bytes());
    b[0x15] = progress;
    *b.last_mut().unwrap() = tag;
    seal(&mut b);
    b
}

fn open_ticket(path: &Path, name: &str, save: Vec<u8>) -> OpenGame {
    let target = Target::native(&save, &TABLES);
    assert!(matches!(target, Target::Native(_)));
    OpenGame {
        address: Ipv4Addr::LOCALHOST,
        port: 4127,
        character: name.to_owned(),
        save: Arc::new(save),
        sink: SaveSink::with_target(path.to_owned(), target),
    }
}

fn stash_with_entries(entries: &[ChronicleEntry], gold: u32) -> Vec<u8> {
    let mut stash = Stash::empty();
    stash.pages[0].gold = gold;
    for &entry in entries {
        assert!(stash.record_discovery(entry).unwrap());
    }
    stash.encode_native(&*TABLES).unwrap()
}

fn decode_entries(bytes: &[u8]) -> Vec<ChronicleEntry> {
    Stash::parse_native(bytes, &*TABLES)
        .unwrap()
        .chronicle_entries()
        .unwrap()
}

fn bind_loopback() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    (listener, addr)
}

fn accept_client(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match listener.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(TIMEOUT)).unwrap();
                socket.set_write_timeout(Some(TIMEOUT)).unwrap();
                return socket;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(e) => panic!("loopback accept failed: {e}"),
        }
    }
}

fn accept_shared_upload(socket: &mut TcpStream) -> (String, Snapshot) {
    d2r::negotiate_server(&mut *socket, SHARED_PROFILE).unwrap();
    // Mode 0 selects uncompressed frames so snapshots and controls stream verbatim.
    socket.write_all(&[0xaf, 0]).unwrap();
    let mut logon = [0u8; 37];
    socket.read_exact(&mut logon).unwrap();
    assert_eq!(logon[0], 0x68);
    let raw_name = &logon[21..37];
    let end = raw_name.iter().position(|&b| b == 0).unwrap_or(raw_name.len());
    let name = std::str::from_utf8(&raw_name[..end]).unwrap().to_owned();

    let mut upload = Upload::default();
    let uploaded = loop {
        let mut head = [0u8; 3];
        socket.read_exact(&mut head).unwrap();
        assert_eq!(head[0], CHUNK);
        let len = usize::from(head[1]);
        let mut frame = vec![0u8; 3 + len];
        frame[..3].copy_from_slice(&head);
        socket.read_exact(&mut frame[3..]).unwrap();
        if let Some(snapshot) = upload.push(&frame).unwrap() {
            break snapshot;
        }
    };

    let mut ready = ServerMessage::GameFlags(s2c::GameFlags {
        difficulty: 0,
        arena_flags: 0x0800,
        expansion: 1,
        ladder: 0,
    })
    .encode();
    ready.push(0x00);
    socket.write_all(&ready).unwrap();
    let mut act = [0u8; 1];
    socket.read_exact(&mut act).unwrap();
    assert_eq!(act, [0x6b]);
    socket.write_all(&[0x02]).unwrap();
    (name, uploaded)
}

fn read_stash_request(socket: &mut TcpStream) -> Request {
    let mut frame = [0u8; 29];
    socket.read_exact(&mut frame).unwrap();
    assert_eq!(frame[0], CONTROL);
    Request::decode(&frame).unwrap()
}

fn send_snapshot(socket: &mut TcpStream, snapshot: &Snapshot) {
    for frame in snapshot.frames().unwrap() {
        socket.write_all(&frame).unwrap();
    }
}

fn read_until_generation(
    session: &mut Session,
    sink: &SaveSink,
    target_generation: u64,
    wait_mask: Option<(u32, u8)>,
) {
    let mut raw = Vec::new();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let generation_ok = shared_session::current()
            .is_some_and(|(generation, _, pending)| generation == target_generation && !pending);
        let mask_ok = wait_mask
            .map_or(true, |(owner, expected)| chronicle::mask(owner) == expected);
        if generation_ok && mask_ok {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for generation {target_generation}");
        session.set_read_timeout(Duration::from_millis(500)).unwrap();
        raw.clear();
        session
            .next_world_frame(&mut raw)
            .unwrap()
            .expect("unexpected EOF before target generation");
        shared_session::receive(&raw, session.dropped_frames()).unwrap();
        sink.frame_with_drops(&raw, Some(session.dropped_frames()));
    }
}

fn wait_for_marker(child: &mut Child, marker: &Path) {
    let deadline = Instant::now() + TIMEOUT;
    while !marker.is_dir() {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("child exited before marker {}: {status}", marker.display());
        }
        assert!(Instant::now() < deadline, "timed out waiting for {}", marker.display());
        thread::sleep(POLL);
    }
}

fn kill_and_reap(child: &mut Child) {
    child.kill().unwrap();
    let status = child.wait().unwrap();
    assert!(!status.success(), "killed child unexpectedly reported success");
}

#[test]
fn two_host_chronicle_transfer_host_loss_mid_stream_retires_rewards_and_recovers_on_second_host() {
    let root = Scratch::new("two-host-stream");
    let dir_a = root.0.join("host-a");
    let dir_b = root.0.join("host-b");
    let prefs_a = root.0.join("prefs-a");
    fs::create_dir(&dir_a).unwrap();
    fs::create_dir(&dir_b).unwrap();

    let nagelring = ChronicleEntry {
        kind: ChronicleKind::Unique,
        id: 120,
        source: 3060,
        minutes: 29_953_760,
    };
    let cathan = ChronicleEntry {
        kind: ChronicleKind::Set,
        id: 29,
        source: 27_774,
        minutes: 29_953_761,
    };
    let stealth = ChronicleEntry {
        kind: ChronicleKind::Runeword,
        id: 20_638,
        source: 0,
        minutes: 29_953_762,
    };

    let hero_a_0 = hero_bytes("Donor", 1, 0x10);
    let hero_a_1 = hero_bytes("Donor", 2, 0x11);
    let hero_a_2 = hero_bytes("Donor", 3, 0x12);
    let hero_a_3 = hero_bytes("Donor", 4, 0x13);
    let hero_a_4 = hero_bytes("Donor", 5, 0x14);

    let hero_b_0 = hero_bytes("Guest", 1, 0x20);
    let hero_b_1 = hero_bytes("Guest", 2, 0x21);
    let hero_b_2 = hero_bytes("Guest", 3, 0x22);
    let hero_b_3 = hero_bytes("Guest", 4, 0x23);

    let stash_a_0 = stash_with_entries(&[nagelring], 100);
    let stash_a_1 = stash_with_entries(&[nagelring, cathan], 125);
    let stash_a_2 = stash_a_1.clone();
    let stash_a_3 = stash_with_entries(&[nagelring, cathan, stealth], 150);
    let stash_b_0 = Stash::empty_bytes();
    let stash_b_1 = stash_with_entries(&[], 50);
    let stash_b_2 = stash_with_entries(&[], 75);

    let path_a = dir_a.join("Donor.d2s");
    let stash_path_a = dir_a.join(STASH_HC);
    let path_b = dir_b.join("Guest.d2s");
    let stash_path_b = dir_b.join(STASH_HC);
    fs::write(&path_a, &hero_a_0).unwrap();
    fs::write(&stash_path_a, &stash_a_0).unwrap();
    fs::write(&path_b, &hero_b_0).unwrap();
    fs::write(&stash_path_b, &stash_b_0).unwrap();

    // Host 1: both Donor A and Guest B join, commit confirmed checkpoints,
    // Donor A persists Runeword portal preference, starts a second reward toggle,
    // and Host 1 abruptly drops mid-stream (partial E5 chunks, no E6/0x06).
    let (listener1, addr1) = bind_loopback();
    let host1 = thread::spawn({
        let (hero_a_0, hero_a_1, hero_a_2, hero_a_3) = (
            hero_a_0.clone(),
            hero_a_1.clone(),
            hero_a_2.clone(),
            hero_a_3.clone(),
        );
        let (hero_b_0, hero_b_1, hero_b_2) = (hero_b_0.clone(), hero_b_1.clone(), hero_b_2.clone());
        let (stash_a_0, stash_a_1, stash_a_2, stash_a_3) = (
            stash_a_0.clone(),
            stash_a_1.clone(),
            stash_a_2.clone(),
            stash_a_3.clone(),
        );
        let (stash_b_0, stash_b_1, stash_b_2) =
            (stash_b_0.clone(), stash_b_1.clone(), stash_b_2.clone());
        move || {
            let mut sock_a = accept_client(&listener1);
            let (name_a, up_a) = accept_shared_upload(&mut sock_a);
            assert_eq!(name_a, "Donor");
            assert_eq!(up_a.character, hero_a_0);
            assert_eq!(up_a.stash, stash_a_0);

            let mut sock_b = accept_client(&listener1);
            let (name_b, up_b) = accept_shared_upload(&mut sock_b);
            assert_eq!(name_b, "Guest");
            assert_eq!(up_b.character, hero_b_0);
            assert_eq!(up_b.stash, stash_b_0);

            // Generation 1: Donor discovers Set 29; Guest receives transferred item
            // with zero Chronicle credit.
            send_snapshot(
                &mut sock_a,
                &Snapshot {
                    generation: 1,
                    final_save: false,
                    character: hero_a_1,
                    stash: stash_a_1,
                },
            );
            send_snapshot(
                &mut sock_b,
                &Snapshot {
                    generation: 1,
                    final_save: false,
                    character: hero_b_1,
                    stash: stash_b_1,
                },
            );

            // Donor enables Runeword portal (confirmed and persisted).
            let req1 = read_stash_request(&mut sock_a);
            assert_eq!(req1.generation, 1);
            assert_eq!(req1.action, Action::Reward { state: 220, enabled: true });
            sock_a.write_all(&req1.result(1, true).unwrap()).unwrap();
            send_snapshot(
                &mut sock_a,
                &Snapshot {
                    generation: 2,
                    final_save: false,
                    character: hero_a_2,
                    stash: stash_a_2,
                },
            );
            sock_a.write_all(&rewards_frame(2, 12, PORTAL).unwrap()).unwrap();

            // Donor toggles Unique backlight; Host 1 accepts then dies mid-stream
            // after sending only 3 chunks of generation 3 (simulated power loss).
            let req2 = read_stash_request(&mut sock_a);
            assert_eq!(req2.generation, 2);
            assert_eq!(req2.action, Action::Reward { state: 218, enabled: true });
            sock_a.write_all(&req2.result(2, true).unwrap()).unwrap();
            let partial_a = Snapshot {
                generation: 3,
                final_save: true,
                character: hero_a_3,
                stash: stash_a_3,
            }
            .frames()
            .unwrap();
            for chunk in &partial_a[..3] {
                sock_a.write_all(chunk).unwrap();
            }
            let partial_b = Snapshot {
                generation: 2,
                final_save: true,
                character: hero_b_2,
                stash: stash_b_2,
            }
            .frames()
            .unwrap();
            for chunk in &partial_b[..2] {
                sock_b.write_all(chunk).unwrap();
            }
            // Abrupt host termination: close both sockets without E6 checkpoint or 0x06 exit.
            let _ = sock_a.shutdown(Shutdown::Both);
            let _ = sock_b.shutdown(Shutdown::Both);
        }
    });

    chronicle::with_synthetic_preferences(prefs_a.clone(), || {
        // Connect Donor A first, then Guest B (independent threads for independent shared_session TLS).
        let game_a = open_ticket(&path_a, "Donor", hero_a_0.clone());
        let admit_a = NativeAdmission::acquire_shared_fixture(&game_a).unwrap();
        let upload_a = game_a.sink.shared_upload().unwrap();
        let logon_a = GameLogon {
            game_hash: 0,
            game_token: OPEN_GAME_ID,
            character_class: 7,
            locale: 0,
            character_name: "Donor",
        };
        let mut session_a = Session::connect_open_stash_d2r(
            addr1,
            &logon_a,
            &game_a.save,
            &upload_a,
            0,
            TIMEOUT,
            SHARED_PROFILE,
        )
        .unwrap();
        let guards_a = admit_a.into_writeback();

        // Guest B runs on its own thread with its own shared_session guard.
        let path_b_t = path_b.clone();
        let hero_b_0_t = hero_b_0.clone();
        let hero_b_1_t = hero_b_1.clone();
        let stash_b_1_t = stash_b_1.clone();
        let guest_handle = thread::spawn(move || {
            let game_b = open_ticket(&path_b_t, "Guest", hero_b_0_t.clone());
            let admit_b = NativeAdmission::acquire_shared_fixture(&game_b).unwrap();
            let upload_b = game_b.sink.shared_upload().unwrap();
            let logon_b = GameLogon {
                game_hash: 0,
                game_token: OPEN_GAME_ID,
                character_class: 7,
                locale: 0,
                character_name: "Guest",
            };
            let mut session_b = Session::connect_open_stash_d2r(
                addr1,
                &logon_b,
                &game_b.save,
                &upload_b,
                0,
                TIMEOUT,
                SHARED_PROFILE,
            )
            .unwrap();
            let _guards_b = admit_b.into_writeback();
            let _shared_b = shared_session::install(Some(game_b.sink.clone()));
            read_until_generation(&mut session_b, &game_b.sink, 1, None);
            chronicle::seed_synthetic_view_for_test([false; 3]);
            assert!(chronicle::view().unwrap().progress.found.is_empty());

            // Drain sees partial E5 chunks then EOF without final checkpoint or 0x06.
            let mut raw = Vec::new();
            drain_to_sink(&mut session_b, &mut raw, &game_b.sink);
            let report = game_b.sink.report();
            assert!(report.ended && !report.errors.is_empty(), "{report:?}");
            assert_eq!((report.written, report.after_leave), (1, 0));
            // Active shared session state must retire immediately before Guard drops.
            assert!(shared_session::current().is_none());
            assert!(chronicle::owners().is_empty());
            assert_eq!(fs::read(&path_b_t).unwrap(), hero_b_1_t);
            assert_eq!(fs::read(sibling(&path_b_t, "bak")).unwrap(), hero_b_0_t);
            assert_eq!(fs::read(path_b_t.with_file_name(STASH_HC)).unwrap(), stash_b_1_t);
            assert!(!sibling(&path_b_t.with_file_name(STASH_HC), "pair").try_exists().unwrap());
        });

        {
            let _shared_a = shared_session::install(Some(game_a.sink.clone()));
            chronicle::set_local_player(Some(12));
            read_until_generation(&mut session_a, &game_a.sink, 1, None);
            // Parse the wire-received stash with synthetic tables and mark categories unlocked.
            chronicle::seed_synthetic_view_for_test([true; 3]);
            assert_eq!(chronicle::view().unwrap().progress.found.len(), 2);

            chronicle::toggle(&mut session_a, 1, Kind::Runeword, true).unwrap();
            read_until_generation(&mut session_a, &game_a.sink, 2, Some((12, PORTAL)));
            assert!(chronicle::portal_enabled());
            assert_eq!(chronicle::preferences::read_in(&prefs_a).unwrap(), [false, false, true]);

            // Start toggling Unique backlight, then experience abrupt Host 1 loss mid-stream.
            chronicle::seed_synthetic_view_for_test([true; 3]);
            chronicle::toggle(&mut session_a, 2, Kind::Unique, true).unwrap();
            let mut raw = Vec::new();
            drain_to_sink(&mut session_a, &mut raw, &game_a.sink);
            let report = game_a.sink.report();
            assert!(report.ended && !report.errors.is_empty(), "{report:?}");
            assert_eq!((report.written, report.after_leave), (2, 0));
            // Active Chronicle rewards must retire immediately on stream loss!
            assert!(shared_session::current().is_none());
            assert!(chronicle::owners().is_empty());
            assert!(!chronicle::portal_enabled());
            assert_eq!(chronicle::enabled(), [false; 3]);
        }
        drop(guards_a);
        guest_handle.join().unwrap();
        host1.join().unwrap();

        // Disk on Donor A holds exact generation 2 (Unique 120 + Set 29), NOT partial gen 3.
        assert_eq!(fs::read(&path_a).unwrap(), hero_a_2);
        assert_eq!(fs::read(sibling(&path_a, "bak")).unwrap(), hero_a_1);
        assert_eq!(fs::read(&stash_path_a).unwrap(), stash_a_2);
        assert_eq!(decode_entries(&fs::read(&stash_path_a).unwrap()), vec![cathan, nagelring]);
        assert!(!sibling(&stash_path_a, "pair").try_exists().unwrap());
        // Preferences hold ONLY confirmed Runeword switch, NOT unconfirmed Unique switch.
        assert_eq!(chronicle::preferences::read_in(&prefs_a).unwrap(), [false, false, true]);

        // Host 2: cold rejoin on a brand-new loopback port for both Donor A and Guest B.
        let (listener2, addr2) = bind_loopback();
        let host2 = thread::spawn({
            let (hero_a_2, hero_a_4, stash_a_2) =
                (hero_a_2.clone(), hero_a_4.clone(), stash_a_2.clone());
            let (hero_b_1, hero_b_3, stash_b_1) =
                (hero_b_1.clone(), hero_b_3.clone(), stash_b_1.clone());
            move || {
                let mut sock_a = accept_client(&listener2);
                let (name_a, up_a) = accept_shared_upload(&mut sock_a);
                assert_eq!(name_a, "Donor");
                assert_eq!(up_a.character, hero_a_2);
                assert_eq!(up_a.stash, stash_a_2);

                send_snapshot(
                    &mut sock_a,
                    &Snapshot {
                        generation: 1,
                        final_save: false,
                        character: hero_a_2.clone(),
                        stash: stash_a_2.clone(),
                    },
                );
                // Client automatically restores saved Runeword portal preference on Host 2.
                let restore_req = read_stash_request(&mut sock_a);
                assert_eq!(restore_req.generation, 1);
                assert_eq!(restore_req.action, Action::Reward { state: 220, enabled: true });
                sock_a.write_all(&restore_req.result(1, true).unwrap()).unwrap();
                send_snapshot(
                    &mut sock_a,
                    &Snapshot {
                        generation: 2,
                        final_save: false,
                        character: hero_a_2,
                        stash: stash_a_2.clone(),
                    },
                );
                sock_a.write_all(&rewards_frame(2, 12, PORTAL).unwrap()).unwrap();

                let mut leave = [0u8; 1];
                sock_a.read_exact(&mut leave).unwrap();
                assert_eq!(leave, [0x69]);
                send_snapshot(
                    &mut sock_a,
                    &Snapshot {
                        generation: 3,
                        final_save: true,
                        character: hero_a_4,
                        stash: stash_a_2,
                    },
                );
                sock_a.write_all(&[GAME_EXIT]).unwrap();

                let mut sock_b = accept_client(&listener2);
                let (name_b, up_b) = accept_shared_upload(&mut sock_b);
                assert_eq!(name_b, "Guest");
                assert_eq!(up_b.character, hero_b_1);
                assert_eq!(up_b.stash, stash_b_1);
                assert!(decode_entries(&up_b.stash).is_empty());
                send_snapshot(
                    &mut sock_b,
                    &Snapshot {
                        generation: 1,
                        final_save: false,
                        character: hero_b_1,
                        stash: stash_b_1.clone(),
                    },
                );
                let mut leave_b = [0u8; 1];
                sock_b.read_exact(&mut leave_b).unwrap();
                assert_eq!(leave_b, [0x69]);
                send_snapshot(
                    &mut sock_b,
                    &Snapshot {
                        generation: 2,
                        final_save: true,
                        character: hero_b_3,
                        stash: stash_b_1,
                    },
                );
                sock_b.write_all(&[GAME_EXIT]).unwrap();
            }
        });

        // Donor A rejoins Host 2, automatically restores portal preference, leaves cleanly.
        {
            let reloaded_a = fs::read(&path_a).unwrap();
            let game_a2 = open_ticket(&path_a, "Donor", reloaded_a);
            let admit_a2 = NativeAdmission::acquire_shared_fixture(&game_a2).unwrap();
            let upload_a2 = game_a2.sink.shared_upload().unwrap();
            assert_eq!(decode_entries(&upload_a2), vec![cathan, nagelring]);
            let logon_a = GameLogon {
                game_hash: 0,
                game_token: OPEN_GAME_ID,
                character_class: 7,
                locale: 0,
                character_name: "Donor",
            };
            let mut session_a2 = Session::connect_open_stash_d2r(
                addr2,
                &logon_a,
                &game_a2.save,
                &upload_a2,
                0,
                TIMEOUT,
                SHARED_PROFILE,
            )
            .unwrap();
            let _guards_a2 = admit_a2.into_writeback();
            let _shared_a2 = shared_session::install(Some(game_a2.sink.clone()));
            chronicle::set_local_player(Some(12));
            read_until_generation(&mut session_a2, &game_a2.sink, 1, None);
            chronicle::seed_synthetic_view_for_test([true; 3]);
            assert_eq!(chronicle::view().unwrap().progress.found.len(), 2);
            assert!(!chronicle::portal_enabled());
            chronicle::restore(&mut session_a2).unwrap();
            read_until_generation(&mut session_a2, &game_a2.sink, 2, Some((12, PORTAL)));
            assert!(chronicle::portal_enabled());

            session_a2.send(Command::Leave).unwrap();
            let mut raw = Vec::new();
            drain_to_sink(&mut session_a2, &mut raw, &game_a2.sink);
            let report = game_a2.sink.report();
            assert_eq!(
                report,
                SinkReport {
                    written: 3,
                    after_leave: 1,
                    ended: true,
                    ..Default::default()
                }
            );
            assert_eq!(fs::read(&path_a).unwrap(), hero_a_4);
            assert_eq!(fs::read(sibling(&path_a, "bak")).unwrap(), hero_a_2);
            assert_eq!(decode_entries(&fs::read(&stash_path_a).unwrap()), vec![cathan, nagelring]);
        }

        // Guest B rejoins Host 2 cleanly with zero Chronicle entries.
        {
            let reloaded_b = fs::read(&path_b).unwrap();
            let game_b2 = open_ticket(&path_b, "Guest", reloaded_b);
            let admit_b2 = NativeAdmission::acquire_shared_fixture(&game_b2).unwrap();
            let upload_b2 = game_b2.sink.shared_upload().unwrap();
            assert!(decode_entries(&upload_b2).is_empty());
            let logon_b = GameLogon {
                game_hash: 0,
                game_token: OPEN_GAME_ID,
                character_class: 7,
                locale: 0,
                character_name: "Guest",
            };
            let mut session_b2 = Session::connect_open_stash_d2r(
                addr2,
                &logon_b,
                &game_b2.save,
                &upload_b2,
                0,
                TIMEOUT,
                SHARED_PROFILE,
            )
            .unwrap();
            let _guards_b2 = admit_b2.into_writeback();
            let _shared_b2 = shared_session::install(Some(game_b2.sink.clone()));
            read_until_generation(&mut session_b2, &game_b2.sink, 1, None);
            session_b2.send(Command::Leave).unwrap();
            let mut raw = Vec::new();
            drain_to_sink(&mut session_b2, &mut raw, &game_b2.sink);
            let report = game_b2.sink.report();
            assert_eq!(
                report,
                SinkReport {
                    written: 2,
                    after_leave: 1,
                    ended: true,
                    ..Default::default()
                }
            );
            assert_eq!(fs::read(&path_b).unwrap(), hero_b_3);
            assert!(decode_entries(&fs::read(&stash_path_b).unwrap()).is_empty());
        }

        host2.join().unwrap();
    });
}

const KILLED_CLIENT_CHILD_ENV: &str = "D2R_POWER_LOSS_COMMIT_CHILD";

fn killed_client_child(mode: &str, dir: &Path) {
    let pid = std::process::id();
    let hero_path = dir.join("Hero.d2s");
    let stash_path = dir.join(STASH_HC);
    let prefs_dir = dir.join("prefs");
    fs::create_dir_all(&prefs_dir).unwrap();

    let old_hero = fs::read(&hero_path).unwrap();
    let game = open_ticket(&hero_path, "Hero", old_hero.clone());
    let admission = NativeAdmission::acquire_shared_fixture(&game).unwrap();
    let _writeback = admission.into_writeback();
    let _pref_lock = chronicle::preferences::writer(&prefs_dir).unwrap();

    // Leave partial / truncated staging files matching our live PID before death.
    fs::write(
        sibling(&hero_path, &format!("pair-{pid}-0.tmp")),
        &old_hero[..128],
    )
    .unwrap();
    fs::write(
        sibling(&stash_path, &format!("pair-{pid}-1.tmp")),
        b"truncated-stash-stage",
    )
    .unwrap();
    fs::write(
        prefs_dir.join(format!("{PREFS_NAME}.{pid}.tmp")),
        b"{\"Runewords Reward\": tr",
    )
    .unwrap();

    if mode == "published" {
        let nagelring = ChronicleEntry {
            kind: ChronicleKind::Unique,
            id: 120,
            source: 3060,
            minutes: 29_953_760,
        };
        let stealth = ChronicleEntry {
            kind: ChronicleKind::Runeword,
            id: 20_638,
            source: 0,
            minutes: 29_953_777,
        };
        let new_hero = hero_bytes("Hero", 7, 0x77);
        let old_stash = fs::read(&stash_path).unwrap();
        let new_stash = stash_with_entries(&[nagelring, stealth], 999);
        let journal = stash_pair::encode_journal(
            &hero_path,
            &stash_path,
            &old_hero,
            &new_hero,
            None,
            Some(&old_stash),
            &new_stash,
            &TABLES,
        )
        .unwrap();
        // Simulate crash right after journal publication + backup rotation,
        // before hero and stash installation.
        fs::write(sibling(&stash_path, "pair"), &journal).unwrap();
        fs::write(sibling(&hero_path, "bak"), &old_hero).unwrap();
    } else {
        // Pre-publication crash: also leave a truncated retired/journal staging file.
        fs::write(
            sibling(&sibling(&stash_path, "pair"), &format!("pair-{pid}-2.tmp")),
            b"D2PAIR01truncated",
        )
        .unwrap();
    }

    // Signal readiness and wait forever until the parent kills us abruptly.
    fs::create_dir(dir.join("ready")).unwrap();
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

#[test]
fn killed_client_process_mid_commit_and_partial_staging_recovers_on_second_host() {
    let module = module_path!().split_once("::").unwrap().1;
    let selector = format!("{module}::killed_client_process_mid_commit_and_partial_staging_recovers_on_second_host");
    if let Ok(spec) = std::env::var(KILLED_CLIENT_CHILD_ENV) {
        let (mode, dir) = spec.split_once('|').unwrap();
        killed_client_child(mode, Path::new(dir));
        return;
    }

    let root = Scratch::new("killed-commit");
    let dir_a = root.0.join("host-a");
    let dir_b = root.0.join("host-b");
    fs::create_dir(&dir_a).unwrap();
    fs::create_dir(&dir_b).unwrap();

    let nagelring = ChronicleEntry {
        kind: ChronicleKind::Unique,
        id: 120,
        source: 3060,
        minutes: 29_953_760,
    };
    let stealth = ChronicleEntry {
        kind: ChronicleKind::Runeword,
        id: 20_638,
        source: 0,
        minutes: 29_953_777,
    };

    let old_hero_a = hero_bytes("Hero", 1, 0x01);
    let expected_new_hero_a = hero_bytes("Hero", 7, 0x77);
    let old_stash_a = stash_with_entries(&[nagelring], 10);
    let expected_new_stash_a = stash_with_entries(&[nagelring, stealth], 999);
    let path_a = dir_a.join("Hero.d2s");
    let stash_a = dir_a.join(STASH_HC);
    fs::write(&path_a, &old_hero_a).unwrap();
    fs::write(&stash_a, &old_stash_a).unwrap();

    let old_hero_b = hero_bytes("Hero", 1, 0x02);
    let old_stash_b = Stash::empty_bytes();
    let path_b = dir_b.join("Hero.d2s");
    let stash_b = dir_b.join(STASH_HC);
    fs::write(&path_b, &old_hero_b).unwrap();
    fs::write(&stash_b, &old_stash_b).unwrap();

    let spawn_and_kill = |mode: &str, dir: &Path| {
        let mut child = ChildGuard(
            ProcessCommand::new(std::env::current_exe().unwrap())
                .args(["--exact", selector.as_str(), "--test-threads=1"])
                .env(KILLED_CLIENT_CHILD_ENV, format!("{mode}|{}", dir.display()))
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        wait_for_marker(&mut child.0, &dir.join("ready"));
        let pid = child.0.id();
        kill_and_reap(&mut child.0);
        pid
    };

    let pid_a = spawn_and_kill("published", &dir_a);
    let pid_b = spawn_and_kill("staged", &dir_b);

    // Host A: verify OS released mutexes, non-shared mode refuses while .pair exists,
    // foreign hero refuses, and shared cold admission rolls forward cleanly.
    let stale_a = open_ticket(&path_a, "Hero", old_hero_a.clone());
    let non_shared_err = NativeAdmission::acquire(&stale_a).err().unwrap();
    assert!(
        non_shared_err.to_string().contains("shared save journal"),
        "{non_shared_err}"
    );
    assert!(sibling(&stash_a, "pair").try_exists().unwrap());

    let other_path_a = dir_a.join("Other.d2s");
    let other_hero_a = hero_bytes("Other", 1, 0x33);
    fs::write(&other_path_a, &other_hero_a).unwrap();
    let other_ticket = open_ticket(&other_path_a, "Other", other_hero_a);
    assert!(NativeAdmission::acquire_shared_fixture(&other_ticket).is_err());
    assert!(sibling(&stash_a, "pair").try_exists().unwrap());
    fs::remove_file(&other_path_a).unwrap();

    // First shared admission replays the published journal and forces roster refresh
    // because the recovered hero bytes replaced the pre-crash selection.
    let refresh_err = NativeAdmission::acquire_shared_fixture(&stale_a).err().unwrap();
    assert_eq!(
        refresh_err.to_string(),
        "The selected 3.4 save changed. Refresh the character list."
    );
    assert_eq!(fs::read(&path_a).unwrap(), expected_new_hero_a);
    assert_eq!(fs::read(sibling(&path_a, "bak")).unwrap(), old_hero_a);
    assert_eq!(fs::read(&stash_a).unwrap(), expected_new_stash_a);
    assert!(!sibling(&stash_a, "pair").try_exists().unwrap());
    // Inert orphan staging files from the killed child stay untouched.
    assert!(sibling(&path_a, &format!("pair-{pid_a}-0.tmp")).try_exists().unwrap());
    assert!(sibling(&stash_a, &format!("pair-{pid_a}-1.tmp")).try_exists().unwrap());

    // Preferences lock released on kill; stale staging from both dead child PID
    // and reused current PID must not block saving confirmed rewards.
    let prefs_a = dir_a.join("prefs");
    fs::write(prefs_a.join(PREFS_NAME), br#"{"Sets Reward":true,"other":42}"#).unwrap();
    fs::write(
        prefs_a.join(format!("{PREFS_NAME}.{}.tmp", std::process::id())),
        b"truncated-reused-pid",
    )
    .unwrap();
    assert_eq!(
        chronicle::preferences::update_in(&prefs_a, 2, true).unwrap(),
        [false, true, true]
    );
    assert_eq!(
        chronicle::preferences::read_in(&prefs_a).unwrap(),
        [false, true, true]
    );
    assert!(!prefs_a
        .join(format!("{PREFS_NAME}.{}.tmp", std::process::id()))
        .try_exists()
        .unwrap());
    assert!(prefs_a
        .join(format!("{PREFS_NAME}.{pid_a}.tmp"))
        .try_exists()
        .unwrap());

    // Host B: pre-publication kill left only inert partial staging files;
    // original hero and empty Chronicle stash stay intact and immediately joinable.
    assert_eq!(fs::read(&path_b).unwrap(), old_hero_b);
    assert_eq!(fs::read(&stash_b).unwrap(), old_stash_b);
    assert!(!sibling(&stash_b, "pair").try_exists().unwrap());
    assert!(sibling(&path_b, &format!("pair-{pid_b}-0.tmp")).try_exists().unwrap());

    // Rejoin Host 2 over real loopback TCP with both recovered Host A and Host B.
    let (listener2, addr2) = bind_loopback();
    let final_hero_a = hero_bytes("Hero", 8, 0x88);
    let final_hero_b = hero_bytes("Hero", 2, 0x22);
    let host2 = thread::spawn({
        let (expected_new_hero_a, expected_new_stash_a, final_hero_a) = (
            expected_new_hero_a.clone(),
            expected_new_stash_a.clone(),
            final_hero_a.clone(),
        );
        let (old_hero_b, old_stash_b, final_hero_b) =
            (old_hero_b.clone(), old_stash_b.clone(), final_hero_b.clone());
        move || {
            for (expected_hero, expected_stash, next_hero) in [
                (expected_new_hero_a, expected_new_stash_a, final_hero_a),
                (old_hero_b, old_stash_b, final_hero_b),
            ] {
                let mut sock = accept_client(&listener2);
                let (name, uploaded) = accept_shared_upload(&mut sock);
                assert_eq!(name, "Hero");
                assert_eq!(uploaded.character, expected_hero);
                assert_eq!(uploaded.stash, expected_stash);
                send_snapshot(
                    &mut sock,
                    &Snapshot {
                        generation: 1,
                        final_save: false,
                        character: expected_hero,
                        stash: expected_stash.clone(),
                    },
                );
                let mut leave = [0u8; 1];
                sock.read_exact(&mut leave).unwrap();
                assert_eq!(leave, [0x69]);
                send_snapshot(
                    &mut sock,
                    &Snapshot {
                        generation: 2,
                        final_save: true,
                        character: next_hero,
                        stash: expected_stash,
                    },
                );
                sock.write_all(&[GAME_EXIT]).unwrap();
            }
        }
    });

    for (path, stash_path, expected_hero, expected_entries, expected_final_hero) in [
        (
            &path_a,
            &stash_a,
            &expected_new_hero_a,
            vec![nagelring, stealth],
            &final_hero_a,
        ),
        (&path_b, &stash_b, &old_hero_b, vec![], &final_hero_b),
    ] {
        let save = fs::read(path).unwrap();
        assert_eq!(&save, expected_hero);
        let ticket = open_ticket(path, "Hero", save);
        let admit = NativeAdmission::acquire_shared_fixture(&ticket).unwrap();
        let upload = ticket.sink.shared_upload().unwrap();
        assert_eq!(decode_entries(&upload), expected_entries);
        let logon = GameLogon {
            game_hash: 0,
            game_token: OPEN_GAME_ID,
            character_class: 7,
            locale: 0,
            character_name: "Hero",
        };
        let mut session = Session::connect_open_stash_d2r(
            addr2,
            &logon,
            &ticket.save,
            &upload,
            0,
            TIMEOUT,
            SHARED_PROFILE,
        )
        .unwrap();
        let _guards = admit.into_writeback();
        let _shared = shared_session::install(Some(ticket.sink.clone()));
        read_until_generation(&mut session, &ticket.sink, 1, None);
        session.send(Command::Leave).unwrap();
        let mut raw = Vec::new();
        drain_to_sink(&mut session, &mut raw, &ticket.sink);
        let report = ticket.sink.report();
        assert_eq!(
            report,
            SinkReport {
                written: 2,
                after_leave: 1,
                ended: true,
                ..Default::default()
            }
        );
        assert_eq!(fs::read(path).unwrap(), *expected_final_hero);
        assert_eq!(decode_entries(&fs::read(stash_path).unwrap()), expected_entries);
        assert!(!sibling(stash_path, "pair").try_exists().unwrap());
    }
    host2.join().unwrap();
}

#[test]
fn mid_write_truncated_or_corrupt_journal_and_preferences_fail_closed_without_corruption() {
    let root = Scratch::new("truncated-fail-closed");
    let hero_path = root.0.join("Hero.d2s");
    let backup_path = sibling(&hero_path, "bak");
    let stash_path = root.0.join(STASH_HC);
    let pair_path = sibling(&stash_path, "pair");

    let nagelring = ChronicleEntry {
        kind: ChronicleKind::Unique,
        id: 120,
        source: 3060,
        minutes: 29_953_760,
    };
    let stealth = ChronicleEntry {
        kind: ChronicleKind::Runeword,
        id: 20_638,
        source: 0,
        minutes: 29_953_777,
    };

    let prior_backup = hero_bytes("Hero", 0, 0x00);
    let old_hero = hero_bytes("Hero", 1, 0x01);
    let new_hero = hero_bytes("Hero", 2, 0x02);
    let old_stash = stash_with_entries(&[nagelring], 10);
    let new_stash = stash_with_entries(&[nagelring, stealth], 20);
    fs::write(&backup_path, &prior_backup).unwrap();
    fs::write(&hero_path, &old_hero).unwrap();
    fs::write(&stash_path, &old_stash).unwrap();

    let valid_journal = stash_pair::encode_journal(
        &hero_path,
        &stash_path,
        &old_hero,
        &new_hero,
        Some(&prior_backup),
        Some(&old_stash),
        &new_stash,
        &TABLES,
    )
    .unwrap();

    let mut flipped_mid = valid_journal.clone();
    flipped_mid[valid_journal.len() / 2] ^= 0x80;
    let mut flipped_tail = valid_journal.clone();
    let tail_idx = valid_journal.len() - 12;
    flipped_tail[tail_idx] ^= 0x01;

    let cases: [Vec<u8>; 8] = [
        Vec::new(),
        valid_journal[..4].to_vec(),
        valid_journal[..24].to_vec(),
        valid_journal[..valid_journal.len() / 3].to_vec(),
        valid_journal[..(valid_journal.len() * 2) / 3].to_vec(),
        valid_journal[..valid_journal.len() - 1].to_vec(),
        flipped_mid,
        flipped_tail,
    ];

    for (idx, damaged) in cases.iter().enumerate() {
        fs::write(&pair_path, damaged).unwrap();
        let ticket = open_ticket(&hero_path, "Hero", old_hero.clone());
        assert!(
            NativeAdmission::acquire_shared_fixture(&ticket).is_err(),
            "case {idx} must fail shared admission"
        );
        assert!(ticket.sink.shared_upload().is_err());
        assert!(
            NativeAdmission::acquire(&ticket).is_err(),
            "case {idx} must also block non-shared admission while journal exists"
        );
        assert_eq!(fs::read(&hero_path).unwrap(), old_hero);
        assert_eq!(fs::read(&backup_path).unwrap(), prior_backup);
        assert_eq!(fs::read(&stash_path).unwrap(), old_stash);
        assert_eq!(fs::read(&pair_path).unwrap(), *damaged);
    }

    // Restoring the valid journal allows clean roll-forward recovery.
    fs::write(&pair_path, &valid_journal).unwrap();
    let stale = open_ticket(&hero_path, "Hero", old_hero.clone());
    let err = NativeAdmission::acquire_shared_fixture(&stale).err().unwrap();
    assert_eq!(
        err.to_string(),
        "The selected 3.4 save changed. Refresh the character list."
    );
    assert_eq!(fs::read(&hero_path).unwrap(), new_hero);
    assert_eq!(fs::read(&backup_path).unwrap(), old_hero);
    assert_eq!(fs::read(&stash_path).unwrap(), new_stash);
    assert!(!pair_path.try_exists().unwrap());

    // Truncated or damaged Chronicle preferences fail closed on update and never panic on read.
    let prefs_dir = root.0.join("prefs");
    fs::create_dir(&prefs_dir).unwrap();
    let prefs_file = prefs_dir.join(PREFS_NAME);
    for damaged in [
        "",
        "{",
        "{\"Runewords Reward\": tr",
        "{\"Runewords Reward\":",
        "[]",
        "null",
    ] {
        fs::write(&prefs_file, damaged).unwrap();
        assert!(chronicle::preferences::read_in(&prefs_dir).is_err());
        assert!(chronicle::preferences::update_in(&prefs_dir, 2, true).is_err());
        assert_eq!(fs::read_to_string(&prefs_file).unwrap(), damaged);
    }
    chronicle::with_synthetic_preferences(root.0.join("prefs-synth"), || {
        fs::write(root.0.join("prefs-synth").join(PREFS_NAME), "{\"Sets Reward\": tr").unwrap();
        assert_eq!(chronicle::preferences::read_in(&root.0.join("prefs-synth")).unwrap_or_default(), [false; 3]);
    });
}

#[test]
fn chronicle_deduplication_and_reward_persistence_across_interrupted_and_clean_rejoins() {
    let root = Scratch::new("dedup-rejoin");
    let hero_path = root.0.join("Hero.d2s");
    let stash_path = root.0.join(STASH_HC);

    let first_unique = ChronicleEntry {
        kind: ChronicleKind::Unique,
        id: 120,
        source: 3060,
        minutes: 29_953_760,
    };
    let duplicate_unique = ChronicleEntry {
        kind: ChronicleKind::Unique,
        id: 120,
        source: 9999,
        minutes: 30_000_000,
    };
    let first_set = ChronicleEntry {
        kind: ChronicleKind::Set,
        id: 29,
        source: 27_774,
        minutes: 29_953_761,
    };
    let first_runeword = ChronicleEntry {
        kind: ChronicleKind::Runeword,
        id: 20_638,
        source: 0,
        minutes: 29_953_762,
    };

    let mut stash = Stash::empty();
    assert!(stash.record_discovery(first_unique).unwrap());
    assert!(stash.record_discovery(first_set).unwrap());
    let before = stash.encode_native(&*TABLES).unwrap();

    // Recording a duplicate key with newer metadata must not alter bytes or duplicate rows.
    assert!(!stash.record_discovery(duplicate_unique).unwrap());
    assert_eq!(stash.encode_native(&*TABLES).unwrap(), before);
    assert!(stash.record_discovery(first_runeword).unwrap());
    let after = stash.encode_native(&*TABLES).unwrap();

    let hero_0 = hero_bytes("Hero", 1, 0x10);
    let hero_1 = hero_bytes("Hero", 2, 0x11);
    fs::write(&hero_path, &hero_0).unwrap();
    fs::write(&stash_path, &before).unwrap();

    // Simulate power loss after .pair publication and hero install, before stash install.
    let journal = stash_pair::encode_journal(
        &hero_path,
        &stash_path,
        &hero_0,
        &hero_1,
        None,
        Some(&before),
        &after,
        &TABLES,
    )
    .unwrap();
    fs::write(sibling(&stash_path, "pair"), &journal).unwrap();
    fs::write(sibling(&hero_path, "bak"), &hero_0).unwrap();
    fs::write(&hero_path, &hero_1).unwrap();

    // Cold rejoin rolls forward stash and uploads exact deduplicated entries.
    let ticket = open_ticket(&hero_path, "Hero", hero_1.clone());
    let _admit = NativeAdmission::acquire_shared_fixture(&ticket).unwrap();
    let uploaded = ticket.sink.shared_upload().unwrap();
    assert_eq!(uploaded, after);
    let mut parsed = Stash::parse_native(&uploaded, &*TABLES).unwrap();
    assert!(!parsed.record_discovery(duplicate_unique).unwrap());
    assert_eq!(
        parsed.chronicle_entries().unwrap(),
        vec![first_set, first_unique, first_runeword]
    );
    assert_eq!(parsed.encode_native(&*TABLES).unwrap(), after);
}

const KILLED_NATIVE_SAVE_CHILD_ENV: &str = "D2R_NATIVE_SAVE_CRASH_CHILD";

fn killed_native_save_child(leftover_ext: &str, dir: &Path) {
    let hero_path = dir.join("Hero.d2s");
    let hero = fs::read(&hero_path).unwrap();
    let ticket = open_ticket(&hero_path, "Hero", hero.clone());
    let admission = NativeAdmission::acquire(&ticket).unwrap();
    let _writeback = admission.into_writeback();
    let leftover = sibling(&hero_path, leftover_ext);
    // Write a truncated mid-write staging file while holding the slot reservation.
    fs::write(&leftover, &hero[..64]).unwrap();
    fs::create_dir(dir.join("ready")).unwrap();
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

fn native_loopback_session(upload: &[u8], replies: Vec<Vec<u8>>) -> Session {
    let (listener, addr) = bind_loopback();
    let expected = upload.to_vec();
    thread::scope(|scope| {
        let peer = scope.spawn(move || {
            let mut socket = accept_client(&listener);
            d2r::negotiate_server(&mut socket, NATIVE_PROFILE).unwrap();
            socket.write_all(&GREETING).unwrap();
            let mut request = [0u8; 37];
            socket.read_exact(&mut request).unwrap();
            let mut assembler = UploadAssembler::new_d2r();
            for index in 0..=expected.len() / PART_MAX {
                let start = index * PART_MAX;
                let count = (expected.len() - start).min(PART_MAX);
                let mut frame = vec![0u8; count + 7];
                socket.read_exact(&mut frame).unwrap();
                let ClientMessage::SaveUpload(part) = ClientMessage::decode(&frame).unwrap() else {
                    panic!("expected 0x6c")
                };
                assert_eq!(assembler.push(&part), Ok(count < PART_MAX));
            }
            assert_eq!(assembler.save(), Some(expected.as_slice()));
            let book = Codebook::default();
            let mut ready = ServerMessage::GameFlags(s2c::GameFlags {
                difficulty: 0,
                arena_flags: 0x0800,
                expansion: 1,
                ladder: 0,
            })
            .encode();
            ready.extend([0x00, 0x02]);
            socket.write_all(&book.deflate_frame(&ready).unwrap()).unwrap();
            let mut act = [0u8; 1];
            socket.read_exact(&mut act).unwrap();
            assert_eq!(act, [0x6b]);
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
        let session =
            Session::connect_open_d2r(addr, &logon, upload, TIMEOUT, NATIVE_PROFILE).unwrap();
        peer.join().unwrap();
        session
    })
}

#[test]
fn two_host_native_save_interruption_refuses_leftovers_then_completes_after_cleanup() {
    use crate::realm_ui::offline_roster::LocalCharacter;
    use crate::realm_ui::worker::tcpip as worker_tcpip;
    use d2_save::d2r::game_version::WARLOCK;
    use d2r_ui::frontend::CharacterRow;

    let module = module_path!().split_once("::").unwrap().1;
    let selector = format!(
        "{module}::two_host_native_save_interruption_refuses_leftovers_then_completes_after_cleanup"
    );
    if let Ok(spec) = std::env::var(KILLED_NATIVE_SAVE_CHILD_ENV) {
        let (ext, dir) = spec.split_once('|').unwrap();
        killed_native_save_child(ext, Path::new(dir));
        return;
    }

    for leftover_ext in ["tmp", "bak.tmp", "bak.prev"] {
        let root = Scratch::new("native-two-host");
        let dir_a = root.0.join("host-a");
        let dir_b = root.0.join("host-b");
        fs::create_dir(&dir_a).unwrap();
        fs::create_dir(&dir_b).unwrap();

        let original_a = hero_bytes("Hero", 1, 0x31);
        let prior_bak_a = hero_bytes("Hero", 0, 0x30);
        let path_a = dir_a.join("Hero.d2s");
        let bak_a = sibling(&path_a, "bak");
        fs::write(&path_a, &original_a).unwrap();
        fs::write(&bak_a, &prior_bak_a).unwrap();

        let original_b = hero_bytes("Hero", 1, 0x41);
        let path_b = dir_b.join("Hero.d2s");
        fs::write(&path_b, &original_b).unwrap();

        // 1. Kill Host A's process during write-back, leaving the truncated staging file.
        let mut child = ChildGuard(
            ProcessCommand::new(std::env::current_exe().unwrap())
                .args(["--exact", selector.as_str(), "--test-threads=1"])
                .env(
                    KILLED_NATIVE_SAVE_CHILD_ENV,
                    format!("{leftover_ext}|{}", dir_a.display()),
                )
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        wait_for_marker(&mut child.0, &dir_a.join("ready"));
        kill_and_reap(&mut child.0);

        let leftover_path = sibling(&path_a, leftover_ext);
        let leftover_leaf = leftover_path.file_name().unwrap().to_str().unwrap();
        assert_eq!(fs::read(&leftover_path).unwrap(), &original_a[..64]);

        // 2. Relaunch: both Host and Join paths in worker_tcpip::choose AND
        //    NativeAdmission refuse BEFORE upload and name the exact stale file.
        let listed_a = [LocalCharacter {
            row: CharacterRow {
                name: "Hero".into(),
                class: 7,
                level: 42,
                expansion: true,
                hardcore: true,
                ..Default::default()
            },
            path: path_a.clone(),
            progression: 1,
            native_edition: Some(WARLOCK),
            native_birth: Some(123_456),
            baal: [false; 3],
        }];
        for difficulty in [Some(0), None] {
            let err = worker_tcpip::choose(&listed_a, &listed_a, "Hero", difficulty).unwrap_err();
            assert!(
                err.contains("interrupted save")
                    && err.contains(leftover_leaf)
                    && err.contains("Move or delete"),
                "{err}"
            );
        }
        let blocked_ticket = open_ticket(&path_a, "Hero", original_a.clone());
        let admit_err = NativeAdmission::acquire(&blocked_ticket).err().unwrap();
        assert!(admit_err.to_string().contains(leftover_leaf), "{admit_err}");
        assert_eq!(fs::read(&path_a).unwrap(), original_a);
        assert_eq!(fs::read(&bak_a).unwrap(), prior_bak_a);
        assert_eq!(fs::read(&leftover_path).unwrap(), &original_a[..64]);

        // Meanwhile, Host B (unaffected peer) joins and saves cleanly over native TCP/IP.
        let checkpoint_b = hero_bytes("Hero", 2, 0x42);
        let final_b = hero_bytes("Hero", 3, 0x43);
        let mut frames_b: Vec<Vec<u8>> = return_parts(&checkpoint_b)
            .into_iter()
            .map(|p| ServerMessage::SavePart(p).encode())
            .collect();
        frames_b.push(vec![GAME_END]);
        frames_b.extend(
            return_parts(&final_b)
                .into_iter()
                .map(|p| ServerMessage::SavePart(p).encode()),
        );
        frames_b.push(vec![GAME_EXIT]);
        {
            let ticket_b = open_ticket(&path_b, "Hero", original_b.clone());
            let admit_b = NativeAdmission::acquire(&ticket_b).unwrap();
            let mut session_b = native_loopback_session(&ticket_b.save, frames_b);
            let _guards_b = admit_b.into_writeback();
            let mut raw = Vec::new();
            loop {
                session_b.next_world_frame(&mut raw).unwrap().unwrap();
                ticket_b.sink.frame(&raw);
                if raw == [GAME_END] {
                    break;
                }
            }
            drain_to_sink(&mut session_b, &mut raw, &ticket_b.sink);
            assert_eq!(
                ticket_b.sink.report(),
                SinkReport {
                    written: 2,
                    after_leave: 1,
                    ended: true,
                    ..Default::default()
                }
            );
            assert_eq!(fs::read(&path_b).unwrap(), final_b);
            assert_eq!(fs::read(sibling(&path_b, "bak")).unwrap(), checkpoint_b);
        }

        // 3. Remove the stale file on Host A by hand: Host A now passes readiness,
        //    admits, connects over native TCP/IP, writes back, and leaves no staging files.
        fs::remove_file(&leftover_path).unwrap();
        check_write_back_ready(&path_a).unwrap();
        let checkpoint_a = hero_bytes("Hero", 4, 0x34);
        let final_a = hero_bytes("Hero", 5, 0x35);
        let mut frames_a: Vec<Vec<u8>> = return_parts(&checkpoint_a)
            .into_iter()
            .map(|p| ServerMessage::SavePart(p).encode())
            .collect();
        frames_a.push(vec![GAME_END]);
        frames_a.extend(
            return_parts(&final_a)
                .into_iter()
                .map(|p| ServerMessage::SavePart(p).encode()),
        );
        frames_a.push(vec![GAME_EXIT]);
        {
            let ticket_a = open_ticket(&path_a, "Hero", original_a.clone());
            let admit_a = NativeAdmission::acquire(&ticket_a).unwrap();
            let mut session_a = native_loopback_session(&ticket_a.save, frames_a);
            let _guards_a = admit_a.into_writeback();
            let mut raw = Vec::new();
            loop {
                session_a.next_world_frame(&mut raw).unwrap().unwrap();
                ticket_a.sink.frame(&raw);
                if raw == [GAME_END] {
                    break;
                }
            }
            drain_to_sink(&mut session_a, &mut raw, &ticket_a.sink);
            assert_eq!(
                ticket_a.sink.report(),
                SinkReport {
                    written: 2,
                    after_leave: 1,
                    ended: true,
                    ..Default::default()
                }
            );
        }
        assert_eq!(fs::read(&path_a).unwrap(), final_a);
        assert_eq!(fs::read(&bak_a).unwrap(), checkpoint_a);
        for ext in ["tmp", "bak.tmp", "bak.prev"] {
            assert!(!sibling(&path_a, ext).try_exists().unwrap());
        }
    }
}
