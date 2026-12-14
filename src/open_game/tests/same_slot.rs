//! Independent local tickets over synthetic save images. No game files or socket.
use super::super::*;
use super::return_parts;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let tag = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("open-slot-{}-{tag}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn changed(image: &[u8], offset: usize, value: u8) -> Vec<u8> {
    let mut next = image.to_vec();
    next[offset] = value;
    let checksum = d2_save::save_header::checksum(&next);
    next[12..16].copy_from_slice(&checksum.to_le_bytes());
    next
}

fn fresh(path: &Path) -> OpenGame {
    static TABLES: std::sync::LazyLock<TxtSaveTables> = std::sync::LazyLock::new(TxtSaveTables::default);
    let save = fs::read(path).unwrap();
    let target = Target::native(&save, &TABLES);
    assert!(matches!(target, Target::Native(_)));
    OpenGame {
        address: Ipv4Addr::LOCALHOST,
        port: 4321,
        character: "Hero".into(),
        save: Arc::new(save),
        sink: SaveSink::with_target(path.to_owned(), target),
    }
}

fn occupied(ticket: &OpenGame) {
    let error = NativeAdmission::acquire(ticket).err().expect("concurrent logon");
    assert!(error.to_string().contains("already in use"), "{error}");
    refused(&ticket.sink, &error);
    let report = ticket.sink.wait_ended(Duration::ZERO);
    assert!(report.ended && report.errors.is_empty());
    assert_eq!(report.join_failed, Some((None, error.to_string())));
    assert_eq!((report.written, report.after_leave), (0, 0));
}

fn send(sink: &SaveSink, bytes: &[u8]) {
    for part in return_parts(bytes) {
        sink.frame(&ServerMessage::SavePart(part).encode());
    }
}

#[test]
fn competing_logon_cannot_block_a_terminal_hardcore_save() {
    for prior in [false, true] {
        let dir = Scratch::new();
        let slot = dir.0.join("Hero.d2s");
        let game = OpenGame::synthetic_ticket(slot.clone());
        fs::write(&slot, game.save.as_slice()).unwrap();
        let backup = sibling(&slot, "bak");
        if prior {
            fs::write(&backup, changed(&game.save, 0x15, 1)).unwrap();
        }

        let pending = NativeAdmission::acquire(&game).unwrap();
        occupied(&fresh(&slot));
        let active = pending.into_writeback();
        occupied(&fresh(&slot));

        // The real sink gets only one terminal image. No successful retry
        // after dropping the competing reader can disguise a failed rename.
        let death = changed(&game.save, 0x14, 0x0c);
        game.sink.left();
        send(&game.sink, &death);
        game.sink.frame(&[GAME_EXIT]);
        let report = game.sink.report();
        assert!(report.ended && report.errors.is_empty(), "{report:?}");
        assert_eq!((report.written, report.after_leave), (1, 1));
        assert_eq!(fs::read(&slot).unwrap(), death);
        assert_eq!(fs::read(&backup).unwrap(), *game.save);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
        drop(active);
        // A stale ticket still fails after the lease is gone.
        let stale = OpenGame::synthetic_ticket(slot.clone());
        let error = NativeAdmission::acquire(&stale).err().unwrap();
        assert!(error.to_string().contains("changed"));
        assert_eq!(fs::read(&slot).unwrap(), death);
    }
}

