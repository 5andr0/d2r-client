//! Windows CPU controls for the boundary between a creation offer, publication
//! and a later selection. Synthetic files only, no server or window.
use super::super::choose;
use super::{
    Creator, Request, Roots, Saves, Writer, create_new, installed_profile, installed_writer, next_generation,
    ordered, profile_93847,
};
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const NESTED: &str = "installed_93847_independent_offer_release_unblocks_nested_publisher";
const LATE: &str = "installed_93847_late_folded_peer_never_confirms_selection";
const BIRTH: &str = "installed_93847_changed_birth_requires_a_fresh_selection";

fn writer() -> Writer {
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        let module = module_path!().split_once("::").unwrap().1;
        let args: Vec<_> = std::env::args().skip(1).collect();
        let [mode, ignored, exact, serial, cases @ .., end, flag] = args.as_slice() else {
            panic!("run only this dedicated native test batch");
        };
        assert_eq!(
            [mode, ignored, exact, serial, end, flag].map(String::as_str),
            ["realm", "--ignored", "--exact", "--test-threads=1", "--", "--d2r"]
        );
        assert!(
            !cases.is_empty()
                && cases.iter().all(|case| {
                    case.rsplit_once("::")
                        .is_some_and(|(path, name)| path == module && [NESTED, LATE, BIRTH].contains(&name))
                })
        );
        crate::ruleset::startup_args().unwrap();
        d2r_assets::gamefiles::require();
        assert_eq!(installed_profile().unwrap(), profile_93847());
    });
    installed_writer(profile_93847()).unwrap()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let base = std::env::temp_dir();
        assert!(base.is_absolute());
        for path in base.ancestors() {
            let attrs = fs::symlink_metadata(path).unwrap();
            assert!(attrs.is_dir() && attrs.file_attributes() & 0x400 == 0);
        }
        let root = base.join(format!("publication-{}-{label}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn dirs(&self, nested: bool) -> [PathBuf; 2] {
        let primary = self.0.join("d2r-saves");
        fs::create_dir(&primary).unwrap();
        let base = if nested { &primary } else { &self.0 };
        let work = base.join("work");
        fs::create_dir(&work).unwrap();
        let secondary = work.join("d2r-saves");
        fs::create_dir(&secondary).unwrap();
        [primary, secondary]
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0) {
            if !std::thread::panicking() {
                panic!("could not remove owned test directory: {e}");
            }
        }
    }
}

fn req(name: &'static [u8], created: u32) -> Request<'static> {
    Request {
        name,
        created,
        item_seed: 1234,
    }
}

fn put(path: &Path, image: &[u8]) {
    let mut f = File::create_new(path).unwrap();
    f.write_all(image).unwrap();
    f.sync_all().unwrap();
}

fn publish_clean(writer: &Writer, dirs: &[PathBuf]) -> (Roots, PathBuf) {
    let roots = Roots::explicit(dirs).unwrap();
    assert!(roots.read().unwrap().is_empty());
    let request = req(b"Ash", 1_700_000_000);
    let mut passes = 0;
    let slot = create_new::warlock(roots.directory(), writer, request, || {
        passes += 1;
        roots.refresh()
    })
    .unwrap();
    assert_eq!(passes, 3);
    assert_eq!(slot.parent(), Some(dirs[0].as_path()));
    writer.verify(request, &fs::read(&slot).unwrap()).unwrap();
    let rows = roots.read().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, slot);
    assert_eq!(rows[0].row.name, "Ash");
    assert!(!dirs[0].join(".warlock-creating").try_exists().unwrap());
    (roots, slot)
}

