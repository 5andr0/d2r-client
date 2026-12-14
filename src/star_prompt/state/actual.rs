//! Run each storage case in an isolated child process with cleared environment
//! and fresh settings globals, using the production resolver without UI or browser.
use super::{MARKER, claim, pin};
use d2r_ui::options::store::file;
use std::env;
use std::ffi::{OsStr, OsString, c_void};
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const ROOT: &str = "D2R_STAR_CLAIM_ROOT";
const CASE: &str = "D2R_STAR_CLAIM_CASE";
const SUITE_SELECTOR: &str = "star_prompt::state::actual::isolated_windows_claim_suite";
const IGNORED_SELECTOR: &str = "star_prompt::state::actual::isolated_windows_claim";
const EXE_DIR: &str = "distribution";
const EXE_NEXT_DIR: &str = "distribution_next";
const EXE_STABLE_DIR: &str = "distribution_stable";
const EXE_NAME: &str = "claim.exe";
const STABLE_CHILD: &str = "D2R_STABLE_CHILD";
const STABLE_ORIGINAL: &str = "D2R_STABLE_ORIGINAL_EXE";
const DOT: &str = ".d2r-client";

fn exe_in(root: &Path, folder: &str) -> PathBuf {
    root.join(folder).join(EXE_NAME)
}

fn stable_link_dir(root: &Path) -> PathBuf {
    root.join("stable_local").join("d2r-client").join("app")
}
const DIRS: [(&str, &str); 5] = [
    ("HOME", "decoy"), ("LOCALAPPDATA", "local"), ("APPDATA", "roam"),
    ("TEMP", "tmp"), ("TMP", "tmp"),
];

const FOLDERS: [&str; 15] = [
    "distribution", "distribution_next", "distribution_stable",
    "cwd", "tmp", "local", "roam", "decoy",
    "home", "migration", "override", "empty_override",
    "legacy_home", "legacy_local", "stable_local",
];

const CASES: [&str; 9] = [
    "home",
    "portable",
    "migration",
    "migration_next",
    "override",
    "empty_override",
    "legacy_migration",
    "stablepath_portable",
    "stablepath_forged",
];

fn path(key: &str) -> PathBuf {
    PathBuf::from(env::var_os(key).expect("missing isolated path"))
}

fn drive_path(path: &Path) -> Option<PathBuf> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let prefix: Vec<u16> = OsStr::new(r"\\?\").encode_wide().collect();
    let rest = wide.strip_prefix(&prefix[..]).unwrap_or(&wide);
    let ok = rest.len() >= 3
        && rest[1] == b':' as u16
        && rest[2] == b'\\' as u16
        && (rest[0] as u8 as char).is_ascii_alphabetic()
        && rest[0] < 128;
    ok.then(|| PathBuf::from(OsString::from_wide(rest)))
}