#[test]
fn slot_survives_checkpoint_and_releases_without_blocking_a_neighbor() {
    let dir = Scratch::new();
    let slot = dir.0.join("Hero.d2s");
    let other = dir.0.join("Copy.d2s");
    let game = OpenGame::synthetic_ticket(slot.clone());
    for path in [&slot, &other] {
        fs::write(path, game.save.as_slice()).unwrap();
    }
    let pending = NativeAdmission::acquire(&game).unwrap();
    drop(pending);
    let active = NativeAdmission::acquire(&game).unwrap().into_writeback();
    // Same character and identical image, but an independent directory entry.
    let neighbor = NativeAdmission::acquire(&fresh(&other)).unwrap();
    let checkpoint = changed(&game.save, 0x15, 5);
    send(&game.sink, &checkpoint);
    assert_eq!(fs::read(&slot).unwrap(), checkpoint);
    occupied(&fresh(&slot));
    let mut alias = fresh(&slot);
    Arc::get_mut(&mut alias.sink).unwrap().path = dir.0.join("HERO.D2S");
    occupied(&alias);

    let last = changed(&checkpoint, 0x15, 10);
    game.sink.left();
    send(&game.sink, &last);
    game.sink.frame(&[GAME_EXIT]);
    let report = game.sink.report();
    assert!(report.ended && report.errors.is_empty(), "{report:?}");
    assert_eq!((report.written, report.after_leave), (2, 1));
    assert_eq!(fs::read(&slot).unwrap(), last);
    assert_eq!(fs::read(sibling(&slot, "bak")).unwrap(), checkpoint);
    assert_eq!(fs::read(&other).unwrap(), *game.save);
    drop(active);
    drop(NativeAdmission::acquire(&fresh(&slot)).unwrap());
    drop(neighbor);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 3);
}

// Keep one contender alive across a checkpoint and a normal Leave. The
// child's stdin gates each step. Acknowledgements include its actual PID,
// so an empty libtest selection or an early exit cannot pass this case.
fn expect_slot_refusal(game: &OpenGame) {
    game.assert_local_refusal();
    let (code, message) = game.sink.report().join_failed.unwrap();
    assert_eq!(code, None);
    assert!(message.contains("already in use"), "{message}");
}

fn contender(leaf: &str) {
    use std::io::Read;

    // Accept only the numeric leaf generated by this module's Scratch.
    let (owner, tag) = leaf.strip_prefix("open-slot-").unwrap().split_once('-').unwrap();
    let owner = owner.parse::<u32>().unwrap();
    let tag = tag.parse::<usize>().unwrap();
    let pid = std::process::id();
    assert_ne!(pid, owner);
    let dir = std::env::temp_dir().join(format!("open-slot-{owner}-{tag}"));
    let meta = fs::symlink_metadata(&dir).unwrap();
    assert!(meta.is_dir() && !linked(&meta));
    let slot = dir.join("Hero.d2s");
    let original = OpenGame::synthetic_ticket(slot.clone());
    let checkpoint = changed(&original.save, 0x15, 5);
    let last = changed(&checkpoint, 0x15, 10);
    let mut pipe = std::io::stdin().lock();
    let mut signal = |step: &str, next: u8| {
        fs::create_dir(dir.join(format!("{pid}-{step}"))).unwrap();
        let mut command = [0];
        pipe.read_exact(&mut command).unwrap();
        assert_eq!(command, [next]);
    };

    let copy = NativeAdmission::acquire(&OpenGame::synthetic_ticket(dir.join("Copy.d2s"))).unwrap();
    let before = fresh(&slot);
    assert_eq!(before.save, original.save);
    expect_slot_refusal(&before);
    signal("blocked", b'C');

    let current = fresh(&slot);
    assert_eq!(*current.save, checkpoint);
    expect_slot_refusal(&current);
    signal("checkpoint", b'R');

    // The slot is free. The stale image must still fail the byte check.
    original.assert_local_refusal();
    assert!(original.sink.report().join_failed.unwrap().1.contains("changed"));
    let retry = fresh(&slot);
    assert_eq!(*retry.save, last);
    let active = NativeAdmission::acquire(&retry).unwrap().into_writeback();
    signal("admitted", b'D');
    drop(active);
    drop(copy);
    signal("released", b'Q');
}

struct Contender(std::process::Child, Instant);