#[test]
#[ignore = "dedicated native 93847 CPU batch with isolated TEMP"]
fn installed_93847_independent_offer_release_unblocks_nested_publisher() {
    let writer = writer();
    let scratch = Scratch::new("authority");
    let dirs = scratch.dirs(true);
    let primary = &dirs[0];
    let secondary = &dirs[1];
    let owner = Roots::explicit(&dirs).unwrap();
    assert!(owner.read().unwrap().is_empty());
    let stale = next_generation().unwrap();
    let generation = next_generation().unwrap();
    let mut creator = Creator::default();
    creator.latest = Some(generation);
    creator.offer = Some((generation, owner));
    // A delayed command must leave the current offer and its pins alone.
    assert!(creator.consume(stale).is_none());
    assert_eq!(creator.latest, Some(generation));
    assert_eq!(creator.offer.as_ref().map(|(id, _)| *id), Some(generation));
    let other = std::slice::from_ref(secondary);
    let contender = Roots::explicit(other).unwrap();
    assert!(contender.read().unwrap().is_empty());
    let mut passes = 0;
    let request = req(b"Ash", 1_700_000_000);
    let outcome = create_new::warlock(contender.directory(), &writer, request, || {
        let rows = contender.refresh()?;
        passes += 1;
        Ok(rows)
    });
    // This secondary belongs to a different outstanding offer. That offer
    // has no knowledge of the other publisher's choice of destination.
    let why = outcome.unwrap_err();
    assert_eq!(
        passes, 2,
        "both scans must succeed before the refused publication: {why}"
    );
    assert_eq!(why, std::io::Error::from_raw_os_error(32).to_string());
    assert!(fs::read_dir(secondary).unwrap().next().is_none());
    drop(contender);
    creator.invalidate();
    assert!(creator.consume(generation).is_none());
    let (_fresh, _) = publish_clean(&writer, other);
    assert_eq!(fs::read_dir(primary).unwrap().count(), 1);
}

#[test]
#[ignore = "dedicated native 93847 CPU batch with isolated TEMP"]
fn installed_93847_late_folded_peer_never_confirms_selection() {
    let writer = writer();
    let scratch = Scratch::new("late");
    let dirs = scratch.dirs(false);
    let roots = Roots::explicit(&dirs).unwrap();
    assert!(roots.read().unwrap().is_empty());
    let request = req(b"Ash", 1_700_000_000);
    let peer = dirs[1].join("different.d2s");
    let peer_bytes = writer.encode(req(b"aSH", 1_700_000_001), &[]).unwrap();
    let mut pass = 0;
    let result = create_new::warlock(roots.directory(), &writer, request, || {
        pass += 1;
        let rows = roots.refresh()?;
        // Simulate an import after the final pre-publication scan, without a
        // timing race or a forged scan result.
        if pass == 2 {
            put(&peer, &peer_bytes);
        }
        Ok(rows)
    });
    let why = result.unwrap_err();
    assert_eq!(pass, 3, "did not reach confirmation: {why}");
    assert!(why.contains("already published"), "{why}");
    assert!(roots.read().is_err());
    let slot = dirs[0].join(format!("warlock-{:08x}-{:08x}.d2s", request.created, request.item_seed));
    writer.verify(request, &fs::read(slot).unwrap()).unwrap();
    assert!(fs::read(peer).unwrap() == peer_bytes);
    let fresh = Roots::explicit(&dirs).unwrap().read().unwrap();
    assert_eq!(fresh.len(), 2);
    assert!(ordered(fresh).is_err());
}

#[test]
#[ignore = "dedicated native 93847 CPU batch with isolated TEMP"]
fn installed_93847_changed_birth_requires_a_fresh_selection() {
    let writer = writer();
    let scratch = Scratch::new("identity");
    let dirs = scratch.dirs(false);
    let (roots, slot) = publish_clean(&writer, &dirs);
    let listed = roots.read().unwrap();
    let saves = Saves::In(dirs.to_vec());
    let before_swap = saves.read();
    assert_eq!(before_swap, listed);
    let first = fs::read(&slot).unwrap();
    let (_, original) = choose(&listed, &before_swap, "Ash", Some(0)).unwrap();
    assert!(original == first);
    let replacement = writer.encode(req(b"Ash", 1_700_000_001), &[]).unwrap();
    assert_ne!(&first[28..32], &replacement[28..32]);
    let retained = dirs[0].join("retained.bin");
    fs::rename(&slot, &retained).unwrap();
    put(&slot, &replacement);
    // The creation scanner retains exact bytes. Ordinary Play receives a new
    // scan and the rows that were displayed before the external replacement.
    assert!(roots.read().is_err());
    let fresh = saves.read();
    assert_eq!(fresh.len(), 1);
    // Exercise both slots in time independently for Host and Join. In the
    // second case the file changed after the ordinary scan but before read.
    let checks = [Some(0), None].map(|difficulty| {
        let (_, bytes) = choose(&fresh, &fresh, "Ash", difficulty).unwrap();
        assert!(bytes == replacement);
        let before_scan = choose(&listed, &fresh, "Ash", difficulty).is_err();
        let after_scan = choose(&listed, &before_swap, "Ash", difficulty).is_err();
        (before_scan, after_scan)
    });
    assert!(fs::read(retained).unwrap() == first);
    assert!(fs::read(slot).unwrap() == replacement);
    assert_eq!(
        checks,
        [(true, true); 2],
        "expected rejection (before scan, after scan) for Host and Join"
    );
}
