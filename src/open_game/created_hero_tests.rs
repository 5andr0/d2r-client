//! Disconnected tests registered as a child of the offline creation flow.
//! Only the real publisher creates files. Both roster roots are fresh test directories.
#![cfg(all(test, windows, feature = "world"))]

use super::{Click, CreateNew, Flow, Step};
use crate::open_game::{create_new, validate_upload};
use crate::realm_ui::{
    offline_roster::{create_scan::Roots, saves_in},
    warlock_create::{Context, Identity},
    worker,
};
use crate::warlock_writer::{INPUTS, Input, Request, Writer, check_new_name};
use d2_gs::d2r::{ALL_CAPABILITIES, Profile};
use d2_save::d2r::game_version;
use d2r_assets::gamefiles;
use d2r_client_core::ruleset;
use d2r_ui::{
    assets::{Assets, GameReader},
    frontend::{
        TextKey,
        character_select::{CharacterSelect, RosterTab},
    },
};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

// Native startup selects one process-wide ruleset. Refuse an ordinary ignored-test sweep.
fn installed() -> Profile {
    static PROFILE: OnceLock<Profile> = OnceLock::new();
    *PROFILE.get_or_init(|| {
        let args = std::env::args().skip(1).collect::<Vec<_>>();
        let [mode, ignored, exact, serial, cases @ .., end, flag] = args.as_slice() else {
            panic!("run the dedicated realm --ignored --exact --test-threads=1 <cases> -- --d2r batch");
        };
        assert_eq!(
            [mode, ignored, exact, serial, end, flag].map(String::as_str),
            ["realm", "--ignored", "--exact", "--test-threads=1", "--", "--d2r"]
        );
        let module = module_path!().split_once("::").unwrap().1;
        assert!(
            !cases.is_empty()
                && cases.iter().all(|case| {
                    case.rsplit_once("::").is_some_and(|(path, name)| {
                        path == module
                            && matches!(
                                name,
                                "installed_93847_confirm_create_reload"
                                    | "installed_93847_stale_confirmations_preserve_original"
                            )
                    })
                })
        );
        ruleset::startup_args().unwrap();
        gamefiles::require();
        ruleset::bind_installed_profile().unwrap();
        let profile = ruleset::d2r_profile();
        assert_eq!(profile, Profile::new(93847, ALL_CAPABILITIES));
        profile
    })
}

fn writer(profile: Profile) -> Writer {
    let files = gamefiles::require();
    let raw = INPUTS.map(|name| {
        let path = if name == "dataversionbuild" {
            "data/global/dataversionbuild.txt".to_owned()
        } else {
            format!("data/global/excel/{name}.txt")
        };
        (
            name,
            files.read(&path).unwrap(),
            files.content_key_bytes(&path).unwrap(),
        )
    });
    let inputs = raw.each_ref().map(|(name, bytes, key)| Input {
        name: *name,
        bytes,
        key: *key,
    });
    Writer::from_installed(profile, &inputs).unwrap()
}

fn plain_dir(dir: &Path) {
    assert!(dir.is_absolute() && !dir.components().any(|c| c == std::path::Component::ParentDir));
    for part in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = fs::symlink_metadata(part).unwrap();
        assert!(meta.is_dir() && meta.file_attributes() & 0x400 == 0);
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let tmp = std::env::temp_dir();
        plain_dir(&tmp);
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let base = tmp.join(format!("created-hero-{}-{nonce}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let scratch = Self(base);
        for root in scratch.roots() {
            fs::create_dir(root.parent().unwrap()).unwrap();
            fs::create_dir(&root).unwrap();
            plain_dir(&root);
        }
        scratch
    }

    fn roots(&self) -> [PathBuf; 2] {
        ["bin", "work"].map(|dir| self.0.join(dir).join("d2r-saves"))
    }

    // Each submission owns a fresh strict snapshot. A display scan alone can hide a duplicate.
    fn submission(&self) -> Roots {
        let dirs = self.roots();
        let roots = Roots::explicit(&dirs).unwrap();
        assert_eq!(roots.read().unwrap(), saves_in(dirs));
        roots
    }

    // No staging file, recovery file, second slot or other change in either root.
    fn pristine(&self, slot: &Path, expected: &[u8]) {
        let entries: Vec<_> = self
            .roots()
            .into_iter()
            .flat_map(|p| fs::read_dir(p).unwrap())
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(entries, [slot.to_path_buf()]);
        let rows = self.submission().read().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path.as_os_str(), slot.as_os_str());
        assert_eq!(fs::read(slot).unwrap(), expected);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Only owned after the exclusive create_dir above succeeded.
        if let Err(err) = fs::remove_dir_all(&self.0) {
            if !std::thread::panicking() {
                panic!("could not clean up synthetic roster: {err}");
            }
        }
    }
}

struct Queue {
    profile: Profile,
    writer: Writer,
    pending: Option<String>,
}

impl CreateNew for Queue {
    fn verified_writer_profile(&self) -> Option<Profile> {
        Some(self.profile)
    }

    fn supports_no_replace(&self) -> bool {
        true
    }

    fn try_enqueue_new(&mut self, id: Identity<'_>) -> bool {
        assert_eq!(
            (id.profile, id.class, id.edition),
            (self.profile, 7, game_version::WARLOCK)
        );
        assert!(self.pending.replace(id.name.to_owned()).is_none());
        true
    }
}

impl Queue {
    fn new() -> Self {
        let profile = installed();
        Self {
            profile,
            writer: writer(profile),
            pending: None,
        }
    }

