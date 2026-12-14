//! Exercise the real decision before any socket or presentation is created.
use super::*;
use crate::open_game::{self as open, SaveSink};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

mod shared_refusal;
mod shared_stream;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("open-admission-{}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn initial() -> WorkerReport {
    WorkerReport {
        attempts: 0,
        startup_sent: false,
        cleanup: Cleanup::Complete,
    }
}

impl OpenGame {
    pub(crate) fn assert_bootstrap_refusal(&self) {
        use d2_gs::system_error::{code::ILLEGAL_JOIN, system_error_key};

        let mut report = initial();
        let (route, admission) = begin_logon(AdmissionMode::NativeTcpip, 7, Some(self), &mut report).unwrap();
        assert_eq!(route, LogonRoute::NativeOpen(self.save.as_slice()));
        let _guard = admission.unwrap().into_writeback();
        let key = system_error_key(ILLEGAL_JOIN, false);
        let detail = format!("D2GS refused the join with code {ILLEGAL_JOIN} ({key}) while waiting for GameFlags");
        let error = io::Error::new(io::ErrorKind::ConnectionRefused, detail);
        report.cleanup = open_logon_failed(&route, &self.sink, &error);
        assert_eq!(report.attempts, 1);
        assert!(!report.startup_sent && matches!(report.cleanup, Cleanup::Complete));
    }

    pub(crate) fn assert_local_refusal(&self) {
        let mut report = initial();
        let error = begin_logon(AdmissionMode::NativeTcpip, 7, Some(self), &mut report).err().unwrap();
        assert_eq!(report.attempts, 0);
        assert!(!report.startup_sent && matches!(report.cleanup, Cleanup::Complete));
        let end = self.sink.wait_ended(Duration::ZERO);
        assert!(end.ended && end.errors.is_empty());
        assert_eq!(end.join_failed, Some((None, error.to_string())));
        assert_eq!((end.written, end.after_leave), (0, 0));
    }
}

#[test]
fn post_selection_changes_fail_locally_and_a_fresh_ticket_can_retry() {
    let scratch = Scratch::new();
    let path = scratch.0.join("slot.d2s");
    let backup = open::sibling(&path, "bak");
    let original = OpenGame::synthetic_ticket(path.clone());
    fs::write(&backup, original.save.as_slice()).unwrap();
    // An intervening hardcore death and a same-identity opaque body change
    // both have valid checksums. Neither may be replaced by the cached upload.
    for offset in [0x14, 900] {
        let game = OpenGame::synthetic_ticket(path.clone());
        fs::write(&path, game.save.as_slice()).unwrap();
        let mut replacement = game.save.as_ref().clone();
        replacement[offset] ^= 8;
        let sum = d2_save::save_header::checksum(&replacement);
        replacement[12..16].copy_from_slice(&sum.to_le_bytes());
        fs::write(&path, &replacement).unwrap();
        game.assert_local_refusal();
        assert_eq!(fs::read(&path).unwrap(), replacement);
        assert_eq!(fs::read(&backup).unwrap(), *original.save);
    }
    fs::remove_file(&path).unwrap();
    OpenGame::synthetic_ticket(path.clone()).assert_local_refusal();
    assert!(!path.exists());
    fs::write(&path, original.save.as_slice()).unwrap();
    // Even an unchanged file must not be used while a writer holds it open.
    let writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
    OpenGame::synthetic_ticket(path.clone()).assert_local_refusal();
    drop(writer);
    let mut report = initial();
    let (route, admission) = begin_logon(AdmissionMode::NativeTcpip, 7, Some(&original), &mut report).unwrap();
    assert_eq!(route, LogonRoute::NativeOpen(original.save.as_slice()));
    assert!(admission.is_some());
    assert_eq!(report.attempts, 1);
    assert!(matches!(report.cleanup, Cleanup::Unverified(NetworkUnverified::Logon)));
    drop(admission);
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 2);
}

#[test]
fn identical_bytes_behind_a_replaced_parent_are_not_authority() {
    let scratch = Scratch::new();
    let link = scratch.0.join("roster");
    let other = scratch.0.join("moved");
    fs::create_dir(&link).unwrap();
    let game = OpenGame::synthetic_ticket(link.join("slot.d2s"));
    fs::write(&game.sink.path, game.save.as_slice()).unwrap();
    fs::rename(&link, &other).unwrap();
    open::test_junction::create(&link, &other);
    game.assert_local_refusal();
    fs::remove_dir(&link).unwrap();
    assert_eq!(fs::read(other.join("slot.d2s")).unwrap(), *game.save);
}

#[test]
fn classic_and_realm_routes_do_not_reserve_a_native_destination() {
    let game = OpenGame {
        address: std::net::Ipv4Addr::LOCALHOST,
        port: 4123,
        character: "Hero".into(),
        save: std::sync::Arc::new(vec![1]),
        sink: SaveSink::new(PathBuf::new()),
    };
    for choice in [None, Some(&game)] {
        let mut report = initial();
        let (route, admission) = begin_logon(AdmissionMode::Classic, 0, choice, &mut report).unwrap();
        assert_eq!(
            route,
            if choice.is_some() {
                LogonRoute::ClassicOpen(&[1])
            } else {
                LogonRoute::Realm
            }
        );
        assert!(admission.is_none());
        assert_eq!(report.attempts, 1);
    }
    assert!(!game.sink.report().ended);
}