impl Drop for Contender {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl Contender {
    fn wait_for(&mut self, dir: &Path, step: &str) {
        let marker = dir.join(format!("{}-{step}", self.0.id()));
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                assert!(
                    step == "exit" && status.success(),
                    "child exited before {step}: {status}"
                );
                return;
            }
            if step != "exit" && marker.is_dir() {
                return;
            }
            assert!(Instant::now() < self.1, "timed out waiting for {step}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn advance(&mut self, command: u8) {
        use std::io::Write;
        self.0.stdin.as_mut().unwrap().write_all(&[command]).unwrap();
    }
}

#[test]
fn competing_process_retries_after_the_final_save() {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CHILD: &str = "D2R_OPEN_SLOT_TEST_CHILD";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let module = module_path!().split_once("::").unwrap().1;
    let selector = format!("{module}::competing_process_retries_after_the_final_save");
    let args = ["--exact", selector.as_str(), "--test-threads=1"];
    if let Some(leaf) = std::env::var_os(CHILD) {
        assert!(std::env::args_os().skip(1).eq(args.map(std::ffi::OsString::from)));
        return contender(leaf.to_str().unwrap());
    }

    let dir = Scratch::new();
    let slot = dir.0.join("Hero.d2s");
    let other = dir.0.join("Copy.d2s");
    let game = OpenGame::synthetic_ticket(slot.clone());
    for path in [&slot, &other] {
        fs::write(path, game.save.as_slice()).unwrap();
    }
    let active = NativeAdmission::acquire(&game).unwrap().into_writeback();
    let mut child = Contender(
        Command::new(std::env::current_exe().unwrap())
            .args(args)
            .env(CHILD, dir.0.file_name().unwrap())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
        Instant::now() + Duration::from_secs(30),
    );
    child.wait_for(&dir.0, "blocked");
    expect_slot_refusal(&fresh(&other));
    let checkpoint = changed(&game.save, 0x15, 5);
    send(&game.sink, &checkpoint);
    child.advance(b'C');
    child.wait_for(&dir.0, "checkpoint");

    let last = changed(&checkpoint, 0x15, 10);
    game.sink.left();
    send(&game.sink, &last);
    game.sink.frame(&[GAME_EXIT]);
    let report = game.sink.wait_ended(Duration::ZERO);
    assert!(report.ended && report.errors.is_empty(), "{report:?}");
    assert_eq!((report.written, report.after_leave), (2, 1));
    drop(active);
    child.advance(b'R');
    child.wait_for(&dir.0, "admitted");
    expect_slot_refusal(&fresh(&slot));
    child.advance(b'D');
    child.wait_for(&dir.0, "released");

    // Reacquire while the child is alive so process exit cannot hide a leak.
    for path in [&slot, &other] {
        drop(NativeAdmission::acquire(&fresh(path)).unwrap());
    }
    child.advance(b'Q');
    child.wait_for(&dir.0, "exit");
    assert_eq!(fs::read(&slot).unwrap(), last);
    assert_eq!(fs::read(sibling(&slot, "bak")).unwrap(), checkpoint);
    assert_eq!(fs::read(&other).unwrap(), *game.save);
    assert!(!sibling(&other, "bak").exists());
}

#[test]
fn identical_leaf_names_in_independent_roots_keep_distinct_saves() {
    // Separate clients can each have a single unambiguous Hero in their own roster.
    let first = Scratch::new();
    let second = Scratch::new();
    let [a, b] = [&first, &second].map(|root| {
        let saves = root.0.join("d2r-saves");
        fs::create_dir(&saves).unwrap();
        let game = OpenGame::synthetic_ticket(saves.join("Hero.d2s"));
        fs::write(&game.sink.path, game.save.as_slice()).unwrap();
        game
    });
    assert_eq!(a.save, b.save);
    let left = NativeAdmission::acquire(&a).unwrap();
    let right = NativeAdmission::acquire(&b).unwrap();
    let left = left.into_writeback();
    let right = right.into_writeback();

    let checkpoint = |game: &OpenGame, progress| {
        let image = changed(&game.save, 0x15, progress);
        send(&game.sink, &image);
        let path = &game.sink.path;
        assert_eq!(fs::read(path).unwrap(), image);
        assert_eq!(fs::read(sibling(path, "bak")).unwrap(), *game.save);
        expect_slot_refusal(&fresh(path));
        image
    };
    let a_saved = checkpoint(&a, 5);
    assert_eq!(fs::read(&b.sink.path).unwrap(), *b.save);
    assert!(!sibling(&b.sink.path, "bak").exists());
    let b_saved = checkpoint(&b, 6);

    let finish = |game: &OpenGame, progress| {
        let image = changed(&game.save, 0x15, progress);
        game.sink.left();
        send(&game.sink, &image);
        game.sink.frame(&[GAME_EXIT]);
        let report = game.sink.wait_ended(Duration::ZERO);
        assert!(report.ended && report.errors.is_empty(), "{report:?}");
        assert_eq!((report.written, report.after_leave), (2, 1));
        image
    };
    let a_last = finish(&a, 9);
    drop(left);
    let reopened = NativeAdmission::acquire(&fresh(&a.sink.path)).unwrap();
    expect_slot_refusal(&fresh(&b.sink.path));
    let b_last = finish(&b, 10);
    drop(right);
    drop(reopened);
    for (game, last, backup) in [(&a, a_last, a_saved), (&b, b_last, b_saved)] {
        let path = &game.sink.path;
        assert_eq!(fs::read(path).unwrap(), last);
        assert_eq!(fs::read(sibling(path, "bak")).unwrap(), backup);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
        drop(NativeAdmission::acquire(&fresh(path)).unwrap());
    }
}

#[test]
fn junction_at_the_save_leaf_refuses_logon_and_releases_the_slot() {
    // This directory reparse point needs no permission to create file symlinks.
    let root = Scratch::new();
    let other = Scratch::new();
    let slot = root.0.join("Hero.d2s");
    let original = root.0.join("original");
    let game = OpenGame::synthetic_ticket(slot.clone());
    fs::write(&slot, game.save.as_slice()).unwrap();
    let target = other.0.join("Hero.d2s");
    fs::write(&target, game.save.as_slice()).unwrap();
    fs::rename(&slot, &original).unwrap();
    test_junction::create(&slot, &other.0);
    game.assert_local_refusal();
    assert!(linked(&fs::symlink_metadata(&slot).unwrap()));
    assert_eq!(fs::read(&target).unwrap(), *game.save);
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 2);
    fs::remove_dir(&slot).unwrap();
    fs::rename(&original, &slot).unwrap();
    assert_eq!(fs::read(&target).unwrap(), *game.save);
    drop(NativeAdmission::acquire(&fresh(&slot)).unwrap());
}

