//! Synthetic envelopes exercise receipt ownership and the gates before decoding.
//! The item decoder tests build complete item lists independently.
use super::*;
use d2_save::save_header::{HEADER_LEN, MAGIC, VERSION, checksum};
use std::fs;

fn seal(data: &mut [u8]) {
    let len = data.len() as u32;
    data[8..12].copy_from_slice(&len.to_le_bytes());
    let sum = checksum(data);
    data[12..16].copy_from_slice(&sum.to_le_bytes());
}

fn image(level: u8) -> Vec<u8> {
    let mut b = vec![0; HEADER_LEN];
    b[..4].copy_from_slice(&MAGIC);
    b[4..8].copy_from_slice(&VERSION.to_le_bytes());
    b[20..24].copy_from_slice(b"Hero");
    b[36] = 0x20;
    b[40] = 2;
    b[43] = level;
    b[44] = 42;
    b[136..168].fill(0xff);
    b[136 + 10] = 1;
    seal(&mut b);
    b
}

fn start(d: &Path) -> Arc<SaveSink> {
    let path = d.join("Hero.d2s");
    let upload = image(1);
    fs::write(&path, &upload).unwrap();
    SaveSink::for_upload(path, &upload)
}

fn send(sink: &SaveSink, b: &[u8]) {
    for part in return_parts(b) {
        sink.frame(&ServerMessage::SavePart(part).encode());
    }
}

fn exit(sink: &Arc<SaveSink>) {
    sink.frame(&[GAME_EXIT]);
    sink.end();
    assert!(sink.wait_ended(Duration::ZERO).ended);
    retire(sink);
}

