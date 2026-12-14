//! Run only in a dedicated empty scratch directory. Each child starts with fresh
//! settings globals and the production resolver, without the window or browser.
use super::{MARKER, claim, pin};
use d2r_ui::options::store::file;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ROOT: &str = "D2R_STAR_CLAIM_ROOT";
const CASE: &str = "D2R_STAR_CLAIM_CASE";
const SELECTOR: &str = "star_prompt::state::actual::isolated_windows_claim";
const EXE: &str = "distribution/claim.exe";
const DOT: &str = ".d2r-client";
const DIRS: [(&str, &str); 5] = [
    ("HOME", "decoy"), ("LOCALAPPDATA", "local"), ("APPDATA", "roam"),
    ("TEMP", "tmp"), ("TMP", "tmp"),
];

const FOLDERS: [&str; 9] = [
    "distribution", "cwd", "tmp", "local", "roam", "decoy", "home", "migration", "override",
];

fn path(key: &str) -> PathBuf {
    PathBuf::from(env::var_os(key).expect("missing isolated path"))
}

fn profile(root: &Path, case: &str) -> Option<PathBuf> {
    match case {
        "portable" => None,
        "home" | "migration" | "override" => Some(root.join(case)),
        _ => panic!("unexpected claim case"),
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

// Reject direct CASE selection and verify the whole fixture before boot can
// examine legacy settings. Keep all directory handles pinned through claim().
fn preflight(root: &Path, case: &str) -> Vec<fs::File> {
    let mut input = io::stdin();
    assert!(!input.is_terminal());
    let signal = format!("{} {case}", std::process::id());
    let mut received = vec![0; signal.len()];
    input.read_exact(&mut received).expect("missing parent handoff");
    assert_eq!(received.as_slice(), signal.as_bytes());

    contents(root, &FOLDERS);
    let mut pins = Vec::new();
    for name in FOLDERS {
        let dir = root.join(name);
        pins.extend(pin(&dir, false).unwrap());
        let installed = match name {
            "home" => case != "home",
            "distribution" => matches!(case, "migration" | "override"),
            "migration" => case == "override",
            _ => false,
        };
        let mut expected = Vec::new();
        if name == "distribution" {
            expected.push("claim.exe");
            assert!(fs::symlink_metadata(root.join(EXE)).unwrap().is_file());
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
    pins
}

fn child(root: &Path, case: &str) {
    let profile = profile(root, case);
    let isolated = (case == "override").then(|| root.join("isolated"));
    assert_eq!(env::current_exe().unwrap(), root.join(EXE));
    assert_eq!(env::current_dir().unwrap(), root.join("cwd"));
    for (key, name) in DIRS {
        assert_eq!(path(key), root.join(name));
    }
    assert_eq!(env::var_os("USERPROFILE").map(PathBuf::from), profile);
    assert_eq!(env::var_os(file::DIR_ENV).map(PathBuf::from), isolated);
    let _pins = preflight(root, case);
    // Windows uses USERPROFILE, even with a distinct HOME present.
    crate::ui::boot::settings_folder();
    let expected = isolated.or_else(|| profile.as_ref().map(|p| p.join(DOT)));
    assert_eq!(file::settings_dir(), expected);
    let portable = root.join("distribution").join(DOT);
    let target = expected.as_deref().unwrap_or(&portable);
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
    for name in ["decoy", "cwd", "local"] {
        assert!(!root.join(name).join(DOT).try_exists().unwrap());
    }
    eprintln!("claim child verified {case}");
}

// Arm only after exclusive creation. Keep the fixture markers for inspection.
struct RemoveCopy<'a>(&'a Path);

impl Drop for RemoveCopy<'_> {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(self.0) {
            eprintln!("claim copy cleanup failed: {error}");
        }
    }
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
    assert!(fs::read_dir(&root).unwrap().next().is_none());
    for name in FOLDERS {
        fs::create_dir(root.join(name)).unwrap();
    }
    let exe = root.join(EXE);
    assert!(d2r_client_core::save_path::ordinary(&exe));
    let _dist = pin(&root.join("distribution"), false).unwrap();
    let file = fs::File::create_new(&exe).unwrap();
    let cleanup = RemoveCopy(&exe);
    {
        let mut dest = file;
        let mut src = fs::File::open(env::current_exe().unwrap()).unwrap();
        io::copy(&mut src, &mut dest).unwrap();
        dest.sync_all().unwrap();
    }
    for case in ["home", "portable", "migration", "override"] {
        let mut cmd = Command::new(&exe);
        cmd.env_clear()
            .env("SystemRoot", path("SystemRoot"))
            .env(ROOT, &root)
            .env(CASE, case)
            .current_dir(root.join("cwd"))
            .args(["--ignored", "--exact", "--test-threads=1", "--nocapture", SELECTOR]);
        for (key, name) in DIRS {
            cmd.env(key, root.join(name));
        }
        if let Some(home) = profile(&root, case) {
            cmd.env("USERPROFILE", home);
        }
        if case == "override" {
            cmd.env(file::DIR_ENV, root.join("isolated"));
        }
        let mut process = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().expect("start isolated claim child");
        let signal = format!("{} {case}", process.id());
        // Give the independent job observer a chance to verify the child image.
        std::thread::sleep(std::time::Duration::from_millis(200));
        let sent = process.stdin.take().unwrap().write_all(signal.as_bytes());
        // Reap even a child that exited before accepting the handoff.
        let output = process.wait_with_output().expect("collect isolated claim child");
        sent.expect("send claim handoff");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{case}: {err}");
        let receipt = format!("claim child verified {case}");
        assert_eq!(err.lines().filter(|line| *line == receipt.as_str()).count(), 1, "{case}: {err}");
    }
    drop(cleanup);
    assert!(!exe.try_exists().unwrap(), "copied executable remains");
    eprintln!("star-claim verified home portable migration override");
}
