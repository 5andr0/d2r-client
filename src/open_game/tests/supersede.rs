//! Native returns split across another player's departure and our own leave.
use super::super::*;
use super::{dir, return_parts};
use std::fs;

fn game(dir: &Path) -> OpenGame {
    let game = OpenGame::synthetic_ticket(dir.join("Hero.d2s"));
    fs::write(&game.sink.path, game.save.as_slice()).unwrap();
    game
}

fn snapshot(game: &OpenGame, tag: u8) -> Vec<u8> {
    // Change the opaque suffix so the first part differs only in its checksum.
    let mut image = game.save[..958].to_vec();
    image[900] = tag;
    image[8..12].copy_from_slice(&958u32.to_le_bytes());
    seal(&mut image);
    image
}

fn seal(image: &mut [u8]) {
    let checksum = d2_save::save_header::checksum(image);
    image[12..16].copy_from_slice(&checksum.to_le_bytes());
}

fn send(sink: &SaveSink, image: &[u8], parts: usize) {
    for part in return_parts(image).into_iter().take(parts) {
        sink.frame(&ServerMessage::SavePart(part).encode());
    }
}

fn complete(sink: &SaveSink, image: &[u8]) {
    send(sink, image, usize::MAX);
}

fn files(sink: &SaveSink, primary: &[u8], backup: &[u8]) {
    assert_eq!(fs::read(&sink.path).unwrap(), primary);
    assert_eq!(fs::read(sibling(&sink.path, "bak")).unwrap(), backup);
}

