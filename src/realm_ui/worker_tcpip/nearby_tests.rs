//! Exercise the real process rules and nearby roots up to the last local check
//! before hosting or resolving a peer. Never start the warm worker.
use super::{SaveSink, Saves, choose, live, offline_roster::create_scan};
use crate::{realm_ui, ruleset};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::{env, fs, process};

const CHILD: &str = "D2R_TEST_NEARBY_PARENT";
const MIXED: &str = "D2R_TEST_NEARBY_MIXED";
const REJECT: &str = "D2R_TEST_NEARBY_REJECT";
const ORIGINAL: &str = "D2R_STABLE_ORIGINAL_EXE";
const TEST: &str =
    "realm_ui::worker::tcpip::nearby_tests::split_saves_nearby_startup_host_and_join";
const ARGS: [&str; 5] = ["realm", "--exact", "--test-threads=1", "--nocapture", TEST];
const LEAVES: [&str; 2] = ["1.14d-saves", "d2r-saves"];

fn scratch(pid: u32) -> PathBuf {
    env::temp_dir().join(format!("tcpip-nearby-{pid}"))
}

fn probe(root: &Path) {
    let bin = root.join("bin");
    let cwd = root.join("work");
    let exe = bin.join("nearby.exe");
    assert_eq!(
        env::var_os("LOCALAPPDATA").as_deref(),
        Some(root.as_os_str())
    );
    assert_eq!(env::current_dir().unwrap(), cwd);
    assert_eq!(
        env::current_exe().unwrap().canonicalize().unwrap(),
        exe.canonicalize().unwrap()
    );

    // libtest treats realm and the trailing switch as additional exact filters.
    // The test name is the only one that matches. Each process selects rules once.
    let args = ruleset::startup_args().unwrap();
    let native = ruleset::d2r();
    let mut expected = ARGS.to_vec();
    if native {
        expected.push("--");
    }
    assert_eq!(args, expected);
    let options = if native {
        realm_ui::d2r_options(&[])
    } else {
        realm_ui::options(&[])
    };
    assert!(options.unwrap().tcpip_game());

    let stable = env::var_os("D2R_STABLE_PATH").is_none();
    let mixed = env::var_os(MIXED).is_some();
    if mixed && env::var_os("D2R_STABLE_CHILD").is_none() {
        // Prove the parent really did start under the alternate spelling.
        assert_eq!(env::current_exe().unwrap(), root.join("BiN").join("NearBy.EXE"));
    }
    d2r_client_core::stablepath::enter();
    assert_eq!(
        env::var_os("D2R_STABLE_CHILD").is_some(),
        stable,
        "stable launch fell back in place"
    );
    eprintln!("nearby executable {:?}", env::current_exe().unwrap());

    let reject = env::var(REJECT).ok();
    if let Some(case) = reject.as_deref() {
        use d2r_client_core::stablepath::original_program;
        let child = env::current_exe().unwrap();
        let app = root.join("d2r-client").join("app").join("nearby.exe");
        let original = PathBuf::from(env::var_os(ORIGINAL).unwrap());
        match case {
            "wrong-original" => {
                assert_eq!(child, app);
                assert_eq!(original, root.join("other").join("nearby.exe"));
                assert!(original.is_file());
                assert_ne!(original.canonicalize().unwrap(), exe.canonicalize().unwrap());
            }
            "linked-original" => {
                assert_eq!(child, app);
                assert_eq!(original, root.join("alternate").join("app").join("nearby.exe"));
                assert_eq!(original.canonicalize().unwrap(), exe.canonicalize().unwrap());
            }
            "other-junction" => {
                assert_eq!(child, root.join("alternate").join("app").join("nearby.exe"));
                // Only the launch location differs. The real link must pass in this environment.
                assert_eq!(original_program(&app), Some(original));
            }
            _ => panic!("unexpected case {case}"),
        }
        assert_eq!(original_program(&child), None, "{case}");
    }

    // The default worker prepares only the executable siblings. Stage identical
    // slot names in both formats after that cold start, then reopen the roster.
    create_scan::prepare_nearby();
    let prepared = LEAVES.map(|leaf| bin.join(leaf).is_dir());
    eprintln!("cold startup created {LEAVES:?}: {prepared:?}");
    assert_eq!(fs::read_dir(&cwd).unwrap().count(), 0);
    if let Some(case) = reject.as_deref() {
        assert_eq!(prepared, [false, false], "{case}");
        for leaf in LEAVES {
            assert!(!root.join("other").join(leaf).try_exists().unwrap());
        }
    }
    if native {
        assert!(
            crate::open_game::SYNTHETIC_TABLES
                .set(Default::default())
                .is_ok()
        );
    }
    let (_, mut modern) = SaveSink::synthetic_join_fixture();
    let mut expected = Vec::new();
    for (dir, name) in [(&bin, "Hero"), (&cwd, "Peer")] {
        modern[0x12b..0x12f].copy_from_slice(name.as_bytes());
        let checksum = d2_save::save_header::checksum(&modern);
        modern[12..16].copy_from_slice(&checksum.to_le_bytes());
        let classic = live::v96_save(name, 0);
        for (leaf, image) in LEAVES.into_iter().zip([&classic, &modern]) {
            let folder = dir.join(leaf);
            // Even if provisioning failed, diagnose discovery of pre-existing
            // saves independently. The cold-start verdict is still required.
            if !folder.exists() {
                fs::create_dir(&folder).unwrap();
            }
            let slot = folder.join("slot.d2s");
            fs::write(&slot, image).unwrap();
            if leaf == LEAVES[usize::from(native)] {
                expected.push((name, slot, image.to_vec()));
            }
        }
    }

    create_scan::prepare_nearby();
    let source = Saves::Nearby;
    let (listed, _) = source.entry();
    if let Some(case) = reject.as_deref() {
        // The rejected executable root must stay invisible even with valid saves.
        // The independent, plain working directory remains eligible for listing.
        let peer = cwd.join(LEAVES[usize::from(native)]).join("slot.d2s");
        for rows in [listed, source.read()] {
            assert_eq!(rows.len(), 1, "{case}: {rows:?}");
            assert_eq!(rows[0].path, peer);
        }
        if native {
            assert!(create_scan::Roots::nearby().is_err(), "{case}");
        }
        eprintln!("nearby rejected {case} native={native}");
        return;
    }
    assert_eq!(listed.len(), 2, "prepared={prepared:?}, listed={listed:?}");
    for (name, slot, bytes) in expected {
        for difficulty in [Some(0), None] {
            let (selected, upload) = choose(&listed, &source.read(), name, difficulty).unwrap();
            assert_eq!(selected.path, slot);
            assert_eq!(
                selected.native_edition,
                native.then_some(d2_save::d2r::game_version::WARLOCK)
            );
            assert_eq!(upload, bytes);
        }
    }
    if native {
        let roots = create_scan::Roots::nearby().unwrap();
        assert_eq!(roots.directory(), bin.join("d2r-saves"));
        assert_eq!(roots.read().unwrap(), listed);
    }
    assert_eq!(
        prepared,
        [true, true],
        "missing executable-side save folders"
    );
    eprintln!("nearby ready stable={stable} native={native} mixed={mixed}");
}

