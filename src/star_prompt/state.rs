//! The empty marker records the question, regardless of the answer.
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::Path;

const MARKER: &str = "github-star-asked";

#[cfg(all(windows, test))]
mod actual;

#[cfg(windows)]
pub(super) fn claim() -> bool {
    use d2r_ui::options::store::file::DIR_ENV;

    let dir = std::env::var_os(DIR_ENV).filter(|s| !s.is_empty());
    claim_with(dir.as_deref().map(Path::new), claim_default)
}

// Resolve neither home nor the installation when settings are isolated.
fn claim_with(override_dir: Option<&Path>, default: impl FnOnce() -> bool) -> bool {
    match override_dir {
        Some(dir) => std::path::absolute(dir).and_then(|path| reserve(&path)).unwrap_or(false),
        None => default(),
    }
}

#[cfg(windows)]
fn claim_default() -> bool {
    use d2r_ui::options::store::file::{self, SettingsPlace};
    use std::os::windows::fs::MetadataExt;

    let Ok(exe) = std::env::current_exe() else { return false };
    let Some(parent) = exe.parent() else { return false };
    let Ok(meta) = fs::symlink_metadata(parent) else { return false };
    // Stable-path launches use a retargetable junction. Only trust the
    // verified original distribution, never the current working directory.
    let physical = if meta.file_attributes() & 0x400 != 0 {
        let Some(path) = d2r_client_core::stablepath::original_program(&exe) else { return false };
        path
    } else {
        exe
    };
    let Some(root) = physical.parent() else { return false };
    let portable = root.join(".d2r-client");
    let global = file::place_dir(SettingsPlace::HomeDot(".d2r-client"));
    // A failed settings migration can temporarily select another product's directory.
    if file::settings_dir() != global {
        return false;
    }
    let legacy = std::env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(|base| std::path::PathBuf::from(base).join("d2r-client"));
    claim_after_boot(global.as_deref(), &portable, legacy.as_deref()).unwrap_or(false)
}

fn claim_after_boot(global: Option<&Path>, local: &Path, legacy: Option<&Path>) -> io::Result<bool> {
    // ui::boot::settings_folder can fail to copy its selective source without
    // choosing a fallback. Creating the destination would cancel the next retry,
    // even when we are only promoting an existing portable marker.
    if let (Some(home), Some(old)) = (global, legacy) {
        match pin(home, false) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if pending_settings(old)? {
                    return Ok(false);
                }
            }
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    claim_in(global, local, reserve)
}

fn pending_settings(old: &Path) -> io::Result<bool> {
    let _pins = match pin(old, false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    for name in ["settings1300.json", "character_bindings"] {
        let path = old.join(name);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(meta) if meta.is_dir() => {
                // Empty binding folders give the migration no files to copy.
                let _dir = pin(&path, false)?;
                if fs::read_dir(&path)?.next().is_some() {
                    return Ok(true);
                }
            }
            Ok(_) => return Ok(true),
        }
    }
    Ok(false)
}

fn pin(dir: &Path, create: bool) -> io::Result<Vec<File>> {
    if !d2r_client_core::save_path::ordinary(&dir.join(MARKER)) {
        return Err(io::Error::other("invalid prompt directory"));
    }
    let mut pins = Vec::new();
    for path in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let open = || {
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                // Read attributes on the directory itself and deny replacement.
                OpenOptions::new().access_mode(0x80).share_mode(1 | 2)
                    .custom_flags(0x0200_0000 | 0x0020_0000).open(path)
            }
            #[cfg(not(windows))]
            {
                if fs::symlink_metadata(path)?.is_symlink() {
                    return Err(io::Error::other("linked prompt directory"));
                }
                File::open(path)
            }
        };
        let file = match open() {
            Err(e) if create && path == dir && e.kind() == ErrorKind::NotFound => {
                match fs::create_dir(path) {
                    Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
                    _ => open()?,
                }
            }
            result => result?,
        };
        let meta = file.metadata()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other("redirected prompt directory"));
            }
        }
        if !meta.is_dir() {
            return Err(io::Error::other("invalid prompt directory"));
        }
        pins.push(file);
    }
    Ok(pins)
}