fn make_junction(link: &Path, target: &Path) -> io::Result<()> {
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            device: *mut c_void,
            code: u32,
            input: *const c_void,
            input_size: u32,
            output: *mut c_void,
            output_size: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }

    let print: Vec<u16> = target.as_os_str().encode_wide().collect();
    let substitute: Vec<u16> = OsStr::new(r"\??\").encode_wide().chain(print.iter().copied()).collect();
    let (s, p) = (substitute.len() * 2, print.len() * 2);
    let data = 8 + s + 2 + p + 2;
    let mut buf = Vec::with_capacity(8 + data);
    buf.extend(IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    for v in [data, 0, 0, s, s + 2, p] {
        buf.extend((v as u16).to_le_bytes());
    }
    for unit in substitute.iter().chain([0u16].iter()).chain(print.iter()).chain([0u16].iter()) {
        buf.extend(unit.to_le_bytes());
    }
    fs::create_dir(link)?;
    let set = || -> io::Result<()> {
        let dir = fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(link)?;
        let mut returned = 0u32;
        // SAFETY: Live directory handle and initialized mount-point reparse buffer.
        let ok = unsafe {
            DeviceIoControl(
                dir.as_raw_handle().cast(),
                FSCTL_SET_REPARSE_POINT,
                buf.as_ptr().cast(),
                buf.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    };
    set().inspect_err(|_| {
        let _ = fs::remove_dir(link);
    })
}

fn profile(root: &Path, case: &str) -> Option<PathBuf> {
    match case {
        "portable" | "stablepath_portable" | "stablepath_forged" => None,
        "home" | "migration" | "override" | "empty_override" => Some(root.join(case)),
        "migration_next" => Some(root.join("migration")),
        "legacy_migration" => Some(root.join("legacy_home")),
        _ => panic!("unexpected claim case {case}"),
    }
}

fn local_app_data(root: &Path, case: &str) -> PathBuf {
    match case {
        "legacy_migration" => root.join("legacy_local"),
        "stablepath_portable" | "stablepath_forged" => root.join("stable_local"),
        _ => root.join("local"),
    }
}

fn marker(dir: &Path) {
    let m = fs::symlink_metadata(dir.join(MARKER)).unwrap();
    assert!(m.is_file() && m.len() == 0);
}

fn contents(dir: &Path, names: &[&str]) {
    let mut actual: Vec<_> = fs::read_dir(dir).unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    let mut expected = names.to_vec();
    expected.sort_unstable();
    actual.sort_unstable();
    assert_eq!(actual, expected, "unexpected contents of {}", dir.display());
}

fn verify_strict_child_env(root: &Path, case: &str) {
    const ALLOWED: [&str; 12] = [
        "SYSTEMROOT",
        "D2R_STAR_CLAIM_ROOT",
        "D2R_STAR_CLAIM_CASE",
        "HOME",
        "LOCALAPPDATA",
        "APPDATA",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "D2R_SETTINGS_DIR",
        "D2R_STABLE_CHILD",
        "D2R_STABLE_ORIGINAL_EXE",
    ];
    for (key, value) in env::vars_os() {
        let k = key.to_string_lossy();
        // Windows can inject hidden drive-working-directory entries like `=C:`.
        if k.starts_with('=') {
            continue;
        }
        let upper = k.to_ascii_uppercase();
        assert!(ALLOWED.contains(&upper.as_str()), "{case}: leaked host env var {k}");
        if matches!(
            upper.as_str(),
            "HOME" | "LOCALAPPDATA" | "APPDATA" | "TEMP" | "TMP" | "USERPROFILE"
                | "D2R_SETTINGS_DIR" | "D2R_STABLE_ORIGINAL_EXE" | "D2R_STAR_CLAIM_ROOT"
        ) {
            if upper == "D2R_SETTINGS_DIR" && case == "empty_override" {
                assert!(value.is_empty(), "{case}: expected empty D2R_SETTINGS_DIR");
            } else {
                let p = PathBuf::from(&value);
                assert!(
                    p.starts_with(root),
                    "{case}: env {k}={} escaped scratch root {}",
                    p.display(),
                    root.display(),
                );
            }
        }
    }
}

// Reject direct CASE selection and verify the fixture before boot examines
// legacy settings. Keep non-reparse directories pinned through claim().
fn preflight(root: &Path, case: &str) -> Vec<fs::File> {
    let mut input = io::stdin();
    assert!(!input.is_terminal());
    let signal = format!("{} {case}", std::process::id());
    let mut received = vec![0; signal.len()];
    input.read_exact(&mut received).expect("missing parent handoff");
    assert_eq!(received.as_slice(), signal.as_bytes());

    let mut pins = Vec::new();
    for name in FOLDERS {
        let dir = root.join(name);
        pins.extend(pin(&dir, false).unwrap());
    }
    if matches!(case, "home" | "portable" | "migration" | "override") {
        let home_has = case != "home";
        let dist_has = matches!(case, "migration" | "override");
        let mig_has = case == "override";
        for (name, installed) in [("home", home_has), ("distribution", dist_has), ("migration", mig_has)] {
            let dir = root.join(name);
            let mut expected = Vec::new();
            if name == "distribution" {
                expected.push(EXE_NAME);
                assert!(fs::symlink_metadata(exe_in(root, EXE_DIR)).unwrap().is_file());
            }
            if installed {
                expected.push(DOT);
                let dot = dir.join(DOT);
                pins.extend(pin(&dot, false).unwrap());
                contents(&dot, &[MARKER]);
                marker(&dot);
            }
            contents(&dir, &expected);
        }
    }
    pins
}

fn child(root: &Path, case: &str) {
    verify_strict_child_env(root, case);
    let profile = profile(root, case);
    let isolated = match case {
        "override" => Some(root.join("isolated")),
        _ => None,
    };
    let expected_exe = match case {
        "migration_next" | "empty_override" | "legacy_migration" => exe_in(root, EXE_NEXT_DIR),
        "stablepath_portable" | "stablepath_forged" => stable_link_dir(root).join(EXE_NAME),
        _ => exe_in(root, EXE_DIR),
    };
    assert_eq!(env::current_exe().unwrap(), expected_exe);
    assert_eq!(env::current_dir().unwrap(), root.join("cwd"));
    for (key, name) in DIRS {
        if key == "LOCALAPPDATA" {
            assert_eq!(path(key), local_app_data(root, case));
        } else {
            assert_eq!(path(key), root.join(name));
        }
    }
    assert_eq!(env::var_os("USERPROFILE").map(PathBuf::from), profile);
    match case {
        "override" => assert_eq!(env::var_os(file::DIR_ENV).map(PathBuf::from), isolated),
        "empty_override" => assert_eq!(env::var_os(file::DIR_ENV), Some(OsString::new())),
        _ => assert_eq!(env::var_os(file::DIR_ENV), None),
    }

    let _pins = preflight(root, case);
    // Windows uses USERPROFILE, even with a distinct HOME present.
    crate::ui::boot::settings_folder();
    let expected_settings = isolated.or_else(|| profile.as_ref().map(|p| p.join(DOT)));
    assert_eq!(file::settings_dir(), expected_settings);

    match case {
        "home" | "portable" | "migration" | "override" | "empty_override" => {
            let portable = root.join("distribution").join(DOT);
            let target = expected_settings.as_deref().unwrap_or(&portable);
            assert!(!target.join(MARKER).try_exists().unwrap());
            if matches!(case, "migration" | "override") {
                marker(&portable);
            }
            assert_eq!(claim(), case != "migration");
            marker(target);
            assert!(!claim());
            if case == "home" {
                assert!(!portable.try_exists().unwrap());
            }
            if case == "override" {
                assert!(!root.join("override").join(DOT).try_exists().unwrap());
                marker(&portable);
            }
        }
        "migration_next" => {
            let home_dot = root.join("migration").join(DOT);
            let next_portable = root.join("distribution_next").join(DOT);
            marker(&home_dot);
            assert!(!claim());
            assert!(!next_portable.try_exists().unwrap());
        }
        "legacy_migration" => {
            let home_dot = root.join("legacy_home").join(DOT);
            assert_eq!(fs::read_to_string(home_dot.join("options.json")).unwrap(), r#"{"migrated":true}"#);
            assert_eq!(fs::read_to_string(home_dot.join("settings1300.json")).unwrap(), r#"{"always_run":true}"#);
            assert!(!home_dot.join(MARKER).try_exists().unwrap());
            assert!(claim());
            marker(&home_dot);
            assert!(!claim());
            assert_eq!(fs::read_to_string(home_dot.join("options.json")).unwrap(), r#"{"migrated":true}"#);
            assert_eq!(fs::read_to_string(home_dot.join("settings1300.json")).unwrap(), r#"{"always_run":true}"#);
        }
        "stablepath_portable" => {
            let stable_portable = root.join("distribution_stable").join(DOT);
            assert!(!stable_portable.try_exists().unwrap());
            assert!(claim());
            marker(&stable_portable);
            assert!(!claim());
        }
        "stablepath_forged" => {
            assert!(!claim());
        }
        _ => panic!("unexpected claim case {case}"),
    }

    for name in ["decoy", "cwd", "local"] {
        assert!(!root.join(name).join(DOT).try_exists().unwrap());
    }
    eprintln!("claim child verified {case}");
}

struct FixtureCleanup {
    junction: PathBuf,
    copies: Vec<PathBuf>,
    remove_root: Option<PathBuf>,
}

impl Drop for FixtureCleanup {
    fn drop(&mut self) {
        if self.junction.symlink_metadata().is_ok()
            && let Err(error) = fs::remove_dir(&self.junction)
        {
            eprintln!("claim junction cleanup failed: {error}");
        }
        for copy in &self.copies {
            if copy.try_exists().unwrap_or(false)
                && let Err(error) = fs::remove_file(copy)
            {
                eprintln!("claim copy cleanup failed: {error}");
            }
        }
        if let Some(root) = &self.remove_root
            && let Err(error) = fs::remove_dir_all(root)
        {
            eprintln!("claim scratch root cleanup failed: {error}");
        }
    }
}

fn copy_self(dest_path: &Path) {
    assert!(d2r_client_core::save_path::ordinary(dest_path));
    let mut dest = fs::File::create_new(dest_path).unwrap();
    let mut src = fs::File::open(env::current_exe().unwrap()).unwrap();
    io::copy(&mut src, &mut dest).unwrap();
    dest.sync_all().unwrap();
}

fn run_suite(root: &Path, selector: &str, ignored: bool, remove_root: bool) {
    assert!(root.file_name().is_some() && d2r_client_core::save_path::ordinary(root));
    let _root = pin(root, false).expect("ordinary absolute scratch root");
    assert!(fs::read_dir(root).unwrap().next().is_none(), "scratch root must be empty");

    for name in FOLDERS {
        fs::create_dir(root.join(name)).unwrap();
    }
    // Seed legacy settings folders for the real boot-migration case.
    let legacy_d2res = root.join("legacy_local").join("D2RES");
    let legacy_client = root.join("legacy_local").join("d2r-client");
    fs::create_dir_all(&legacy_d2res).unwrap();
    fs::create_dir_all(&legacy_client).unwrap();
    fs::write(legacy_d2res.join("options.json"), r#"{"migrated":true}"#).unwrap();
    fs::write(legacy_client.join("settings1300.json"), r#"{"always_run":true}"#).unwrap();

    // Seed stable-path junction pointing stable_local/d2r-client/app -> distribution_stable.
    let stable_parent = root.join("stable_local").join("d2r-client");
    fs::create_dir_all(&stable_parent).unwrap();
    let junction = stable_link_dir(root);
    let exe = exe_in(root, EXE_DIR);
    let exe_next = exe_in(root, EXE_NEXT_DIR);
    let exe_stable = exe_in(root, EXE_STABLE_DIR);
    let cleanup = FixtureCleanup {
        junction: junction.clone(),
        copies: vec![exe.clone(), exe_next.clone(), exe_stable.clone()],
        remove_root: remove_root.then(|| root.to_path_buf()),
    };
    copy_self(&exe);
    copy_self(&exe_next);
    copy_self(&exe_stable);
    make_junction(&junction, &root.join(EXE_STABLE_DIR)).expect("create stable-path junction");

    for case in CASES {
        let launch_exe = match case {
            "migration_next" | "empty_override" | "legacy_migration" => exe_next.clone(),
            "stablepath_portable" | "stablepath_forged" => junction.join(EXE_NAME),
            _ => exe.clone(),
        };
        let mut cmd = Command::new(&launch_exe);
        cmd.env_clear()
            .env("SystemRoot", path("SystemRoot"))
            .env(ROOT, root)
            .env(CASE, case)
            .current_dir(root.join("cwd"));
        if ignored {
            cmd.arg("--ignored");
        }
        cmd.args(["--exact", "--test-threads=1", "--nocapture", selector]);
        for (key, name) in DIRS {
            if key == "LOCALAPPDATA" {
                cmd.env(key, local_app_data(root, case));
            } else {
                cmd.env(key, root.join(name));
            }
        }
        if let Some(home) = profile(root, case) {
            cmd.env("USERPROFILE", home);
        }
        match case {
            "override" => {
                cmd.env(file::DIR_ENV, root.join("isolated"));
            }
            "empty_override" => {
                cmd.env(file::DIR_ENV, "");
            }
            "stablepath_portable" => {
                cmd.env(STABLE_CHILD, "1").env(STABLE_ORIGINAL, &exe_stable);
            }
            _ => {}
        }
        let mut process = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().unwrap_or_else(|e| panic!("start isolated claim child {case}: {e}"));
        let signal = format!("{} {case}", process.id());
        let sent = process.stdin.take().unwrap().write_all(signal.as_bytes());
        let output = process.wait_with_output().expect("collect isolated claim child");
        sent.expect("send claim handoff");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{case}: {err}");
        let receipt = format!("claim child verified {case}");
        assert_eq!(err.lines().filter(|line| *line == receipt.as_str()).count(), 1, "{case}: {err}");
    }

    drop(cleanup);
    if !remove_root {
        for copy in [&exe, &exe_next, &exe_stable] {
            assert!(!copy.try_exists().unwrap(), "copied executable remains: {}", copy.display());
        }
        assert!(junction.symlink_metadata().is_err(), "stable-path junction remains");
    }
    eprintln!("star-claim verified {}", CASES.join(" "));
}

#[test]
fn isolated_windows_claim_suite() {
    if let Some(case) = env::var_os(CASE) {
        let root = path(ROOT);
        assert!(root.file_name().is_some() && d2r_client_core::save_path::ordinary(&root));
        let _root = pin(&root, false).expect("ordinary absolute scratch root");
        return child(&root, case.to_str().unwrap());
    }
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let base = fs::canonicalize(env::temp_dir()).expect("canonicalize temp_dir");
    let base = drive_path(&base).expect("temp_dir must be on a local drive");
    let root = base.join(format!("d2r-star-claim-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir(&root).unwrap();
    run_suite(&root, SUITE_SELECTOR, false, true);
}

#[test]
#[ignore = "Windows only, dedicated empty D2R_STAR_CLAIM_ROOT equal to TEMP and TMP, standalone process"]
fn isolated_windows_claim() {
    let root = path(ROOT);
    assert!(root.file_name().is_some() && d2r_client_core::save_path::ordinary(&root));
    let _root = pin(&root, false).expect("ordinary absolute scratch root");
    if let Some(case) = env::var_os(CASE) {
        return child(&root, case.to_str().unwrap());
    }
    assert_eq!(path("TEMP"), root);
    assert_eq!(path("TMP"), root);
    assert_eq!(env::temp_dir(), root);
    run_suite(&root, IGNORED_SELECTOR, true, false);
}
