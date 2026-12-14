//! Synthetic native returns. The scripted peer observes Leave before sending the suffix.
//! Only the peer knows this ordering. Session reports complete messages to the sink.
use super::super::{native_identity, seal};
use super::{
    Codebook, GAME_END, GAME_EXIT, GREETING, GameLogon, OPEN_GAME_ID, PART_MAX, Profile, ServerMessage, Session,
    SinkReport, TIMEOUT, altered, character, check, d2r, dir, drain_to_sink, feed, fs, native, observe_with,
    read_upload, return_parts, s2c, sibling,
};
use d2_gs::d2gs::{Command, WorldEvent};
use d2_gs::d2gs_compression::CLIENT_INFLATE_LIMIT;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::thread;
use std::time::{Duration, Instant};

const E1: [u8; 6] = [d2r::WARLOCK_STATE, 1, 0, 0, 0, 0];
const EXIT: [u8; 3] = [GAME_END, 0x05, GAME_EXIT];
const INTERRUPTED: &str = "a new 3.4 save interrupted an incomplete return";

fn frames(save: &[u8]) -> Vec<Vec<u8>> {
    return_parts(save).into_iter().map(|p| ServerMessage::SavePart(p).encode()).collect()
}

// The ordinary transfer fixture sends everything before returning Session. Here the
// peer needs a barrier in the middle of a B3, independent of OS packet coalescing.
fn exchange(
    name: &str,
    before: &[Vec<u8>],
    pending: &[u8],
    after: &[Vec<u8>],
    checkpoint: Option<&[u8]>,
    final_save: &[u8],
) -> (SinkReport, usize) {
    let d = dir(name);
    let path = d.join("Hero.d2s");
    let upload = character(1000);
    fs::write(&path, &upload).unwrap();
    let sink = native(&path, &upload);
    let profile = Profile::new(93847, d2r::ALL_CAPABILITIES);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let drops = thread::scope(|scope| {
        let peer = scope.spawn(|| {
            let deadline = Instant::now() + TIMEOUT;
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(1))
                    }
                    Err(e) => panic!("accept: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(TIMEOUT)).unwrap();
            socket.set_write_timeout(Some(TIMEOUT)).unwrap();
            d2r::negotiate_server(&mut socket, profile).unwrap();
            socket.write_all(&GREETING).unwrap();
            read_upload(&mut socket, &upload);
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
            let mut command = [0];
            socket.read_exact(&mut command).unwrap();
            assert_eq!(command, [0x6b]);
            let mut block = before.concat();
            block.extend_from_slice(pending);
            assert!(block.len() <= CLIENT_INFLATE_LIMIT);
            socket.write_all(&book.deflate_frame(&block).unwrap()).unwrap();
            socket.read_exact(&mut command).unwrap();
            assert_eq!(command, [0x69]);
            for block in after {
                socket.write_all(&book.deflate_frame(block).unwrap()).unwrap();
            }
        });
        let logon = GameLogon {
            game_hash: 0,
            game_token: OPEN_GAME_ID,
            character_class: 7,
            locale: 0,
            character_name: "Hero",
        };
        let mut session = Session::connect_open_d2r(address, &logon, &upload, TIMEOUT, profile).unwrap();
        assert_eq!(session.d2r_profile(), Some(profile));
        assert!(session.is_compressed());
        let mut raw = Vec::new();
        for expected in before {
            let event = session.next_world_frame(&mut raw).unwrap().unwrap();
            assert_eq!(&raw, expected);
            if raw == E1 {
                assert!(matches!(event, WorldEvent::Other(d2r::WARLOCK_STATE)));
            }
            observe_with(&raw, || Some(sink.clone()));
        }
        assert!(!session.world_event_buffered());
        let err = session.try_next_world_frame(&mut raw).unwrap_err();
        assert!(matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut));
        let r = sink.report();
        assert!(!r.ended && r.errors.is_empty() && r.join_failed.is_none(), "{r:?}");
        assert_eq!((r.written, r.after_leave), (u32::from(checkpoint.is_some()), 0));
        if let Some(save) = checkpoint {
            check(&path, save, &upload);
        } else {
            assert_eq!(fs::read(&path).unwrap(), upload);
            assert!(!sibling(&path, "bak").try_exists().unwrap());
        }
        assert_eq!(session.dropped_frames(), 0);
        session.send(Command::Leave).unwrap();
        drain_to_sink(&mut session, &mut raw, &sink);
        let tail = after.last().unwrap();
        if tail.as_slice() == [GAME_EXIT] || tail.ends_with(&EXIT) {
            assert_eq!(raw, [GAME_EXIT]);
        } else {
            assert_eq!(&raw, frames(final_save).last().unwrap());
        }
        peer.join().unwrap();
        session.dropped_frames()
    });
    let r = sink.report();
    assert!(r.ended && r.join_failed.is_none(), "{r:?}");
    assert_eq!(r.written, 1 + u32::from(checkpoint.is_some()));
    check(&path, final_save, checkpoint.unwrap_or(&upload));
    fs::remove_dir_all(d).unwrap();
    (r, drops)
}