#[test]
#[ignore = "requires Windows file symlink creation rights in the private test directory"]
fn identical_bytes_behind_a_file_symlink_refuse_logon_and_writeback() {
    use std::os::windows::fs::symlink_file;

    for during_play in [false, true] {
        let root = Scratch::new();
        let other = Scratch::new();
        let slot = root.0.join("Hero.d2s");
        let target = other.0.join("Hero.d2s");
        let original = root.0.join("original");
        let game = OpenGame::synthetic_ticket(slot.clone());
        let backup = changed(&game.save, 0x15, 1);
        fs::write(&slot, game.save.as_slice()).unwrap();
        fs::write(sibling(&slot, "bak"), &backup).unwrap();
        fs::write(&target, game.save.as_slice()).unwrap();

        // A byte comparison alone would accept this substitution at either boundary.
        let guard = during_play.then(|| NativeAdmission::acquire(&game).unwrap().into_writeback());
        fs::rename(&slot, &original).unwrap();
        symlink_file(&target, &slot).unwrap();
        assert_eq!(fs::read(&slot).unwrap(), *game.save);
        if during_play {
            game.sink.left();
            send(&game.sink, &changed(&game.save, 0x15, 5));
            game.sink.frame(&[GAME_EXIT]);
            let report = game.sink.wait_ended(Duration::ZERO);
            assert!(report.ended && report.join_failed.is_none(), "{report:?}");
            assert_eq!((report.written, report.after_leave), (0, 0));
            assert_eq!(report.errors.len(), 1, "{report:?}");
            assert!(report.errors[0].contains("not a regular file"), "{report:?}");
        } else {
            game.assert_local_refusal();
        }
        assert!(fs::symlink_metadata(&slot).unwrap().file_type().is_symlink());
        assert_eq!(fs::canonicalize(&slot).unwrap(), fs::canonicalize(&target).unwrap());
        assert_eq!(fs::read(&original).unwrap(), *game.save);
        assert_eq!(fs::read(&target).unwrap(), *game.save);
        assert_eq!(fs::read(sibling(&slot, "bak")).unwrap(), backup);
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 3);
        assert_eq!(fs::read_dir(&other.0).unwrap().count(), 1);
        drop(guard);

        fs::remove_file(&slot).unwrap();
        fs::rename(&original, &slot).unwrap();
        drop(NativeAdmission::acquire(&fresh(&slot)).unwrap());
    }
}