#[test]
fn split_saves_nearby_startup_host_and_join() {
    if let Ok(pid) = env::var(CHILD) {
        return probe(&scratch(pid.parse().unwrap()));
    }
    let pid = process::id();
    let root = scratch(pid);
    assert!(root.is_absolute());
    for ancestor in root
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let meta = fs::symlink_metadata(ancestor).unwrap();
        assert!(
            meta.is_dir() && meta.file_attributes() & 0x400 == 0,
            "use a plain local TEMP"
        );
    }
    fs::create_dir(&root).unwrap();
    let bin = root.join("bin");
    let cwd = root.join("work");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&cwd).unwrap();
    let exe = bin.join("nearby.exe");
    fs::copy(env::current_exe().unwrap(), &exe).unwrap();

    let mut failures = Vec::new();
    let local = root.join("d2r-client");
    let alternate = root.join("alternate");
    let other = root.join("other");
    fs::create_dir(&other).unwrap();
    let decoy = other.join("nearby.exe");
    fs::write(&decoy, b"never executed").unwrap();
    // Keep the normal stable runs first to exercise creation of the actual junction.
    for (stable, mixed, reject) in [
        (false, false, None),
        (true, false, None),
        (true, true, None),
        (true, false, Some("wrong-original")),
        (true, false, Some("other-junction")),
        (true, false, Some("linked-original")),
    ] {
        if reject == Some("other-junction") {
            fs::create_dir(&alternate).unwrap();
            crate::open_game::test_junction::create(&alternate.join("app"), &bin);
        }
        for native in [false, true] {
            let launch = match reject {
                Some("other-junction") => alternate.join("app").join("nearby.exe"),
                Some(_) => local.join("app").join("nearby.exe"),
                None if mixed => root.join("BiN").join("NearBy.EXE"),
                None => exe.clone(),
            };
            let mut cmd = process::Command::new(launch);
            cmd.current_dir(&cwd)
                .env(CHILD, pid.to_string())
                .env("LOCALAPPDATA", &root)
                .env_remove("D2R_GAME_FILES")
                .env_remove("D2R_TCPIP_SERVER_DATA")
                .env_remove("D2R_STABLE_CHILD")
                .env_remove("D2R_STABLE_PATH")
                .env_remove(MIXED)
                .env_remove(REJECT)
                .env_remove(ORIGINAL)
                .args(ARGS);
            if mixed {
                cmd.env(MIXED, "1");
            }
            if let Some(case) = reject {
                let original = match case {
                    "wrong-original" => decoy.clone(),
                    "linked-original" => alternate.join("app").join("nearby.exe"),
                    _ => exe.clone(),
                };
                cmd.env(REJECT, case)
                    .env("D2R_STABLE_CHILD", "1")
                    .env(ORIGINAL, original);
            }
            if !stable {
                cmd.env("D2R_STABLE_PATH", "0");
            }
            if native {
                cmd.args(["--", "--d2r"]);
            }
            let receipt = match reject {
                Some(case) => format!("nearby rejected {case} native={native}"),
                None => format!("nearby ready stable={stable} native={native} mixed={mixed}"),
            };
            match cmd.output() {
                Ok(out)
                    if out.status.success()
                        && String::from_utf8_lossy(&out.stderr)
                            .lines()
                            .any(|line| line == receipt) =>
                {
                    eprintln!("{receipt}")
                }
                other => failures.push(format!("{receipt}: {other:?}")),
            }
            for dir in [&bin, &cwd] {
                for leaf in LEAVES {
                    let folder = dir.join(leaf);
                    let slot = folder.join("slot.d2s");
                    if slot.exists() {
                        fs::remove_file(slot).unwrap();
                    }
                    if folder.exists() {
                        fs::remove_dir(folder).unwrap();
                    }
                }
            }
        }
    }
    // Unlink only the synthetic junctions before removing their target.
    for dir in [alternate.join("app"), alternate, local.join("app"), local] {
        if let Err(e) = fs::remove_dir(dir) {
            assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        }
    }
    fs::remove_file(decoy).unwrap();
    fs::remove_dir(other).unwrap();
    fs::remove_file(exe).unwrap();
    for dir in [bin, cwd, root] {
        fs::remove_dir(dir).unwrap();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