fn marked(dir: &Path) -> io::Result<bool> {
    let _pins = match pin(dir, false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    match fs::symlink_metadata(dir.join(MARKER)) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(io::Error::other("unexpected prompt marker")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn reserve(dir: &Path) -> io::Result<bool> {
    let _pins = pin(dir, true)?;
    match OpenOptions::new().write(true).create_new(true).open(dir.join(MARKER)) {
        Ok(file) => {
            file.sync_all()?;
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

fn claim_in(
    global: Option<&Path>,
    local: &Path,
    create: impl FnOnce(&Path) -> io::Result<bool>,
) -> io::Result<bool> {
    // All installations with a home must compete for the same marker.
    // A denied or failed reservation must never start a second local race.
    let Some(home) = global else { return create(local) };
    if marked(home)? {
        return Ok(false);
    }
    if marked(local)? {
        // Carry a portable decision forward to the next distribution.
        create(home)?;
        return Ok(false);
    }
    Ok(create(home)? && (home == local || !marked(local)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let name = format!("star-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let root = std::env::temp_dir().join(name);
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn failed_selective_migration_keeps_retry_for_prompt_and_promotion() {
        use d2r_ui::options::store::migrate::{Legacy, Outcome, migrate, migrate_with};

        for name in ["settings1300.json", "character_bindings/hero.json"] {
            for promote in [false, true] {
                let root = Scratch::new();
                let home = root.0.join("home");
                let local = root.0.join("portable");
                let old = root.0.join("legacy");
                let source = old.join(name);
                fs::create_dir_all(source.parent().unwrap()).unwrap();
                fs::write(&source, b"original").unwrap();
                if promote {
                    assert!(reserve(&local).unwrap());
                }
                let legacy = [Legacy::only(&old, &["settings1300.json", "character_bindings"])];
                let failed = migrate_with(&home, &legacy, "d2r-client", &mut |_, _| {
                    Err(io::Error::from(ErrorKind::PermissionDenied))
                });
                assert!(matches!(failed.outcome, Outcome::Failed { fallback: None, .. }));
                let claim = || claim_after_boot(Some(&home), &local, Some(&old)).unwrap();
                assert!(!claim());
                assert!(!home.try_exists().unwrap());
                assert_eq!(local.join(MARKER).exists(), promote);
                assert_eq!(fs::read(&source).unwrap(), b"original");

                let retry = migrate(&home, &legacy, "d2r-client");
                assert_eq!(retry.outcome, Outcome::Moved { files: 1 });
                assert_eq!(fs::read(home.join(name)).unwrap(), b"original");
                assert_eq!(claim(), !promote);
                assert!(home.join(MARKER).is_file());
                assert!(!claim());
            }
        }
    }

    #[test]
    fn empty_legacy_settings_allow_first_claim() {
        let root = Scratch::new();
        let home = root.0.join("home");
        let local = root.0.join("portable");
        let old = root.0.join("legacy");
        fs::create_dir_all(old.join("character_bindings")).unwrap();
        fs::write(old.join("unrelated"), b"ignored").unwrap();
        assert!(claim_after_boot(Some(&home), &local, Some(&old)).unwrap());
        assert!(!claim_after_boot(Some(&home), &local, Some(&old)).unwrap());
        fs::write(old.join("settings1300.json"), b"legacy").unwrap();
        assert!(claim_after_boot(None, &local, Some(&old)).unwrap());
        assert!(local.join(MARKER).is_file());
    }

    #[test]
    fn one_claim_across_releases() {
        let root = Scratch::new();
        let home = root.0.join("home");
        let first = root.0.join("first");
        let next = root.0.join("next");
        assert!(claim_in(Some(&home), &first, reserve).unwrap());
        assert!(!claim_in(Some(&home), &first, reserve).unwrap());
        assert!(!claim_in(Some(&home), &next, reserve).unwrap());
        assert!(home.join(MARKER).is_file());
        assert!(!first.exists() && !next.exists());
    }

    #[test]
    fn portable_fallback_is_remembered_when_home_returns() {
        let root = Scratch::new();
        let local = root.0.join("portable");
        let home = root.0.join("home");
        assert!(claim_in(None, &local, reserve).unwrap());
        assert!(!claim_in(None, &local, reserve).unwrap());
        assert!(!claim_in(Some(&home), &local, reserve).unwrap());
        assert!(home.join(MARKER).is_file());
        assert!(!claim_in(Some(&home), &root.0.join("next"), reserve).unwrap());
    }

    #[test]
    fn explicit_override_ignores_portable_state() {
        let root = Scratch::new();
        let portable = root.0.join("portable");
        let isolated = root.0.join("isolated");
        assert!(reserve(&portable).unwrap());
        let normal = || claim_in(None, &portable, reserve).unwrap();
        assert!(claim_with(Some(&isolated), normal));
        assert!(isolated.join(MARKER).is_file());
        assert!(!claim_with(Some(&isolated), || panic!("consulted default paths")));
        let blocked = root.0.join("blocked");
        fs::write(&blocked, b"unrelated").unwrap();
        assert!(!claim_with(Some(&blocked), || panic!("escaped failed override")));
        assert!(!claim_with(None, normal));
    }

    #[test]
    fn empty_override_falls_back_to_default_paths() {
        let root = Scratch::new();
        let home = root.0.join("home");
        let local = root.0.join("portable");
        let empty = std::ffi::OsString::new();
        let override_dir = Some(empty).filter(|s| !s.is_empty());
        assert!(claim_with(override_dir.as_deref().map(Path::new), || {
            claim_in(Some(&home), &local, reserve).unwrap()
        }));
        assert!(home.join(MARKER).is_file());
        assert!(!local.exists());
    }

    #[test]
    fn denied_home_reservation_never_claims_portable_state() {
        let root = Scratch::new();
        let home = root.0.join("home");
        fs::create_dir(&home).unwrap();
        for release in ["first", "next"] {
            let local = root.0.join(release);
            let result = claim_in(Some(&home), &local, |dir| {
                assert_eq!(dir, home.as_path());
                Err(io::Error::from(ErrorKind::PermissionDenied))
            });
            assert_eq!(result.unwrap_err().kind(), ErrorKind::PermissionDenied);
            assert!(!local.exists());
        }
        assert!(!home.join(MARKER).exists());
    }

    #[test]
    fn ambiguous_paths_and_existing_entries_are_never_overwritten() {
        let root = Scratch::new();
        let local = root.0.join("portable");
        let home = root.0.join("home");
        fs::write(&home, b"unrelated").unwrap();
        assert!(!claim_in(Some(&home), &local, reserve).unwrap_or(false));
        assert!(!claim_in(Some(&local), &home, reserve).unwrap_or(false));
        assert_eq!(fs::read(&home).unwrap(), b"unrelated");
        assert!(!local.exists());
        fs::create_dir(&local).unwrap();
        let invalid = root.0.join("invalid");
        fs::create_dir_all(invalid.join(MARKER)).unwrap();
        assert!(claim_in(Some(&local), &invalid, reserve).is_err());
        assert!(!local.join(MARKER).exists());
        fs::write(local.join(MARKER), b"prior decision").unwrap();
        assert!(!claim_in(None, &local, reserve).unwrap());
        assert_eq!(fs::read(local.join(MARKER)).unwrap(), b"prior decision");
    }

    #[test]
    fn competing_claims_have_one_winner() {
        let root = Scratch::new();
        let home = root.0.join("home");
        let local = root.0.join("portable");
        for shared in [Some(home.as_path()), None] {
            let start = std::sync::Barrier::new(8);
            std::thread::scope(|scope| {
                let jobs: Vec<_> = (0..8).map(|_| scope.spawn(|| {
                    start.wait();
                    claim_in(shared, &local, reserve).unwrap_or(false)
                })).collect();
                assert_eq!(jobs.into_iter().map(|j| j.join().unwrap()).filter(|&won| won).count(), 1);
            });
        }
    }
}
