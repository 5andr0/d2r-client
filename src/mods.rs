//! Client mod runtime wiring (`--mods-dir`, `D2R_MODS_DIR`, `<config_root>/mods`).
//!
//! When no mods directory exists or no mods are enabled, initialization is a fast no-op and leaves
//! [`d2r_mod::has_global_hooks`] false so unmodded runs incur zero overhead and zero behavior change.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use d2r_assets::mod_hooks::GameFilesAssetReader;
use d2r_mod::{
    LifecycleShutdown, LifecycleShutdownPayload, LifecycleStartup, LifecycleStartupPayload,
    ModManager, ModResult, PluginId,
};

/// Environment variable selecting the client mods directory.
pub const MODS_DIR_ENV: &str = "D2R_MODS_DIR";
/// Environment variable disabling mod loading (`1`, `true`, `yes`).
pub const MODS_DISABLE_ENV: &str = "D2R_NO_MODS";

static CLIENT_MOD_MANAGER: Mutex<Option<ModManager>> = Mutex::new(None);

/// Startup configuration parsed from CLI flags and environment variables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModsStartupConfig {
    pub dir: Option<PathBuf>,
    pub disabled: bool,
}

impl ModsStartupConfig {
    /// Resolves the effective mods directory (explicit CLI `--mods-dir`, else `D2R_MODS_DIR`,
    /// else `<config_root>/mods`).
    pub fn effective_dir(&self) -> Option<PathBuf> {
        if self.disabled {
            return None;
        }
        if let Some(dir) = &self.dir {
            return Some(dir.clone());
        }
        if let Ok(env_dir) = std::env::var(MODS_DIR_ENV) {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed));
            }
        }
        d2r_assets::app_paths::config_root().map(|root| root.join("mods"))
    }
}

fn env_disables_mods() -> bool {
    std::env::var(MODS_DISABLE_ENV).is_ok_and(|v| {
        let s = v.trim();
        s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("yes")
    })
}

/// Extracts `--mods-dir <PATH>`, `--mods-dir=<PATH>`, and `--no-mods` from startup arguments
/// without altering any other command-line switches.
pub fn take_startup_flags(args: &mut Vec<String>) -> Result<ModsStartupConfig, String> {
    let mut cfg = ModsStartupConfig {
        dir: None,
        disabled: env_disables_mods(),
    };
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--no-mods" {
            cfg.disabled = true;
            args.remove(i);
            continue;
        }
        if args[i] == "--mods-dir" {
            if i + 1 >= args.len() {
                return Err("--mods-dir requires a directory path".to_owned());
            }
            let path = args.remove(i + 1);
            args.remove(i);
            cfg.dir = Some(PathBuf::from(path));
            continue;
        }
        if let Some(rest) = args[i].strip_prefix("--mods-dir=") {
            if rest.is_empty() {
                return Err("--mods-dir= requires a non-empty directory path".to_owned());
            }
            cfg.dir = Some(PathBuf::from(rest));
            args.remove(i);
            continue;
        }
        i += 1;
    }
    Ok(cfg)
}

/// Initializes the process-wide client [`ModManager`] from `config`.
///
/// Returns the resolved load order of enabled mods. When disabled or when no enabled mods exist
/// in the mods directory, returns `Ok(Vec::new())` without registering any hooks.
pub fn initialize(config: &ModsStartupConfig) -> ModResult<Vec<PluginId>> {
    let Some(mods_dir) = config.effective_dir() else {
        return Ok(Vec::new());
    };
    if !mods_dir.is_dir() {
        return Ok(Vec::new());
    }

    let hooks = Arc::clone(d2r_mod::global_hooks());
    let mut manager = ModManager::new(Arc::clone(&hooks));
    manager.set_asset_reader(Arc::new(GameFilesAssetReader));

    let discovered = manager.discover_dir(&mods_dir)?;
    if discovered.is_empty() {
        return Ok(Vec::new());
    }

    let enabled = manager.enable_all()?;
    if !enabled.is_empty() {
        let mut payload = LifecycleStartupPayload {
            mods_dir: Some(mods_dir.to_string_lossy().into_owned()),
            enabled_mods: enabled.iter().map(|id| id.as_str().to_owned()).collect(),
        };
        hooks.dispatch::<LifecycleStartup>(&mut payload);
        eprintln!(
            "d2r-client: loaded {} mod(s) from {}: {}",
            enabled.len(),
            mods_dir.display(),
            payload.enabled_mods.join(", ")
        );
    }

    let mut slot = CLIENT_MOD_MANAGER
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *slot = Some(manager);
    Ok(enabled)
}

