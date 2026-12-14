//! Accept the public switch names before settings, workers and child launches.
//! Existing readers and removal lists continue to use their established names.
use std::collections::HashMap;
use std::env;
use std::ffi::OsString;

const TABLE: &str = include_str!("../tools/switch_aliases.txt");

fn aliases() -> impl Iterator<Item = (&'static str, &'static str)> {
    TABLE.lines().map(|line| line.split_once(' ').expect("switch alias pair"))
}

fn changes(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    windows: bool,
) -> impl Iterator<Item = (&'static str, &'static str, OsString)> {
    let mut present: HashMap<String, OsString> = vars
        .into_iter()
        .filter_map(|(name, value)| {
            let mut name = name.into_string().ok()?;
            if windows {
                name.make_ascii_uppercase();
            }
            Some((name, value))
        })
        .collect();
    aliases().filter_map(move |(old, clean)| {
        present.remove(clean).map(|value| (old, clean, value))
    })
}

/// # Safety
/// Call only at single-threaded startup, before any other environment access can race.
pub(super) unsafe fn initialize() {
    // Drop the alternate spelling so a child's env_remove cannot be undone on restart.
    for (old, clean, value) in changes(env::vars_os(), cfg!(windows)) {
        // SAFETY: the caller guarantees exclusive access during startup.
        unsafe {
            env::set_var(old, value);
            env::remove_var(clean);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn switch_aliases_are_disjoint_and_lossless() {
        let mut keys = HashSet::new();
        let mut clean_only = Vec::new();
        let mut old_only = Vec::new();
        for (old, clean) in aliases() {
            for name in [old, clean] {
                assert!(!name.is_empty() && keys.insert(name), "{name}");
                assert!(name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'));
            }
            clean_only.push((OsString::from(clean), OsString::from(old)));
            old_only.push((OsString::from(old), OsString::from(clean)));
        }
        assert!(!keys.is_empty());
        assert_eq!(changes(old_only, false).count(), 0);
        let mapped: Vec<_> = changes(clean_only, false).collect();
        assert_eq!(mapped.len() * 2, keys.len());
        for (old, _, value) in mapped {
            assert_eq!(value, OsString::from(old));
        }
    }

    #[test]
    fn clean_switch_wins_even_when_empty_and_is_consumed_once() {
        let (old, clean) = aliases().next().unwrap();
        for value in ["", "0", "a path = two words"] {
            let vars = [
                (OsString::from(clean.to_ascii_lowercase()), OsString::from(value)),
                (OsString::from(old), OsString::from("legacy")),
                (OsString::from("UNRELATED_SWITCH"), OsString::from("1")),
            ];
            assert_eq!(changes(vars.clone(), false).count(), 0);
            let edits: Vec<_> = changes(vars, true).collect();
            assert_eq!(edits, vec![(old, clean, OsString::from(value))]);
        }
    }

    // Re-enter this test through the actual junction, with the user's junction out of reach.
    #[cfg(windows)]
    #[test]
    fn flight_alias_survives_stable_relaunch() {
        use std::{fs, process};

        const CASE: &str = "SWITCH_RELAUNCH_TEST_CASE";
        let mut pairs = aliases();
        let (old_key, clean_key) = pairs.next().unwrap();
        let (scrub_old, scrub_clean) = pairs.next().unwrap();
        const CASES: &[(Option<&str>, Option<&str>)] = &[
            (Some("1"), Some("0")),
            (Some("0"), Some("1")),
            (Some("0"), Some("")),
            (Some("0"), None),
            (None, Some(" 0 ")),
        ];
        let args = [
            "--exact",
            "switch_env::tests::flight_alias_survives_stable_relaunch",
            "--test-threads=1",
            "--nocapture",
        ];
        let scratch = |pid: u32| env::temp_dir().join(format!("switch-relaunch-{pid}"));
        let check = |key: &str, value: Option<&str>| {
            assert_eq!(env::var_os(key), value.map(OsString::from), "{key}");
        };

        if let Ok(case) = env::var(CASE) {
            assert!(env::args_os().skip(1).eq(args.map(OsString::from)));
            let (pid, index) = case.split_once('/').unwrap();
            let root = scratch(pid.parse().unwrap());
            assert_eq!(env::var_os("LOCALAPPDATA"), Some(root.into_os_string()));
            let (old, clean) = CASES[index.parse::<usize>().unwrap()];
            let expected = clean.or(old);
            let child = env::var_os("D2R_STABLE_CHILD").is_some();
            if child {
                // Check raw inheritance before a second initialization could hide a leaked alias.
                check("D2R_STABLE_CHILD", Some("1"));
                check(old_key, expected);
                check(clean_key, None);
                check(scrub_old, None);
                check(scrub_clean, None);
            } else {
                check(old_key, old);
                check(clean_key, clean);
                check(scrub_clean, Some("0"));
                check(scrub_old, Some("1"));
            }
            // SAFETY: only this exact test runs in each disposable Windows process, serially.
            unsafe { initialize() };
            check(old_key, expected);
            check(clean_key, None);
            check(scrub_clean, None);
            if child {
                check(scrub_old, None);
                eprintln!("relaunch {case} inherited {expected:?}");
                return;
            }
            check(scrub_old, Some("0"));
            // SAFETY: same isolated process. A scrubbed setting must stay absent on restart.
            unsafe { env::remove_var(scrub_old) };
            d2r_client_core::stablepath::enter();
            panic!("stable path fell back to running in place");
        }

        let pid = process::id();
        let root = scratch(pid);
        fs::create_dir(&root).unwrap();
        let mut failures = Vec::new();
        for (i, &(old, clean)) in CASES.iter().enumerate() {
            let case = format!("{pid}/{i}");
            let mut cmd = process::Command::new(env::current_exe().unwrap());
            cmd.args(args)
                .env(CASE, &case)
                .env("LOCALAPPDATA", &root)
                .env_remove("D2R_STABLE_CHILD")
                .env("D2R_STABLE_PATH", "1")
                .env(scrub_clean, "0")
                .env(scrub_old, "1");
            for (key, value) in [(old_key, old), (clean_key, clean)] {
                cmd.env_remove(key);
                if let Some(value) = value {
                    cmd.env(key, value);
                }
            }
            let receipt = format!("relaunch {case} inherited {:?}", clean.or(old));
            match cmd.output() {
                Ok(out)
                    if out.status.success()
                        && String::from_utf8_lossy(&out.stderr)
                            .lines()
                            .any(|line| line == receipt) =>
                {
                    eprintln!("{receipt}");
                }
                result => failures.push(format!("{case}: {result:?}")),
            }
        }
        // Remove the junction alone. Never recurse into the test executable's directory.
        let dir = root.join("d2r-client");
        for path in [dir.join("app"), dir, root] {
            if let Err(e) = fs::remove_dir(&path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    failures.push(format!("{}: {e}", path.display()));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