#[test]
fn first_part_credit_tracks_complete_delivery_across_leave() {
    let save = character(958);
    let packets = frames(&save);
    assert_eq!(packets.iter().map(Vec::len).collect::<Vec<_>>(), [262, 262, 262, 200]);
    let first = &packets[0];
    for prefixes in 0..=2 {
        for cut in [0, 1, 2, 7, 8, first.len() - 1, first.len()] {
            let mut before = Vec::new();
            for i in 0..prefixes {
                before.push(frames(&altered(&save, 0x1b, 40 + i)).remove(0));
            }
            before.push(E1.to_vec());
            let complete = cut == first.len();
            if complete {
                before.push(first.clone());
            }
            let pending = if complete { &[][..] } else { &first[..cut] };
            let mut suffix = packets.concat().split_off(cut);
            suffix.extend(EXIT);
            let (r, drops) = exchange("split-b3", &before, pending, &[suffix], None, &save);
            assert_eq!(drops, 0);
            if complete {
                assert_eq!(r.after_leave, 0);
                assert_eq!(r.errors, ["the game ended without a final 3.4 save after the checkpoint"]);
            } else {
                // Receipt accounting only. Even a buffered header has no start time in the sink API.
                assert_eq!(r.after_leave, 1, "cut={cut} prefixes={prefixes}");
                assert!(r.errors.is_empty(), "{r:?}");
            }
        }
    }
}

#[test]
fn superseded_checkpoint_then_distinct_drain_rotates_once_per_image() {
    let checkpoint = character(958);
    let last = altered(&checkpoint, 900, checkpoint[900] ^ 1);
    let mut before = vec![frames(&character(990)).remove(0), E1.to_vec()];
    before.extend(frames(&checkpoint));
    let mut after = frames(&last).concat();
    after.extend(EXIT);
    let (r, drops) = exchange("split-clean", &before, &[], &[after], Some(&checkpoint), &last);
    assert_eq!((drops, r.after_leave), (0, 1));
    assert!(r.errors.is_empty(), "{r:?}");
}

#[test]
fn eof_inside_next_b3_does_not_confirm_the_previous_write() {
    let save = character(958);
    let mut after = frames(&save).concat();
    after.extend_from_slice(&frames(&character(991))[0][..7]);
    let (r, drops) = exchange("split-eof", &[E1.to_vec()], &[], &[after], None, &save);
    assert_eq!((drops, r.after_leave), (0, 1));
    assert_eq!(r.errors, ["the connection ended before confirming a final 3.4 save"]);
}

#[test]
fn dropped_block_is_visible_in_session_even_with_an_exact_exit() {
    let save = character(958);
    let after = [frames(&save).concat(), vec![0; CLIENT_INFLATE_LIMIT + 1], EXIT.to_vec()];
    let (r, drops) = exchange("split-drop", &[E1.to_vec()], &[], &after, None, &save);
    assert_eq!((drops, r.after_leave), (1, 1));
    assert_eq!(r.errors, ["a dropped network block left the final 3.4 save unconfirmed"]);
}

#[test]
fn dropped_later_save_cannot_confirm_an_earlier_write() {
    let save = character(958);
    // A complete, distinct return fits the compressed frame. Its B3 headers
    // take the inflated block over the limit, hiding the whole return.
    let mut later = character(CLIENT_INFLATE_LIMIT);
    later[0x1b] += 1;
    later[888..].fill(0);
    seal(&mut later);
    assert_eq!(native_identity(&later).unwrap(), native_identity(&save).unwrap());
    let lost = frames(&later).concat();
    assert!(lost.len() > CLIENT_INFLATE_LIMIT);
    let after = [frames(&save).concat(), lost, vec![GAME_EXIT]];
    let (r, drops) = exchange("split-drop-later", &[E1.to_vec()], &[], &after, None, &save);
    assert_eq!((drops, r.written, r.after_leave), (1, 1, 1));
    assert_eq!(r.errors, ["a dropped network block left the final 3.4 save unconfirmed"]);
}