/// Dispatches `lifecycle.shutdown` and disables all active mods cleanly on process exit.
pub fn shutdown(reason: &str) {
    let mut slot = CLIENT_MOD_MANAGER
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let Some(mut manager) = slot.take() else {
        return;
    };
    if !manager.enabled_mods().is_empty() {
        let mut payload = LifecycleShutdownPayload {
            reason: reason.to_owned(),
        };
        manager.hooks().dispatch::<LifecycleShutdown>(&mut payload);
        manager.disable_all();
    }
}

/// Runs `f` against the active client [`ModManager`], if initialized.
pub fn with_manager<R>(f: impl FnOnce(&mut ModManager) -> R) -> Option<R> {
    let mut slot = CLIENT_MOD_MANAGER
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    slot.as_mut().map(f)
}

/// Loads mods from `mods_dir` into a fresh isolated [`ModManager`] (useful for tooling and tests).
pub fn load_isolated(mods_dir: &Path) -> ModResult<ModManager> {
    let hooks = Arc::new(d2r_mod::HookRegistry::new());
    let mut manager = ModManager::new(hooks);
    manager.set_asset_reader(Arc::new(GameFilesAssetReader));
    manager.discover_dir(mods_dir)?;
    manager.enable_all()?;
    Ok(manager)
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_assets::mod_hooks::apply_asset_hooks_with;

    #[test]
    fn startup_flags_extract_mods_dir_and_no_mods_cleanly() {
        let mut args = vec![
            "realm".to_owned(),
            "--mods-dir".to_owned(),
            "C:/example/mods".to_owned(),
            "--server".to_owned(),
            "127.0.0.1".to_owned(),
        ];
        let cfg = take_startup_flags(&mut args).expect("parse flags");
        assert_eq!(cfg.dir, Some(PathBuf::from("C:/example/mods")));
        assert!(!cfg.disabled);
        assert_eq!(args, vec!["realm", "--server", "127.0.0.1"]);

        let mut args2 = vec![
            "--mods-dir=/opt/d2mods".to_owned(),
            "--no-mods".to_owned(),
            "--version".to_owned(),
        ];
        let cfg2 = take_startup_flags(&mut args2).expect("parse eq flags");
        assert_eq!(cfg2.dir, Some(PathBuf::from("/opt/d2mods")));
        assert!(cfg2.disabled);
        assert_eq!(cfg2.effective_dir(), None);
        assert_eq!(args2, vec!["--version"]);

        let mut missing = vec!["--mods-dir".to_owned()];
        assert!(take_startup_flags(&mut missing).is_err());
    }

    #[test]
    fn missing_or_empty_mods_dir_is_zero_overhead_noop() {
        let missing = ModsStartupConfig {
            dir: Some(std::env::temp_dir().join("d2r_nonexistent_mods_dir_check")),
            disabled: false,
        };
        let loaded = initialize(&missing).expect("missing dir should be a no-op");
        assert!(loaded.is_empty());
    }

    #[test]
    fn isolated_client_mod_loader_patches_weapons_table_through_assets() {
        let tmp = std::env::temp_dir().join(format!(
            "d2r_client_mod_test_{}",
            std::process::id()
        ));
        let mod_dir = tmp.join("hand-axe-boost");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&mod_dir).expect("create temp mod dir");

        let manifest = r#"
id = "hand-axe-boost"
name = "Hand Axe Boost"
version = "1.0.0"
load_order = 10

[[data_patches.tables]]
table = "weapons"
key_column = "code"
row_key = "hax"
column = "maxdam"
op = "add"
number = 4
"#;
        std::fs::write(mod_dir.join("mod.toml"), manifest).expect("write mod.toml");

        let mut manager = load_isolated(&tmp).expect("load isolated mods");
        assert_eq!(manager.enabled_mods().len(), 1);
        assert_eq!(manager.enabled_mods()[0].as_str(), "hand-axe-boost");

        let raw = b"name\tcode\tmindam\tmaxdam\r\nHand Axe\thax\t3\t6\r\n".to_vec();
        let (patched, modified) =
            apply_asset_hooks_with(manager.hooks(), "data/global/excel/weapons.txt", raw);
        assert!(modified);
        let text = String::from_utf8(patched).expect("utf8");
        assert!(text.contains("Hand Axe\thax\t3\t10"), "got: {text}");

        let removed = manager
            .disable_mod("hand-axe-boost")
            .expect("disable mod");
        assert_eq!(removed, 1);
        assert!(!manager.hooks().has_any_hooks());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