#[test]
fn latest_committed_return_is_bound_to_retired_sink_once() {
    let d = dir("worn-commit");
    let sink = start(&d);
    let last = image(4);
    send(&sink, &image(2));
    sink.left();
    send(&sink, &image(3));
    send(&sink, &last);
    assert!(sink.take_receipt(&sink.path, "Hero", 2, &last).is_none());
    sink.frame(&[GAME_EXIT]);
    assert!(sink.take_receipt(&sink.path, "Hero", 2, &last).is_none());
    sink.end();
    let report = sink.wait_ended(Duration::ZERO);
    retire(&sink);
    let (receipt, seen) = sink.take_receipt(&sink.path, "Hero", 2, &last).unwrap();
    assert_eq!(seen, report);
    assert_eq!((seen.written, seen.after_leave), (3, 2));
    assert_eq!(receipt.upload.as_slice(), image(1));
    assert_eq!(receipt.returned.unwrap().as_slice(), last);
    assert_eq!(fs::read(&sink.path).unwrap(), last);
    assert_eq!(fs::read(sibling(&sink.path, "bak")).unwrap(), image(3));
    assert!(sink.confirmed_worn(&sink.path, "Hero", 2, &last).is_empty());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn unchanged_final_save_shares_the_upload_and_still_needs_an_exit() {
    let d = dir("worn-unchanged");
    let sink = start(&d);
    let same = image(1);
    sink.left();
    send(&sink, &same);
    exit(&sink);
    let (receipt, _) = sink.take_receipt(&sink.path, "Hero", 2, &same).unwrap();
    assert!(Arc::ptr_eq(&receipt.upload, receipt.returned.as_ref().unwrap()));
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn mismatch_consumes_evidence_without_reopening_the_file() {
    let d = dir("worn-selection");
    let last = image(2);
    let mut changed = last.clone();
    changed[HEADER_LEN - 1] ^= 1;
    seal(&mut changed);
    for (path, name, class, bytes) in [
        ("Other.d2s", "Hero", 2, &last),
        ("Hero.d2s", "hero", 2, &last),
        ("Hero.d2s", "Hero", 1, &last),
        ("Hero.d2s", "Hero", 2, &changed),
    ] {
        let sink = start(&d);
        sink.left();
        send(&sink, &last);
        exit(&sink);
        assert!(sink.take_receipt(&d.join(path), name, class, bytes).is_none());
        assert!(sink.take_receipt(&sink.path, "Hero", 2, &last).is_none());
    }
    let sink = start(&d);
    sink.left();
    send(&sink, &last);
    exit(&sink);
    fs::remove_file(&sink.path).unwrap();
    assert!(sink.take_receipt(&sink.path, "Hero", 2, &last).is_some());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn checkpoints_aborted_transfers_and_failed_writes_cannot_supply_gear() {
    let d = dir("worn-abort");
    let b = image(2);
    let first = ServerMessage::SavePart(return_parts(&b)[0].clone()).encode();
    let checkpoint = start(&d);
    send(&checkpoint, &b);
    checkpoint.left();
    exit(&checkpoint);
    assert!(checkpoint.take_receipt(&checkpoint.path, "Hero", 2, &b).is_none());

    let crossing = start(&d);
    crossing.frame(&first);
    crossing.left();
    crossing.frame(&ServerMessage::SavePart(return_parts(&b)[1].clone()).encode());
    exit(&crossing);
    assert_eq!(crossing.report().after_leave, 1);
    assert!(crossing.take_receipt(&crossing.path, "Hero", 2, &b).is_none());

    let restarted = start(&d);
    restarted.left();
    restarted.frame(&first);
    send(&restarted, &b);
    exit(&restarted);
    assert_eq!(fs::read(&restarted.path).unwrap(), b);
    assert!(restarted.take_receipt(&restarted.path, "Hero", 2, &b).is_none());

    let failed = start(&d);
    failed.left();
    send(&failed, &b);
    fs::write(sibling(&failed.path, "tmp"), b"occupied").unwrap();
    send(&failed, &image(3));
    exit(&failed);
    assert_eq!(failed.report().errors.len(), 1);
    assert_eq!(fs::read(&failed.path).unwrap(), b);
    assert!(failed.take_receipt(&failed.path, "Hero", 2, &b).is_none());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn permissive_classic_assembly_does_not_authorize_an_inconsistent_sequence() {
    let d = dir("worn-frames");
    let b = image(2);
    for (flag, size_delta) in [(0, 0), (2, 0), (1, 1)] {
        let sink = start(&d);
        sink.left();
        let mut parts = return_parts(&b);
        parts[0].first_part = flag;
        parts[0].save_size += size_delta;
        for part in parts {
            sink.frame(&ServerMessage::SavePart(part).encode());
        }
        exit(&sink);
        assert_eq!(sink.report().after_leave, 1);
        assert_eq!(fs::read(&sink.path).unwrap(), b);
        assert!(sink.take_receipt(&sink.path, "Hero", 2, &b).is_none());
    }
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn missing_exit_late_exit_rejection_and_partial_tail_discard_receipt() {
    let d = dir("worn-exit");
    let b = image(2);
    for tail in [
        vec![],
        vec![GAME_EXIT, 0],
        ServerMessage::SystemError(s2c::SystemError { error_code: BAD_FILE }).encode(),
        vec![SAVE_PART],
        ServerMessage::SavePart(return_parts(&b)[0].clone()).encode(),
    ] {
        let sink = start(&d);
        sink.left();
        send(&sink, &b);
        if tail.is_empty() {
            sink.end();
        } else {
            sink.frame(&tail);
        }
        exit(&sink);
        assert!(sink.take_receipt(&sink.path, "Hero", 2, &b).is_none());
    }
    let late = start(&d);
    late.left();
    send(&late, &b);
    assert!(!late.wait_ended(Duration::ZERO).ended);
    retire(&late);
    exit(&late);
    assert!(late.take_receipt(&late.path, "Hero", 2, &b).is_none());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn invalid_or_empty_identity_does_not_reach_installed_tables() {
    let d = dir("worn-header");
    let mut wrong = image(2);
    wrong[44] ^= 1;
    seal(&mut wrong);
    let mut empty = image(2);
    empty[136 + 10] = 0xff;
    seal(&mut empty);
    let mut corrupt = image(2);
    corrupt[12] ^= 1;
    for b in [wrong, empty, corrupt] {
        let sink = start(&d);
        sink.left();
        send(&sink, &b);
        exit(&sink);
        assert!(sink.take_receipt(&sink.path, "Hero", 2, &b).is_none());
    }
    let sink = SaveSink::new(d.join("Hero.d2s"));
    sink.left();
    send(&sink, &image(2));
    exit(&sink);
    assert!(sink.take_receipt(&sink.path, "Hero", 2, &image(2)).is_none());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn projection_checks_original_content_keys_and_skips_unknown_builds() {
    use d2r_assets::pool::md5;
    use std::cell::Cell;
    let marker = b"\xef\xbb\xbf93847\r\n";
    for key in [None, Some([0; 16]), Some(md5(b"93847")), Some(md5(marker))] {
        let reads = Cell::new(0);
        let result = worn_receipt::project(
            |_| key,
            |path| {
                reads.set(reads.get() + 1);
                match reads.get() {
                    1 => Some(marker.to_vec()),
                    2 => {
                        assert_eq!(path, d2r_assets::item_catalog::ITEMSTATCOST);
                        Some(b"stale table".to_vec())
                    }
                    _ => panic!("read past first invalid key"),
                }
            },
        );
        assert!(result.is_none());
        assert_eq!(
            reads.get(),
            if key == Some(md5(marker)) {
                2
            } else {
                usize::from(key.is_some_and(|k| k != [0; 16]))
            }
        );
    }
    for bad in [b"12345".as_slice(), b"93847\0", b"093847", b"93847 95032"] {
        assert!(
            worn_receipt::project(
                |_| Some(md5(bad)),
                |path| {
                    assert_eq!(path, "data/global/dataversionbuild.txt");
                    Some(bad.to_vec())
                }
            )
            .is_none()
        );
    }
}