#[test]
fn a_drop_before_a_complete_final_return_does_not_disqualify_it() {
    let save = character(958);
    let ambiguous = [vec![0; CLIENT_INFLATE_LIMIT + 1], frames(&save).concat(), EXIT.to_vec()];
    let (r, drops) = exchange("split-drop-ambiguous", &[E1.to_vec()], &[], &ambiguous, None, &save);
    assert_eq!((drops, r.written, r.after_leave), (1, 1, 1));
    assert_eq!(r.errors, [DROP_WARNING]);

    // A complete message separates the gap from the first save part.
    let after = [vec![0; CLIENT_INFLATE_LIMIT + 1], E1.to_vec(), frames(&save).concat(), EXIT.to_vec()];
    let (r, drops) = exchange("split-drop-before", &[E1.to_vec()], &[], &after, None, &save);
    assert_eq!((drops, r.after_leave), (1, 1));
    assert!(r.errors.is_empty(), "{r:?}");
}

const DROP_WARNING: &str = "a dropped network block left the final 3.4 save unconfirmed";

fn sparse_returns() -> (Vec<u8>, Vec<u8>) {
    let mut earlier = character(CLIENT_INFLATE_LIMIT);
    earlier[888..].fill(0);
    seal(&mut earlier);
    let later = altered(&earlier, 0x1b, 43);
    assert_ne!(earlier, later);
    assert_eq!(native_identity(&earlier).unwrap(), native_identity(&later).unwrap());
    (earlier, later)
}

fn assert_dropped_block(block: &[u8]) {
    use d2_gs::d2gs_compression::{CompressionError, SERVER_DEFLATE_LIMIT, frame_size};

    // Eight B3 headers push the sparse image over the client limit. Check
    // that the peer can send it intact and only the inflate bound rejects it.
    assert_eq!(CLIENT_INFLATE_LIMIT, 1976);
    assert_eq!(block.len(), 2032);
    let book = Codebook::default();
    let frame = book.deflate_frame(block).unwrap();
    let (prefix, total) = frame_size(&frame).unwrap().unwrap();
    assert_eq!((prefix, total), (2, frame.len()));
    let payload = &frame[prefix..];
    assert!(payload.len() <= SERVER_DEFLATE_LIMIT);
    assert_eq!(book.inflate(payload, block.len()).unwrap(), block);
    assert_eq!(
        book.inflate(payload, CLIENT_INFLATE_LIMIT),
        Err(CompressionError::OutputFull)
    );
}

fn gap_inside_return(name: &str, cut: usize) {
    let (earlier, later) = sparse_returns();
    let parts = frames(&earlier);
    assert_eq!((parts.len(), parts[0].len()), (8, 262));
    let a = parts.concat();
    let b = frames(&later).concat();
    assert_ne!(a[..cut], b[..cut]);
    assert_eq!(a[cut..], b[cut..]);

    // The full stream is A then B. Skipping one block splices A's prefix
    // onto B's identical suffix, leaving a valid but stale A.
    let lost = [&a[cut..], &b[..cut]].concat();
    assert_dropped_block(&lost);
    let mut after = Vec::new();
    let pending = if cut == parts[0].len() {
        after.push(parts[0].clone());
        &[][..]
    } else {
        &a[..cut]
    };
    after.push(lost);
    after.extend(b[cut..].chunks(512).map(<[u8]>::to_vec));
    after.push(vec![GAME_EXIT]);
    let (r, drops) = exchange(name, &[E1.to_vec()], pending, &after, None, &earlier);
    assert_eq!((drops, r.written, r.after_leave), (1, 1, 1));
    assert_eq!(r.errors, [DROP_WARNING]);
}

#[test]
fn drop_with_first_part_buffered_across_leave_cannot_confirm_the_write() {
    // Seven header bytes and the save through its level byte.
    gap_inside_return("split-drop-buffered", 35);
}

#[test]
fn drop_between_complete_drain_parts_cannot_confirm_the_write() {
    gap_inside_return("split-drop-parts", 262);
}