    // Confirm against the empty initial listing. Return an owned name only after the form closed.
    fn confirm(&mut self, assets: &Assets, name: &str) -> String {
        let mut select = CharacterSelect::default();
        select.set_roster(RosterTab::Offline);
        select.tcpip = Some(Default::default());
        let ctx = Context {
            native: Some(self.profile),
            select: &select,
            busy: false,
            rows: &[],
            strings: &assets.strings,
        };
        let mut flow = Flow::default();
        assert!(flow.open(&ctx, Some(&*self)));
        assert_eq!(
            flow.frame(&ctx, Some(&mut *self), &[], |_, _, _| Click::Select(7)),
            Step::Editing(Some(7))
        );
        let keys = name.chars().map(TextKey::Char).collect::<Vec<_>>();
        let step = flow.frame(&ctx, Some(&mut *self), &keys, |view, _, enabled| {
            assert!(enabled);
            assert_eq!((view.selected_class, view.name), (Some(7), name));
            Click::Create
        });
        assert_eq!(step, Step::Queued);
        let queued = self.pending.take().unwrap();
        assert_eq!(queued, name);
        queued
    }
}

fn request(name: &str, nonce: u32) -> Request<'_> {
    Request {
        name: name.as_bytes(),
        created: 1_700_000_000 + nonce,
        item_seed: 0x6720_0000 + nonce,
    }
}

#[test]
#[ignore = "dedicated native WINDOW process, installed 93847 inputs and isolated TEMP"]
fn installed_93847_confirm_create_reload() {
    let mut queue = Queue::new();
    let scratch = Scratch::new();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let name = queue.confirm(&assets, "Ash-VeilWarlock");
    let req = request(&name, 1);
    let expected = queue.writer.encode(req, &[]).unwrap();
    let roots = scratch.submission();
    assert!(roots.read().unwrap().is_empty());
    assert_eq!(roots.directory(), scratch.roots()[0].as_path());
    let mut scans = Vec::new();
    let slot = create_new::warlock(roots.directory(), &queue.writer, req, || {
        let rows = roots.refresh()?;
        scans.push(rows.clone());
        Ok(rows)
    })
    .unwrap();
    assert_eq!(slot.parent(), Some(roots.directory()));
    assert_eq!(scans, [vec![], vec![], vec![(name.clone(), slot.clone())]]);
    // Keep the accepted images pinned across the worker's preview read.
    let accepted = roots.read().unwrap();
    let looks = worker::local_looks(&accepted);
    assert_eq!(looks.len(), 1);
    assert_eq!((&looks[0].name, looks[0].class), (&name, 7));
    assert_eq!(roots.read().unwrap(), accepted);
    drop(roots);
    drop(queue);

    // A cold listing must resolve the same exact path without the publisher's cached result.
    let rows = scratch.submission().read().unwrap();
    assert_eq!(rows, accepted);
    let [hero] = rows.as_slice() else {
        panic!("expected exactly one created hero")
    };
    assert_eq!(hero.path.as_os_str(), slot.as_os_str());
    assert!(hero.row.expansion && !hero.row.dead && !hero.row.hardcore && !hero.row.ladder);
    assert_eq!((&hero.row.name, hero.row.class, hero.row.level), (&name, 7, 1));
    assert_eq!(
        (hero.native_edition, hero.progression, hero.max_difficulty()),
        (Some(game_version::WARLOCK), 0, 0)
    );
    let bytes = fs::read(&hero.path).unwrap();
    writer(installed()).verify(req, &bytes).unwrap();
    validate_upload(&bytes, &hero.row.name, hero.row.class, hero.native_edition).unwrap();
    scratch.pristine(&slot, &expected);
}

#[test]
#[ignore = "dedicated native WINDOW process, installed 93847 inputs and isolated TEMP"]
fn installed_93847_stale_confirmations_preserve_original() {
    let mut queue = Queue::new();
    let scratch = Scratch::new();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let [first, folded, different] = ["VeilAsh", "vEiLaSH", "Moon.Ash"].map(|name| queue.confirm(&assets, name));
    // Prepare the existing character through a separate one-root submission. This
    // models a work-directory save that predates the current two-root listing.
    let [primary, secondary] = scratch.roots();
    let earlier = [secondary];
    let original = request(&first, 2);
    let expected = queue.writer.encode(original, &[]).unwrap();
    let slot = {
        let roots = Roots::explicit(&earlier).unwrap();
        assert!(roots.read().unwrap().is_empty());
        create_new::warlock(roots.directory(), &queue.writer, original, || roots.refresh()).unwrap()
    };
    assert_eq!(slot.parent(), Some(earlier[0].as_path()));
    scratch.pristine(&slot, &expected);

    // Only the fresh cross-root scan can see the folded conflict. Distinguish a
    // real name refusal from an unrelated failure to stage or scan the directory.
    let stale = request(&folded, 3);
    let roots = scratch.submission();
    assert_eq!(roots.directory(), primary.as_path());
    let mut scans = 0;
    let err = create_new::warlock(roots.directory(), &queue.writer, stale, || {
        let rows = roots.refresh()?;
        assert_eq!(rows, [(first.clone(), slot.clone())]);
        scans += 1;
        Ok(rows)
    })
    .unwrap_err();
    assert_eq!(scans, 1);
    assert_eq!(err, check_new_name(stale.name, &[first.as_str()]).unwrap_err());
    drop(roots);
    scratch.pristine(&slot, &expected);

    // A different confirmed name reuses the first opaque slot inputs. Never replace that file.
    let collision = request(&different, 2);
    assert_ne!(queue.writer.encode(collision, &[first.as_str()]).unwrap(), expected);
    let roots = Roots::explicit(&earlier).unwrap();
    assert_eq!(roots.read().unwrap().len(), 1);
    assert!(create_new::warlock(roots.directory(), &queue.writer, collision, || roots.refresh()).is_err());
    drop(roots);
    scratch.pristine(&slot, &expected);
}