#[test]
fn survivor_checkpoint_restarts_then_the_final_save_rotates_the_backup() {
    let d = dir("survivor-restart");
    let g = game(&d);
    let sink = &g.sink;
    let first = snapshot(&g, 1);
    let checkpoint = snapshot(&g, 2);
    let last = snapshot(&g, 3);
    assert_ne!(first[12..16], checkpoint[12..16]);
    send(sink, &first, 1);
    assert_eq!(fs::read(&sink.path).unwrap(), g.save.as_slice());
    assert!(!sibling(&sink.path, "bak").exists());
    complete(sink, &checkpoint);
    files(sink, &checkpoint, &g.save);
    assert_eq!(sink.report(), SinkReport { written: 1, ..Default::default() });

    sink.left();
    complete(sink, &last);
    sink.frame(&[GAME_END]);
    sink.frame(&[GAME_EXIT]);
    assert_eq!(sink.report(), SinkReport { written: 2, after_leave: 1, ended: true, ..Default::default() });
    files(sink, &last, &checkpoint);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn final_save_can_replace_an_in_flight_checkpoint_across_leave_or_host_stop() {
    for host_stop in [false, true] {
        let d = dir("survivor-drain");
        let g = game(&d);
        let sink = &g.sink;
        send(sink, &snapshot(&g, 1), 2);
        if host_stop {
            sink.frame(&[GAME_END]);
        }
        sink.left();
        // The new image can have a different size.
        let mut last = g.save.as_ref().clone();
        last[900] ^= 1;
        seal(&mut last);
        complete(sink, &last);
        sink.frame(&[GAME_EXIT]);
        assert_eq!(sink.report(), SinkReport { written: 1, after_leave: 1, ended: true, ..Default::default() });
        files(sink, &last, &g.save);
        fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn malformed_or_foreign_prefix_keeps_its_interruption_warning() {
    for offset in [0, 4, 8, 0x14, 0x18, 0x1c, 0xf8, 0x12b] {
        let d = dir("survivor-bad-prefix");
        let g = game(&d);
        let sink = &g.sink;
        let mut bad = snapshot(&g, 1);
        bad[offset] ^= if offset == 0x14 { 4 } else { 1 };
        seal(&mut bad);
        send(sink, &bad, if offset == 0x12b { 2 } else { 1 });
        let next = snapshot(&g, 2);
        complete(sink, &next);
        sink.frame(&[GAME_EXIT]);
        let report = sink.report();
        assert_eq!(report.errors, ["a new 3.4 save interrupted an incomplete return"], "{offset:#x}");
        files(sink, &next, &g.save);
        fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn replacement_must_finish_and_pass_the_original_identity_checks() {
    for truncated in [false, true] {
        let d = dir("survivor-unfinished");
        let g = game(&d);
        let sink = &g.sink;
        send(sink, &snapshot(&g, 1), 1);
        let mut next = snapshot(&g, 2);
        let reason = if truncated {
            send(sink, &next, 2);
            "before all parts"
        } else {
            next[0x1c] ^= 1;
            seal(&mut next);
            complete(sink, &next);
            "different character"
        };
        sink.frame(&[GAME_EXIT]);
        sink.end();
        let report = sink.report();
        assert_eq!((report.written, report.errors.len()), (0, 1), "{report:?}");
        assert!(report.ended && report.errors[0].contains(reason), "{report:?}");
        assert_eq!(fs::read(&sink.path).unwrap(), g.save.as_slice());
        assert!(!sibling(&sink.path, "bak").exists());
        fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn a_second_terminal_first_part_still_reports_interruption() {
    for host_stop in [false, true] {
        let d = dir("survivor-final");
        let g = game(&d);
        let sink = &g.sink;
        send(sink, &snapshot(&g, 1), 1);
        if host_stop {
            sink.frame(&[GAME_END]);
        } else {
            sink.left();
        }
        send(sink, &snapshot(&g, 2), 1);
        assert!(sink.report().errors.is_empty());
        sink.left();
        let final_save = snapshot(&g, 3);
        complete(sink, &final_save);
        sink.frame(&[GAME_EXIT]);
        let report = sink.report();
        assert_eq!((report.written, report.after_leave), (1, 1));
        assert_eq!(report.errors, ["a new 3.4 save interrupted an incomplete return"]);
        files(sink, &final_save, &g.save);
        fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn refused_upload_cannot_be_reopened_by_restarted_returns() {
    let d = dir("survivor-refused");
    let g = game(&d);
    let sink = &g.sink;
    sink.frame(&ServerMessage::SystemError(s2c::SystemError { error_code: BAD_FILE }).encode());
    let refused = sink.report();
    assert!(refused.ended && matches!(refused.join_failed, Some((Some(BAD_FILE), _))));
    send(sink, &snapshot(&g, 1), 1);
    complete(sink, &snapshot(&g, 2));
    assert_eq!(sink.report(), refused);
    assert_eq!(fs::read(&sink.path).unwrap(), g.save.as_slice());
    assert!(!sibling(&sink.path, "bak").exists());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn classic_restarts_keep_their_existing_size_and_backup_rules() {
    let d = dir("classic-restart");
    let path = d.join("Hero.d2s");
    fs::write(&path, b"uploaded").unwrap();
    let sink = SaveSink::with_target(path, Target::Classic);
    sink.left();
    send(&sink, &[1; 700], 1);
    complete(&sink, &[2; 600]);
    sink.frame(&[GAME_EXIT]);
    assert_eq!(sink.report(), SinkReport { written: 1, after_leave: 1, ended: true, ..Default::default() });
    files(&sink, &[2; 600], b"uploaded");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_checkpoint_spanning_leave_is_written_but_never_credited_as_final() {
    // No restart, the replacement itself crosses, or a later checkpoint crosses.
    for prefix_count in 0..=2 {
        for exit in [false, true] {
            let d = dir("survivor-crossing");
            let g = game(&d);
            let sink = &g.sink;
            let previous = snapshot(&g, 2);
            if prefix_count > 0 {
                send(sink, &snapshot(&g, 1), 1);
            }
            if prefix_count == 2 {
                complete(sink, &previous);
            }
            let crossing = snapshot(&g, 3);
            send(sink, &crossing, 1);
            sink.left();
            for part in return_parts(&crossing).into_iter().skip(1) {
                sink.frame(&ServerMessage::SavePart(part).encode());
            }
            if exit {
                sink.frame(&[GAME_EXIT]);
            }
            sink.end();
            let report = sink.report();
            assert!(report.ended && report.join_failed.is_none());
            assert_eq!(report.written, if prefix_count == 2 { 2 } else { 1 });
            assert_eq!(report.after_leave, 0);
            assert_eq!(report.errors.len(), 1, "{report:?}");
            files(sink, &crossing, if prefix_count == 2 { previous.as_slice() } else { g.save.as_slice() });
            fs::remove_dir_all(d).unwrap();
        }
    }
}

#[test]
fn a_restarted_checkpoint_alone_cannot_confirm_departure() {
    let d = dir("survivor-no-final");
    let g = game(&d);
    let sink = &g.sink;
    send(sink, &snapshot(&g, 1), 1);
    let replacement = snapshot(&g, 2);
    complete(sink, &replacement);
    sink.left();
    sink.frame(&[GAME_EXIT]);
    let report = sink.report();
    assert_eq!((report.written, report.after_leave), (1, 0));
    assert!(report.ended && report.errors.len() == 1, "{report:?}");
    files(sink, &replacement, &g.save);
    fs::remove_dir_all(d).unwrap();
}

struct Drain(std::collections::VecDeque<io::Result<Vec<u8>>>);

impl LeaveSession for Drain {
    fn send_leave(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn set_drain_timeout(&self) -> io::Result<()> {
        Ok(())
    }

    fn read_return(&mut self, raw: &mut Vec<u8>, _: bool) -> io::Result<bool> {
        let Some(next) = self.0.pop_front() else { return Ok(false) };
        *raw = next?;
        Ok(true)
    }
}

#[test]
fn truncated_drain_after_a_good_write_still_needs_an_exact_exit() {
    for restart in [false, true] {
        for tail in [None, Some(Err(io::Error::from(io::ErrorKind::UnexpectedEof))), Some(Ok(vec![GAME_EXIT, 1]))] {
            let d = dir("survivor-truncated");
            let g = game(&d);
            let sink = &g.sink;
            if restart {
                send(sink, &snapshot(&g, 1), 1);
            }
            let last = snapshot(&g, 2);
            let mut session = Drain(return_parts(&last).into_iter().map(|p| Ok(ServerMessage::SavePart(p).encode())).collect());
            session.0.extend(tail);
            drain_to_sink(&mut session, &mut Vec::new(), sink);
            let report = sink.report();
            assert_eq!((report.written, report.after_leave), (1, 1));
            assert!(report.ended && report.errors.len() == 1, "{report:?}");
            files(sink, &last, &g.save);
            fs::remove_dir_all(d).unwrap();
        }
    }
}

#[test]
fn a_successful_final_write_cannot_clear_a_previous_failure() {
    let d = dir("survivor-prior-error");
    let g = game(&d);
    let sink = &g.sink;
    send(sink, &snapshot(&g, 1), 1);
    let mut broken = snapshot(&g, 2);
    broken[12] ^= 1;
    complete(sink, &broken);
    let prior = sink.report().errors;
    assert_eq!(prior.len(), 1);
    assert_eq!(sink.report().written, 0);
    sink.left();
    let last = snapshot(&g, 3);
    complete(sink, &last);
    sink.frame(&[GAME_EXIT]);
    let report = sink.report();
    assert_eq!((report.written, report.after_leave), (1, 1));
    assert_eq!(report.errors, prior);
    files(sink, &last, &g.save);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn short_or_impossible_checkpoint_headers_cannot_authorize_a_clean_restart() {
    for case in 0..3 {
        let d = dir("survivor-short");
        let g = game(&d);
        let sink = &g.sink;
        let mut first = return_parts(&snapshot(&g, 1)).remove(0);
        match case {
            0 => first.data.truncate(20),
            1 => {
                first.save_size = 833;
                first.data[8..12].copy_from_slice(&833u32.to_le_bytes());
            }
            _ => first.data[0x1b] = 0,
        }
        sink.frame(&ServerMessage::SavePart(first).encode());
        sink.left();
        let last = snapshot(&g, 2);
        complete(sink, &last);
        sink.frame(&[GAME_EXIT]);
        let report = sink.report();
        assert_eq!(report.errors, ["a new 3.4 save interrupted an incomplete return"]);
        files(sink, &last, &g.save);
        fs::remove_dir_all(d).unwrap();
    }
}