#[test]
fn drop_before_drain_warns_even_when_only_exact_exit_remains() {
    let d = dir("split-drop-in-play");
    let path = d.join("Hero.d2s");
    let upload = character(1000);
    fs::write(&path, &upload).unwrap();
    let sink = native(&path, &upload);
    let (checkpoint, later) = sparse_returns();
    let parts = frames(&checkpoint);
    let lost = frames(&later).concat();
    assert_dropped_block(&lost);
    let mut blocks = parts.clone();
    blocks.extend([lost, vec![GAME_END], vec![GAME_EXIT]]);
    let mut session = super::session(93847, &upload, false, blocks).unwrap();
    assert!(session.is_compressed());
    let mut raw = Vec::new();
    for expected in parts {
        session.next_world_frame(&mut raw).unwrap().unwrap();
        assert_eq!(raw, expected);
        observe_with(&raw, || Some(sink.clone()));
    }
    assert_eq!(session.dropped_frames(), 0);
    session.next_world_frame(&mut raw).unwrap().unwrap();
    assert_eq!(raw, [GAME_END]);
    observe_with(&raw, || Some(sink.clone()));
    assert_eq!(session.dropped_frames(), 1);
    let r = sink.report();
    assert!(!r.ended && r.join_failed.is_none() && r.errors.is_empty(), "{r:?}");
    assert_eq!((r.written, r.after_leave), (1, 0));
    check(&path, &checkpoint, &upload);

    drain_to_sink(&mut session, &mut raw, &sink);
    assert_eq!(raw, [GAME_EXIT]);
    assert_eq!(session.dropped_frames(), 1);
    let r = sink.report();
    assert!(r.ended && r.join_failed.is_none(), "{r:?}");
    assert_eq!((r.written, r.after_leave), (1, 0));
    check(&path, &checkpoint, &upload);
    fs::remove_dir_all(d).unwrap();
    assert_eq!(r.errors, [DROP_WARNING]);
}

fn restart(candidate: &[u8], count: usize) -> SinkReport {
    let d = dir("split-prefix");
    let path = d.join("Hero.d2s");
    let upload = character(1000);
    let last = character(963);
    fs::write(&path, &upload).unwrap();
    let original_backup = character(970);
    fs::write(sibling(&path, "bak"), &original_backup).unwrap();
    let sink = native(&path, &upload);
    let packets = frames(candidate);
    assert!((1..=packets.len()).contains(&count));
    for part in &packets[..count] {
        if count < packets.len() {
            assert_eq!(part.len(), PART_MAX + 7);
        }
        sink.frame(part);
    }
    assert_eq!(sink.report().written, 0);
    check(&path, &upload, &original_backup);
    sink.left();
    feed(&sink, &last);
    sink.frame(&[GAME_EXIT]);
    let r = sink.report();
    assert!(r.ended && r.join_failed.is_none(), "{r:?}");
    assert_eq!((r.written, r.after_leave), (1, 1));
    check(&path, &last, &upload);
    fs::remove_dir_all(d).unwrap();
    r
}

#[test]
fn visible_prefix_defects_and_complete_rejections_preserve_the_upload() {
    let valid = character(888);
    native_identity(&valid).unwrap();
    assert!(restart(&valid, 3).errors.is_empty());
    let short = |len: usize| {
        let mut bytes = valid[..len].to_vec();
        seal(&mut bytes);
        bytes
    };
    assert_eq!(restart(&short(833), 1).errors, [INTERRUPTED]);
    assert_eq!(restart(&altered(&valid, 0x12b, b'Z'), 2).errors, [INTERRUPTED]);
    for (field, candidate, count) in [
        ("size", short(834), 1),
        ("stats", altered(&valid, 0x19, 0), 1),
        ("skills", altered(&valid, 0x1a, 0), 1),
        ("quests", altered(&valid, 403, 0), 2),
        ("waypoints", altered(&valid, 701, 0), 3),
    ] {
        assert!(native_identity(&candidate).is_err(), "{field}");
        let complete = restart(&candidate, frames(&candidate).len());
        assert_eq!(complete.errors.len(), 1, "{field}: {complete:?}");
        assert!(complete.errors[0].contains("was not written"), "{complete:?}");
        // The current prefix guard promises identity checks only. Record the
        // warning separately from the hard assertion that no bad bytes rotate.
        let partial = restart(&candidate, count);
        eprintln!("{field} abandoned after {count} parts, warnings={:?}", partial.errors);
        if !partial.errors.is_empty() {
            assert_eq!(partial.errors, [INTERRUPTED], "{field}");
        }
    }
}
