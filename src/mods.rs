//! Client mod runtime wiring (`--mods-dir`, `D2R_MODS_DIR`, `<config_root>/mods`).
//!
//! When no mods directory exists or no mods are enabled, initialization is a fast no-op and leaves
//! [`d2_mod::has_global_hooks`] false so unmodded runs incur zero overhead and zero behavior change.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use d2r_assets::mod_hooks::GameFilesAssetReader;
use d2_mod::{
    HookPoint, HookRegistry, ItemTooltipBuild, ItemTooltipBuildPayload, LifecycleFrameTick,
    LifecycleFrameTickPayload, LifecycleShutdown, LifecycleShutdownPayload, LifecycleStartup,
    LifecycleStartupPayload, LifecycleWorldEnter, LifecycleWorldEnterPayload, LifecycleWorldLeave,
    LifecycleWorldLeavePayload, ModManager, ModResult, PluginId,
};
use d2r_ui::item_tooltip::{Line as TooltipLine, Tint as TooltipTint};

/// Environment variable selecting the client mods directory.
pub const MODS_DIR_ENV: &str = "D2R_MODS_DIR";
/// Environment variable disabling mod loading (`1`, `true`, `yes`).
pub const MODS_DISABLE_ENV: &str = "D2R_NO_MODS";

static CLIENT_MOD_MANAGER: Mutex<Option<ModManager>> = Mutex::new(None);
static ACTIVE_STARTUP_CONFIG: Mutex<Option<ModsStartupConfig>> = Mutex::new(None);

/// Mod flags to forward when spawning a locally embedded `d2-server` process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ServerModArgs {
    /// Pass no extra flags (default unmodded launch; stays compatible with older servers).
    #[default]
    None,
    /// Pass `--no-mods` to explicitly disable server-side mod loading.
    NoMods,
    /// Pass `--mods-dir <dir>` so the embedded server loads the same mods folder as the client.
    ModsDir(PathBuf),
}

impl ServerModArgs {
    /// Resolves which mod CLI flags to forward to a locally spawned `d2-server`.
    ///
    /// - When `--no-mods` / `D2R_NO_MODS` is set, forwards `--no-mods`.
    /// - When `--mods-dir` or `D2R_MODS_DIR` was explicitly supplied, forwards `--mods-dir <dir>`.
    /// - When using the default `<config_root>/mods` folder, forwards `--mods-dir <dir>` only
    ///   when active mods are loaded so unmodded default launches pass no extra flags.
    pub fn resolve(
        config: &ModsStartupConfig,
        env_mods_dir: Option<&Path>,
        has_active_mods: bool,
    ) -> Self {
        if config.disabled {
            return Self::NoMods;
        }
        if let Some(dir) = &config.dir {
            return Self::ModsDir(dir.clone());
        }
        if let Some(dir) = env_mods_dir {
            return Self::ModsDir(dir.to_path_buf());
        }
        if has_active_mods && let Some(dir) = config.effective_dir() {
            return Self::ModsDir(dir);
        }
        Self::None
    }

    /// Appends the resolved `d2-server` CLI flags (`--no-mods` or `--mods-dir <dir>`).
    pub fn push_cli_args(&self, args: &mut Vec<String>) {
        match self {
            Self::None => {}
            Self::NoMods => args.push("--no-mods".into()),
            Self::ModsDir(dir) => {
                args.push("--mods-dir".into());
                args.push(dir.display().to_string());
            }
        }
    }
}

/// Resolves the [`ServerModArgs`] for the current client process state.
pub fn active_server_mod_args() -> ServerModArgs {
    let config = ACTIVE_STARTUP_CONFIG
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default();
    let env_dir = std::env::var(MODS_DIR_ENV)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let has_active_mods = with_manager(|m| !m.enabled_mods().is_empty()).unwrap_or(false);
    ServerModArgs::resolve(&config, env_dir.as_deref(), has_active_mods)
}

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
    {
        let mut cfg_slot = ACTIVE_STARTUP_CONFIG
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *cfg_slot = Some(config.clone());
    }
    let Some(mods_dir) = config.effective_dir() else {
        return Ok(Vec::new());
    };
    if !mods_dir.is_dir() {
        return Ok(Vec::new());
    }

    let hooks = Arc::clone(d2_mod::global_hooks());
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
    let hooks = Arc::new(d2_mod::HookRegistry::new());
    let mut manager = ModManager::new(hooks);
    manager.set_asset_reader(Arc::new(GameFilesAssetReader));
    manager.discover_dir(mods_dir)?;
    manager.enable_all()?;
    Ok(manager)
}

/// Resolves a localization key through the process-wide `localization.resolve` hook.
///
/// Fast-paths immediately when no global hooks are registered.
#[inline]
pub fn resolve_localized(key: &str, locale: &str, default_text: Option<&str>) -> Option<String> {
    d2r_ui::assets::resolve_localized(key, locale, default_text)
}

/// Resolves a localization key through an explicit [`HookRegistry`]'s `localization.resolve` hooks.
#[inline]
pub fn resolve_localized_with(
    hooks: &HookRegistry,
    key: &str,
    locale: &str,
    default_text: Option<&str>,
) -> Option<String> {
    d2r_ui::assets::resolve_localized_with(hooks, key, locale, default_text)
}

/// Maps client [`crate::presentation::HoverQuality`] to classic item quality numeric codes (`1..=9`).
#[inline]
pub fn hover_quality_code(quality: Option<crate::presentation::HoverQuality>) -> u8 {
    use crate::presentation::HoverQuality;
    match quality {
        Some(HoverQuality::Inferior) => 1,
        Some(HoverQuality::Normal) => 2,
        Some(HoverQuality::Superior) => 3,
        Some(HoverQuality::Magic) => 4,
        Some(HoverQuality::Set) => 5,
        Some(HoverQuality::Rare) => 6,
        Some(HoverQuality::Unique) => 7,
        Some(HoverQuality::Crafted) => 8,
        Some(HoverQuality::Tempered) => 9,
        Some(HoverQuality::Other(v)) => v,
        None => 0,
    }
}

/// Runs process-wide `item.tooltip_build` hooks over assembled tooltip lines.
///
/// Zero-overhead fast path when no global hooks are registered.
#[inline]
pub fn apply_item_tooltip_hooks<'a>(
    item_code: &str,
    item_name: &str,
    quality: u8,
    lines: &mut Vec<TooltipLine<'a>>,
) {
    if !d2_mod::has_global_hooks() {
        return;
    }
    apply_item_tooltip_hooks_with(d2_mod::global_hooks(), item_code, item_name, quality, lines);
}

/// Runs `item.tooltip_build` hooks from an explicit [`HookRegistry`] over assembled tooltip lines.
///
/// Existing line tints are preserved by position; newly appended lines default to
/// [`TooltipTint::Default`] (and may embed inline `ÿc` colour codes).
pub fn apply_item_tooltip_hooks_with<'a>(
    hooks: &HookRegistry,
    item_code: &str,
    item_name: &str,
    quality: u8,
    lines: &mut Vec<TooltipLine<'a>>,
) {
    if !hooks.has_hooks(ItemTooltipBuild::ID) {
        return;
    }
    let orig_tints: Vec<TooltipTint> = lines.iter().map(|line| line.tint).collect();
    let mut payload = ItemTooltipBuildPayload {
        item_code: item_code.to_owned(),
        item_name: item_name.to_owned(),
        quality,
        lines: lines.iter().map(|line| line.text.to_string()).collect(),
    };
    let report = hooks.dispatch::<ItemTooltipBuild>(&mut payload);
    if report.invoked == 0 {
        return;
    }
    *lines = payload
        .lines
        .into_iter()
        .enumerate()
        .map(|(idx, text)| {
            let tint = orig_tints.get(idx).copied().unwrap_or(TooltipTint::Default);
            TooltipLine::new(text, tint)
        })
        .collect();
}

/// Tracks world area transitions and per-frame ticks for `lifecycle.world_enter`,
/// `lifecycle.world_leave`, and `lifecycle.frame_tick`.
///
/// When no hooks are registered, [`on_frame_tick`] and [`on_world_snapshot`] short-circuit via a
/// single relaxed atomic check (`d2_mod::has_global_hooks()`) with zero locks or allocations.
#[derive(Debug)]
pub struct WorldLifecycleTracker {
    active_area: Option<u32>,
    frame_index: u64,
    last_tick: Option<Instant>,
    uses_global: bool,
}

impl Default for WorldLifecycleTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl WorldLifecycleTracker {
    /// Creates a tracker wired to the process-wide [`d2_mod::global_hooks`] registry.
    pub const fn new() -> Self {
        Self {
            active_area: None,
            frame_index: 0,
            last_tick: None,
            uses_global: true,
        }
    }

    /// Creates an isolated tracker for tests (never dispatches to `global_hooks()` on drop).
    pub const fn new_isolated() -> Self {
        Self {
            active_area: None,
            frame_index: 0,
            last_tick: None,
            uses_global: false,
        }
    }

    pub const fn active_area(&self) -> Option<u32> {
        self.active_area
    }

    pub const fn frame_index(&self) -> u64 {
        self.frame_index
    }

    /// Updates world area state from a presentation snapshot and fires `lifecycle.world_leave` /
    /// `lifecycle.world_enter` on transitions.
    #[inline]
    pub fn on_world_snapshot(&mut self, area_id: Option<u32>, act: u8, difficulty: u8) {
        if area_id == self.active_area {
            return;
        }
        if !d2_mod::has_global_hooks() {
            self.active_area = area_id;
            return;
        }
        self.on_world_snapshot_with(d2_mod::global_hooks(), area_id, act, difficulty);
    }

    /// Explicit-registry variant of [`Self::on_world_snapshot`].
    pub fn on_world_snapshot_with(
        &mut self,
        hooks: &HookRegistry,
        area_id: Option<u32>,
        act: u8,
        difficulty: u8,
    ) {
        if area_id == self.active_area {
            return;
        }
        if let Some(prev) = self.active_area {
            if hooks.has_hooks(LifecycleWorldLeave::ID) {
                let mut payload = LifecycleWorldLeavePayload { area_id: prev };
                hooks.dispatch::<LifecycleWorldLeave>(&mut payload);
            }
        }
        self.active_area = area_id;
        if let Some(next) = area_id {
            if hooks.has_hooks(LifecycleWorldEnter::ID) {
                let mut payload = LifecycleWorldEnterPayload {
                    area_id: next,
                    act,
                    difficulty,
                };
                hooks.dispatch::<LifecycleWorldEnter>(&mut payload);
            }
        }
    }

    /// Dispatches `lifecycle.frame_tick` once per presented frame when hooks are active.
    #[inline]
    pub fn on_frame_tick(&mut self, now: Instant) {
        let dt_seconds = self
            .last_tick
            .replace(now)
            .map_or(0.0, |prev| now.saturating_duration_since(prev).as_secs_f32());
        self.frame_index = self.frame_index.wrapping_add(1);
        if !d2_mod::has_global_hooks() {
            return;
        }
        self.dispatch_frame_tick_with(d2_mod::global_hooks(), dt_seconds);
    }

    /// Explicit-registry variant of [`Self::on_frame_tick`].
    pub fn on_frame_tick_with(&mut self, hooks: &HookRegistry, now: Instant) {
        let dt_seconds = self
            .last_tick
            .replace(now)
            .map_or(0.0, |prev| now.saturating_duration_since(prev).as_secs_f32());
        self.frame_index = self.frame_index.wrapping_add(1);
        self.dispatch_frame_tick_with(hooks, dt_seconds);
    }

    fn dispatch_frame_tick_with(&self, hooks: &HookRegistry, dt_seconds: f32) {
        if !hooks.has_hooks(LifecycleFrameTick::ID) {
            return;
        }
        let mut payload = LifecycleFrameTickPayload {
            frame_index: self.frame_index,
            dt_seconds,
        };
        hooks.dispatch::<LifecycleFrameTick>(&mut payload);
    }

    /// Fires `lifecycle.world_leave` if a world area is currently active and clears active state.
    pub fn on_world_leave(&mut self) {
        let Some(prev) = self.active_area.take() else {
            return;
        };
        if !d2_mod::has_global_hooks() {
            return;
        }
        let hooks = d2_mod::global_hooks();
        if hooks.has_hooks(LifecycleWorldLeave::ID) {
            let mut payload = LifecycleWorldLeavePayload { area_id: prev };
            hooks.dispatch::<LifecycleWorldLeave>(&mut payload);
        }
    }

    /// Explicit-registry variant of [`Self::on_world_leave`].
    pub fn on_world_leave_with(&mut self, hooks: &HookRegistry) {
        let Some(prev) = self.active_area.take() else {
            return;
        };
        if hooks.has_hooks(LifecycleWorldLeave::ID) {
            let mut payload = LifecycleWorldLeavePayload { area_id: prev };
            hooks.dispatch::<LifecycleWorldLeave>(&mut payload);
        }
    }
}

impl Drop for WorldLifecycleTracker {
    fn drop(&mut self) {
        if self.uses_global {
            self.on_world_leave();
        }
    }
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
    fn server_mod_args_forward_only_when_explicit_or_active() {
        // Default unmodded config with no active mods passes zero extra flags.
        let default_cfg = ModsStartupConfig::default();
        assert_eq!(
            ServerModArgs::resolve(&default_cfg, None, false),
            ServerModArgs::None
        );
        let mut args = vec!["serve-control".to_owned()];
        ServerModArgs::None.push_cli_args(&mut args);
        assert_eq!(args, vec!["serve-control"]);

        // Explicit --no-mods forwards --no-mods even if a dir was also specified.
        let disabled_cfg = ModsStartupConfig {
            dir: Some(PathBuf::from("C:/D2Mods")),
            disabled: true,
        };
        let resolved_no_mods = ServerModArgs::resolve(
            &disabled_cfg,
            Some(Path::new("C:/EnvMods")),
            true,
        );
        assert_eq!(resolved_no_mods, ServerModArgs::NoMods);
        let mut no_mods_args = vec!["serve-control".to_owned()];
        resolved_no_mods.push_cli_args(&mut no_mods_args);
        assert_eq!(no_mods_args, vec!["serve-control", "--no-mods"]);

        // Explicit CLI --mods-dir takes precedence over env and forwards even with 0 active mods.
        let explicit_cfg = ModsStartupConfig {
            dir: Some(PathBuf::from("C:/CustomMods")),
            disabled: false,
        };
        let resolved_cli = ServerModArgs::resolve(
            &explicit_cfg,
            Some(Path::new("C:/EnvMods")),
            false,
        );
        assert_eq!(
            resolved_cli,
            ServerModArgs::ModsDir(PathBuf::from("C:/CustomMods"))
        );
        let mut cli_args = vec!["serve-control".to_owned()];
        resolved_cli.push_cli_args(&mut cli_args);
        assert_eq!(
            cli_args,
            vec!["serve-control", "--mods-dir", "C:/CustomMods"]
        );

        // Explicit D2R_MODS_DIR forwards --mods-dir.
        assert_eq!(
            ServerModArgs::resolve(&default_cfg, Some(Path::new("C:/EnvMods")), false),
            ServerModArgs::ModsDir(PathBuf::from("C:/EnvMods"))
        );

        // Default folder forwards --mods-dir when active mods are loaded.
        if let Some(expected_default) = default_cfg.effective_dir() {
            assert_eq!(
                ServerModArgs::resolve(&default_cfg, None, true),
                ServerModArgs::ModsDir(expected_default)
            );
        }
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

    // -----------------------------------------------------------------------
    // Minimal pure-Rust Core Wasm encoder for real `wasmi` client hook tests
    // -----------------------------------------------------------------------

    fn wasm_uleb(out: &mut Vec<u8>, mut val: u32) {
        loop {
            let mut byte = (val & 0x7F) as u8;
            val >>= 7;
            if val != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if val == 0 {
                break;
            }
        }
    }

    fn wasm_sleb_i32(out: &mut Vec<u8>, mut val: i32) {
        loop {
            let byte = (val & 0x7F) as u8;
            val >>= 7;
            let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
            out.push(if done { byte } else { byte | 0x80 });
            if done {
                break;
            }
        }
    }

    fn wasm_sleb_i64(out: &mut Vec<u8>, mut val: i64) {
        loop {
            let byte = (val & 0x7F) as u8;
            val >>= 7;
            let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
            out.push(if done { byte } else { byte | 0x80 });
            if done {
                break;
            }
        }
    }

    fn wasm_name(out: &mut Vec<u8>, s: &str) {
        wasm_uleb(out, s.len() as u32);
        out.extend_from_slice(s.as_bytes());
    }

    fn wasm_section(module: &mut Vec<u8>, id: u8, payload: &[u8]) {
        module.push(id);
        wasm_uleb(module, payload.len() as u32);
        module.extend_from_slice(payload);
    }

    fn wasm_func_type(params: &[u8], results: &[u8]) -> Vec<u8> {
        let mut b = vec![0x60];
        wasm_uleb(&mut b, params.len() as u32);
        b.extend_from_slice(params);
        wasm_uleb(&mut b, results.len() as u32);
        b.extend_from_slice(results);
        b
    }

    fn wasm_code_body(locals: &[(u32, u8)], body: &[u8]) -> Vec<u8> {
        let mut inner = Vec::new();
        wasm_uleb(&mut inner, locals.len() as u32);
        for &(count, ty) in locals {
            wasm_uleb(&mut inner, count);
            inner.push(ty);
        }
        inner.extend_from_slice(body);
        inner.push(0x0B);
        let mut out = Vec::new();
        wasm_uleb(&mut out, inner.len() as u32);
        out.extend_from_slice(&inner);
        out
    }

    /// Builds a real Core Wasm module that registers on `hook_name` and replaces the first
    /// occurrence of `needle` with `replacement` in the JSON payload.
    fn build_wasm_replacer(
        hook_name: &str,
        phase: i32,
        priority: i32,
        needle: &[u8],
        replacement: &[u8],
    ) -> Vec<u8> {
        const I32: u8 = 0x7F;
        const I64: u8 = 0x7E;
        let hook_bytes = hook_name.as_bytes();
        let off_hook: i32 = 0;
        let off_needle: i32 = 256;
        let off_repl: i32 = 512;
        let n_len = needle.len() as i32;
        let r_len = replacement.len() as i32;
        let delta = r_len - n_len;

        let mut wasm = vec![0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00];

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 4);
        sec.extend_from_slice(&wasm_func_type(&[I32; 5], &[I64]));
        sec.extend_from_slice(&wasm_func_type(&[I32], &[I32]));
        sec.extend_from_slice(&wasm_func_type(&[], &[]));
        sec.extend_from_slice(&wasm_func_type(&[I32; 3], &[I64]));
        wasm_section(&mut wasm, 1, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 1);
        wasm_name(&mut sec, "d2r_host");
        wasm_name(&mut sec, "register_hook");
        sec.push(0x00);
        wasm_uleb(&mut sec, 0);
        wasm_section(&mut wasm, 2, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 3);
        wasm_uleb(&mut sec, 1);
        wasm_uleb(&mut sec, 2);
        wasm_uleb(&mut sec, 3);
        wasm_section(&mut wasm, 3, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 1);
        sec.push(0x00);
        wasm_uleb(&mut sec, 4);
        wasm_section(&mut wasm, 5, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 1);
        sec.push(I32);
        sec.push(0x01);
        sec.push(0x41);
        wasm_sleb_i32(&mut sec, 4096);
        sec.push(0x0B);
        wasm_section(&mut wasm, 6, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 4);
        wasm_name(&mut sec, "memory");
        sec.push(0x02);
        wasm_uleb(&mut sec, 0);
        for (name, idx) in [("d2r_mod_alloc", 1u32), ("d2r_mod_init", 2), ("d2r_mod_invoke", 3)] {
            wasm_name(&mut sec, name);
            sec.push(0x00);
            wasm_uleb(&mut sec, idx);
        }
        wasm_section(&mut wasm, 7, &sec);

        let body_alloc = vec![0x23, 0x00, 0x21, 0x01, 0x20, 0x01, 0x20, 0x00, 0x6A, 0x24, 0x00, 0x20, 0x01];
        let code_alloc = wasm_code_body(&[(1, I32)], &body_alloc);

        let mut body_init = Vec::new();
        for v in [off_hook, hook_bytes.len() as i32, phase, priority, 1] {
            body_init.push(0x41);
            wasm_sleb_i32(&mut body_init, v);
        }
        body_init.extend_from_slice(&[0x10, 0x00, 0x1A]);
        let code_init = wasm_code_body(&[], &body_init);

        let mut b = Vec::new();
        b.push(0x41);
        wasm_sleb_i32(&mut b, -1);
        b.extend_from_slice(&[0x21, 0x04, 0x41, 0x00, 0x21, 0x03, 0x20, 0x02, 0x41]);
        wasm_sleb_i32(&mut b, n_len);
        b.extend_from_slice(&[0x6B, 0x21, 0x08]);

        b.extend_from_slice(&[0x02, 0x40, 0x03, 0x40]);
        b.extend_from_slice(&[0x20, 0x03, 0x20, 0x08, 0x4A, 0x0D, 0x01]);
        b.extend_from_slice(&[0x41, 0x01, 0x21, 0x0A, 0x41, 0x00, 0x21, 0x09]);
        b.extend_from_slice(&[0x02, 0x40, 0x03, 0x40]);
        b.extend_from_slice(&[0x20, 0x09, 0x41]);
        wasm_sleb_i32(&mut b, n_len);
        b.extend_from_slice(&[0x4E, 0x0D, 0x01]);
        b.extend_from_slice(&[0x20, 0x01, 0x20, 0x03, 0x6A, 0x20, 0x09, 0x6A, 0x2D, 0x00, 0x00]);
        b.push(0x41);
        wasm_sleb_i32(&mut b, off_needle);
        b.extend_from_slice(&[0x20, 0x09, 0x6A, 0x2D, 0x00, 0x00]);
        b.extend_from_slice(&[0x47, 0x04, 0x40, 0x41, 0x00, 0x21, 0x0A, 0x0C, 0x02, 0x0B]);
        b.extend_from_slice(&[0x20, 0x09, 0x41, 0x01, 0x6A, 0x21, 0x09, 0x0C, 0x00, 0x0B, 0x0B]);
        b.extend_from_slice(&[0x20, 0x0A, 0x04, 0x40, 0x20, 0x03, 0x21, 0x04, 0x0C, 0x02, 0x0B]);
        b.extend_from_slice(&[0x20, 0x03, 0x41, 0x01, 0x6A, 0x21, 0x03, 0x0C, 0x00, 0x0B, 0x0B]);

        b.extend_from_slice(&[0x20, 0x04, 0x41, 0x00, 0x48, 0x04, 0x40, 0x42, 0x00, 0x0F, 0x0B]);

        b.extend_from_slice(&[0x20, 0x02, 0x41]);
        wasm_sleb_i32(&mut b, delta);
        b.extend_from_slice(&[0x6A, 0x21, 0x06, 0x20, 0x06, 0x10, 0x01, 0x21, 0x05]);

        b.extend_from_slice(&[0x41, 0x00, 0x21, 0x07, 0x02, 0x40, 0x03, 0x40]);
        b.extend_from_slice(&[0x20, 0x07, 0x20, 0x04, 0x4E, 0x0D, 0x01]);
        b.extend_from_slice(&[0x20, 0x05, 0x20, 0x07, 0x6A, 0x20, 0x01, 0x20, 0x07, 0x6A, 0x2D, 0x00, 0x00, 0x3A, 0x00, 0x00]);
        b.extend_from_slice(&[0x20, 0x07, 0x41, 0x01, 0x6A, 0x21, 0x07, 0x0C, 0x00, 0x0B, 0x0B]);

        b.extend_from_slice(&[0x41, 0x00, 0x21, 0x07, 0x02, 0x40, 0x03, 0x40]);
        b.extend_from_slice(&[0x20, 0x07, 0x41]);
        wasm_sleb_i32(&mut b, r_len);
        b.extend_from_slice(&[0x4E, 0x0D, 0x01]);
        b.extend_from_slice(&[0x20, 0x05, 0x20, 0x04, 0x6A, 0x20, 0x07, 0x6A]);
        b.push(0x41);
        wasm_sleb_i32(&mut b, off_repl);
        b.extend_from_slice(&[0x20, 0x07, 0x6A, 0x2D, 0x00, 0x00, 0x3A, 0x00, 0x00]);
        b.extend_from_slice(&[0x20, 0x07, 0x41, 0x01, 0x6A, 0x21, 0x07, 0x0C, 0x00, 0x0B, 0x0B]);

        b.extend_from_slice(&[0x20, 0x04, 0x41]);
        wasm_sleb_i32(&mut b, n_len);
        b.extend_from_slice(&[0x6A, 0x21, 0x07, 0x02, 0x40, 0x03, 0x40]);
        b.extend_from_slice(&[0x20, 0x07, 0x20, 0x02, 0x4E, 0x0D, 0x01]);
        b.extend_from_slice(&[0x20, 0x05, 0x20, 0x07, 0x6A, 0x41]);
        wasm_sleb_i32(&mut b, delta);
        b.extend_from_slice(&[0x6A, 0x20, 0x01, 0x20, 0x07, 0x6A, 0x2D, 0x00, 0x00, 0x3A, 0x00, 0x00]);
        b.extend_from_slice(&[0x20, 0x07, 0x41, 0x01, 0x6A, 0x21, 0x07, 0x0C, 0x00, 0x0B, 0x0B]);

        b.extend_from_slice(&[0x20, 0x05, 0xAD, 0x42]);
        wasm_sleb_i64(&mut b, 32);
        b.extend_from_slice(&[0x86, 0x20, 0x06, 0xAD, 0x84]);
        let code_invoke = wasm_code_body(&[(8, I32)], &b);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 3);
        sec.extend_from_slice(&code_alloc);
        sec.extend_from_slice(&code_init);
        sec.extend_from_slice(&code_invoke);
        wasm_section(&mut wasm, 10, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 3);
        for (off, bytes) in [(off_hook, hook_bytes), (off_needle, needle), (off_repl, replacement)] {
            sec.push(0x00);
            sec.push(0x41);
            wasm_sleb_i32(&mut sec, off);
            sec.push(0x0B);
            wasm_uleb(&mut sec, bytes.len() as u32);
            sec.extend_from_slice(bytes);
        }
        wasm_section(&mut wasm, 11, &sec);

        wasm
    }

    /// Builds a real Core Wasm module that logs every payload received on `hook_name`.
    fn build_wasm_logger(hook_name: &str, phase: i32, priority: i32) -> Vec<u8> {
        const I32: u8 = 0x7F;
        const I64: u8 = 0x7E;
        let hook_bytes = hook_name.as_bytes();
        let mut wasm = vec![0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00];

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 5);
        sec.extend_from_slice(&wasm_func_type(&[I32; 5], &[I64])); // 0 register_hook
        sec.extend_from_slice(&wasm_func_type(&[I32; 3], &[])); // 1 log
        sec.extend_from_slice(&wasm_func_type(&[I32], &[I32])); // 2 alloc
        sec.extend_from_slice(&wasm_func_type(&[], &[])); // 3 init
        sec.extend_from_slice(&wasm_func_type(&[I32; 3], &[I64])); // 4 invoke
        wasm_section(&mut wasm, 1, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 2);
        for (name, ty) in [("register_hook", 0u32), ("log", 1)] {
            wasm_name(&mut sec, "d2r_host");
            wasm_name(&mut sec, name);
            sec.push(0x00);
            wasm_uleb(&mut sec, ty);
        }
        wasm_section(&mut wasm, 2, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 3);
        wasm_uleb(&mut sec, 2);
        wasm_uleb(&mut sec, 3);
        wasm_uleb(&mut sec, 4);
        wasm_section(&mut wasm, 3, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 1);
        sec.push(0x00);
        wasm_uleb(&mut sec, 2);
        wasm_section(&mut wasm, 5, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 4);
        wasm_name(&mut sec, "memory");
        sec.push(0x02);
        wasm_uleb(&mut sec, 0);
        for (name, idx) in [("d2r_mod_alloc", 2u32), ("d2r_mod_init", 3), ("d2r_mod_invoke", 4)] {
            wasm_name(&mut sec, name);
            sec.push(0x00);
            wasm_uleb(&mut sec, idx);
        }
        wasm_section(&mut wasm, 7, &sec);

        let mut body_alloc = vec![0x41];
        wasm_sleb_i32(&mut body_alloc, 1024);
        let code_alloc = wasm_code_body(&[], &body_alloc);

        let mut body_init = Vec::new();
        for v in [0i32, hook_bytes.len() as i32, phase, priority, 1] {
            body_init.push(0x41);
            wasm_sleb_i32(&mut body_init, v);
        }
        body_init.extend_from_slice(&[0x10, 0x00, 0x1A]);
        let code_init = wasm_code_body(&[], &body_init);

        // invoke(cb=0, ptr=1, len=2): log(2, ptr, len); return 0
        let code_invoke = wasm_code_body(&[], &[0x41, 0x02, 0x20, 0x01, 0x20, 0x02, 0x10, 0x01, 0x42, 0x00]);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 3);
        sec.extend_from_slice(&code_alloc);
        sec.extend_from_slice(&code_init);
        sec.extend_from_slice(&code_invoke);
        wasm_section(&mut wasm, 10, &sec);

        let mut sec = Vec::new();
        wasm_uleb(&mut sec, 1);
        sec.push(0x00);
        sec.push(0x41);
        wasm_sleb_i32(&mut sec, 0);
        sec.push(0x0B);
        wasm_uleb(&mut sec, hook_bytes.len() as u32);
        sec.extend_from_slice(hook_bytes);
        wasm_section(&mut wasm, 11, &sec);

        wasm
    }

    #[derive(Default)]
    struct TestLogger {
        messages: Mutex<Vec<(String, String)>>,
    }

    impl d2_mod::ModLogger for TestLogger {
        fn log(&self, plugin_id: &str, _level: d2_mod::LogLevel, message: &str) {
            self.messages
                .lock()
                .unwrap()
                .push((plugin_id.to_owned(), message.to_owned()));
        }
    }

    #[test]
    fn localization_resolve_client_strings_rust_and_wasm_with_teardown() {
        use d2_mod::{
            HookFlow, LocalizationResolve, ModContext, ModPlugin, Phase, PluginMetadata,
            WasmLimits, WasmPlugin,
        };

        struct RustLocPlugin;
        impl ModPlugin for RustLocPlugin {
            fn metadata(&self) -> PluginMetadata {
                PluginMetadata::new("rust-loc", "Rust Loc", "1.0.0")
            }
            fn on_enable(&mut self, ctx: &mut ModContext) -> ModResult<()> {
                ctx.register_hook::<LocalizationResolve, _>(Phase::After, 0, |p| {
                    if p.key == "sysmsg3" {
                        if let Some(t) = p.text.as_mut() {
                            t.push_str(" [Rust]");
                        }
                    }
                    HookFlow::Continue
                });
                Ok(())
            }
        }

        let strings = crate::wire::strings::table(&[(3641, "sysmsg3", "%s joined")]);
        let hooks = Arc::new(HookRegistry::new());
        // Zero-overhead unmodded lookup
        assert_eq!(strings.resolve_key_with(&hooks, "sysmsg3").as_deref(), Some("%s joined"));

        let mut manager = ModManager::new(Arc::clone(&hooks));
        let wasm = build_wasm_replacer(
            "localization.resolve",
            1, // Replace
            0,
            br#""%s joined""#,
            br#""%s entered""#,
        );
        manager
            .register_plugin(Box::new(WasmPlugin::from_bytes(
                PluginMetadata::new("wasm-loc", "Wasm Loc", "1.0.0"),
                wasm,
                WasmLimits::default(),
            )))
            .unwrap();
        manager.register_plugin(Box::new(RustLocPlugin)).unwrap();
        manager.enable_all().unwrap();

        assert_eq!(
            strings.resolve_key_with(&hooks, "sysmsg3").as_deref(),
            Some("%s entered [Rust]")
        );

        manager.disable_all();
        assert!(!hooks.has_any_hooks());
        assert_eq!(strings.resolve_key_with(&hooks, "sysmsg3").as_deref(), Some("%s joined"));
    }

    #[cfg(all(windows, feature = "world"))]
    #[test]
    fn loot_evaluate_rust_and_wasm_compose_with_existing_filter_and_teardown() {
        use std::collections::BTreeMap;

        use d2_items::items::{ItemAction, ItemMode};
        use d2_mod::{
            HookFlow, LootEvaluate, ModContext, ModPlugin, Phase, PluginMetadata, WasmLimits,
            WasmPlugin,
        };

        use crate::ground_pick::{GroundAmount, GroundItemView, GroundKey};
        use crate::loot::{self, Facts, Runtime};

        struct RustLootPlugin;
        impl ModPlugin for RustLootPlugin {
            fn metadata(&self) -> PluginMetadata {
                PluginMetadata::new("rust-loot", "Rust Loot", "1.0.0")
            }
            fn on_enable(&mut self, ctx: &mut ModContext) -> ModResult<()> {
                ctx.register_hook::<LootEvaluate, _>(Phase::After, 0, |p| {
                    if p.item_code == "uit" && p.sockets == Some(4) {
                        p.visible = true;
                        p.glow = true;
                        p.highlight_color = Some("gold".to_owned());
                        p.label = Some("4os Monarch [Mod]".to_owned());
                        p.sound_cue = Some("item_rune".to_owned());
                        p.alert = Some("Mod found 4os Monarch!".to_owned());
                    }
                    HookFlow::Continue
                });
                Ok(())
            }
        }

        let mut rt = Runtime::default();
        rt.settings.advanced_enabled = true;
        rt.settings.advanced = loot::advanced::Script::parse(
            br#"{"rules":[{"when":{"code":"uit"},"show":false}]}"#,
        )
        .unwrap();

        let key = GroundKey { id: 77, spawn: 1 };
        let drop = GroundItemView {
            key,
            arrival: 1,
            subtile: [5000, 5000],
            depth: 100.0,
            code: Some("uit".into()),
            label: Some("Monarch".into()),
            art: None,
            hover: Default::default(),
            action: ItemAction::AddToGround,
            mode: Some(ItemMode::Dropping),
            held_drop: false,
            refusal_replay: false,
            table: None,
            amount: GroundAmount::None,
            size: Some([2, 4]),
        };
        let facts = BTreeMap::from([(
            key,
            Facts {
                code: "uit".into(),
                name: "Monarch".into(),
                rarity: Some("normal".into()),
                sockets: Some(4),
                level: Some(85),
                ..Default::default()
            },
        )]);

        let hooks = Arc::new(HookRegistry::new());
        let now = Instant::now();

        // Unmodded: existing JSON filter hides Monarch.
        rt.update_with_hooks(std::slice::from_ref(&drop), Some(&facts), now, Some(&hooks));
        assert!(!rt.visible(key));
        assert_eq!(rt.glowing().count(), 0);

        // Enable both a Wasm plugin (flips visible false->true in Before) and Rust plugin (After).
        let mut manager = ModManager::new(Arc::clone(&hooks));
        let wasm_loot = build_wasm_replacer(
            "loot.evaluate",
            0, // Phase::Before
            0,
            br#""visible":false"#,
            br#""visible":true"#,
        );
        manager
            .register_plugin(Box::new(WasmPlugin::from_bytes(
                PluginMetadata::new("wasm-loot", "Wasm Loot", "1.0.0"),
                wasm_loot,
                WasmLimits::default(),
            )))
            .unwrap();
        manager.register_plugin(Box::new(RustLootPlugin)).unwrap();
        manager.enable_all().unwrap();

        // Fresh drop with hooks active: Wasm + Rust override visibility, glow, label, color, sound, alert.
        rt.reset();
        rt.update_with_hooks(std::slice::from_ref(&drop), Some(&facts), now, Some(&hooks));
        assert!(rt.visible(key));
        assert_eq!(rt.name(key), Some("\u{ff}c44os Monarch [Mod]"));
        assert_eq!(rt.glowing().collect::<Vec<_>>(), vec![key]);
        assert_eq!(rt.take_glow_arrivals(), vec![key]);
        assert_eq!(rt.take_sounds(), vec!["item_rune"]);
        assert_eq!(rt.alerts().collect::<Vec<_>>(), vec!["Mod found 4os Monarch!"]);

        // Disable mods: cached decisions automatically invalidate and revert to JSON filter hide!
        manager.disable_all();
        assert!(!hooks.has_any_hooks());
        rt.update_with_hooks(std::slice::from_ref(&drop), Some(&facts), now, Some(&hooks));
        assert!(!rt.visible(key));
        assert_eq!(rt.glowing().count(), 0);
    }

    #[test]
    fn item_tooltip_build_rust_and_wasm_modify_and_preserve_tints() {
        use d2_mod::{
            HookFlow, ModContext, ModPlugin, Phase, PluginMetadata, WasmLimits, WasmPlugin,
        };

        struct RustTooltipPlugin;
        impl ModPlugin for RustTooltipPlugin {
            fn metadata(&self) -> PluginMetadata {
                PluginMetadata::new("rust-tooltip", "Rust Tooltip", "1.0.0")
            }
            fn on_enable(&mut self, ctx: &mut ModContext) -> ModResult<()> {
                ctx.register_hook::<ItemTooltipBuild, _>(Phase::After, 0, |p| {
                    if p.item_code == "hax" {
                        p.lines.push("ÿc4[Item Tier: Normal]".to_owned());
                    }
                    HookFlow::Continue
                });
                Ok(())
            }
        }

        let hooks = Arc::new(HookRegistry::new());
        let base_lines = vec![
            TooltipLine::new("Hand Axe", TooltipTint::Unique),
            TooltipLine::new("One-Hand Damage: 3 to 6", TooltipTint::Default),
        ];

        // Zero-hook bypass leaves lines untouched.
        let mut untouched = base_lines.clone();
        apply_item_tooltip_hooks_with(&hooks, "hax", "Hand Axe", 7, &mut untouched);
        assert_eq!(untouched, base_lines);

        let mut manager = ModManager::new(Arc::clone(&hooks));
        let wasm_tip = build_wasm_replacer(
            "item.tooltip_build",
            1, // Replace
            0,
            br#""One-Hand Damage: 3 to 6""#,
            br#""One-Hand Damage: 9 to 18""#,
        );
        manager
            .register_plugin(Box::new(WasmPlugin::from_bytes(
                PluginMetadata::new("wasm-tooltip", "Wasm Tooltip", "1.0.0"),
                wasm_tip,
                WasmLimits::default(),
            )))
            .unwrap();
        manager.register_plugin(Box::new(RustTooltipPlugin)).unwrap();
        manager.enable_all().unwrap();

        let mut modded = base_lines.clone();
        apply_item_tooltip_hooks_with(&hooks, "hax", "Hand Axe", 7, &mut modded);
        assert_eq!(modded.len(), 3);
        assert_eq!(modded[0], TooltipLine::new("Hand Axe", TooltipTint::Unique));
        assert_eq!(
            modded[1],
            TooltipLine::new("One-Hand Damage: 9 to 18", TooltipTint::Default)
        );
        assert_eq!(
            modded[2],
            TooltipLine::new("ÿc4[Item Tier: Normal]", TooltipTint::Default)
        );

        manager.disable_all();
        assert!(!hooks.has_any_hooks());
        let mut after_disable = base_lines.clone();
        apply_item_tooltip_hooks_with(&hooks, "hax", "Hand Axe", 7, &mut after_disable);
        assert_eq!(after_disable, base_lines);
    }

    #[test]
    fn lifecycle_world_enter_leave_and_frame_tick_rust_and_wasm() {
        use std::time::Duration;

        use d2_mod::{
            HookFlow, ModContext, ModPlugin, Phase, PluginMetadata, WasmLimits, WasmPlugin,
        };

        let events = Arc::new(Mutex::new(Vec::<String>::new()));

        struct RustLifecyclePlugin {
            events: Arc<Mutex<Vec<String>>>,
        }
        impl ModPlugin for RustLifecyclePlugin {
            fn metadata(&self) -> PluginMetadata {
                PluginMetadata::new("rust-lifecycle", "Rust Lifecycle", "1.0.0")
            }
            fn on_enable(&mut self, ctx: &mut ModContext) -> ModResult<()> {
                let e1 = Arc::clone(&self.events);
                ctx.register_hook::<LifecycleWorldEnter, _>(Phase::After, 0, move |p| {
                    e1.lock()
                        .unwrap()
                        .push(format!("enter:{}:{}:{}", p.area_id, p.act, p.difficulty));
                    HookFlow::Continue
                });
                let e2 = Arc::clone(&self.events);
                ctx.register_hook::<LifecycleWorldLeave, _>(Phase::After, 0, move |p| {
                    e2.lock().unwrap().push(format!("leave:{}", p.area_id));
                    HookFlow::Continue
                });
                let e3 = Arc::clone(&self.events);
                ctx.register_hook::<LifecycleFrameTick, _>(Phase::After, 0, move |p| {
                    e3.lock()
                        .unwrap()
                        .push(format!("tick:{}:{:.3}", p.frame_index, p.dt_seconds));
                    HookFlow::Continue
                });
                Ok(())
            }
        }

        let hooks = Arc::new(HookRegistry::new());
        let logger = Arc::new(TestLogger::default());
        let mut tracker = WorldLifecycleTracker::new_isolated();
        let t0 = Instant::now();

        // Zero-hook bypass still advances tracker state without invoking callbacks.
        tracker.on_frame_tick_with(&hooks, t0);
        assert_eq!(tracker.frame_index(), 1);
        assert!(events.lock().unwrap().is_empty());

        let mut manager = ModManager::new(Arc::clone(&hooks));
        manager.set_logger(logger.clone());
        manager
            .register_plugin(Box::new(RustLifecyclePlugin {
                events: Arc::clone(&events),
            }))
            .unwrap();
        manager
            .register_plugin(Box::new(WasmPlugin::from_bytes(
                PluginMetadata::new("wasm-enter-log", "Wasm Enter Log", "1.0.0"),
                build_wasm_logger("lifecycle.world_enter", 0, 0),
                WasmLimits::default(),
            )))
            .unwrap();
        manager
            .register_plugin(Box::new(WasmPlugin::from_bytes(
                PluginMetadata::new("wasm-leave-log", "Wasm Leave Log", "1.0.0"),
                build_wasm_logger("lifecycle.world_leave", 0, 0),
                WasmLimits::default(),
            )))
            .unwrap();
        manager
            .register_plugin(Box::new(WasmPlugin::from_bytes(
                PluginMetadata::new("wasm-tick-log", "Wasm Tick Log", "1.0.0"),
                build_wasm_logger("lifecycle.frame_tick", 0, 0),
                WasmLimits::default(),
            )))
            .unwrap();
        manager.enable_all().unwrap();

        // Enter Rogue Encampment (area 1, act 0, Hell=2), same area is no-op, tick, transition to Blood Moor (area 2), leave.
        tracker.on_world_snapshot_with(&hooks, Some(1), 0, 2);
        tracker.on_world_snapshot_with(&hooks, Some(1), 0, 2);
        tracker.on_frame_tick_with(&hooks, t0 + Duration::from_millis(16));
        tracker.on_world_snapshot_with(&hooks, Some(2), 0, 2);
        tracker.on_world_leave_with(&hooks);

        assert_eq!(
            *events.lock().unwrap(),
            vec![
                "enter:1:0:2",
                "tick:2:0.016",
                "leave:1",
                "enter:2:0:2",
                "leave:2",
            ]
        );
        {
            let wasm_logs = logger.messages.lock().unwrap();
            assert!(
                wasm_logs
                    .iter()
                    .any(|(id, msg)| id == "wasm-enter-log" && msg.contains(r#""area_id":1"#)),
                "wasm enter log missing: {wasm_logs:?}"
            );
            assert!(
                wasm_logs
                    .iter()
                    .any(|(id, msg)| id == "wasm-leave-log" && msg.contains(r#""area_id":2"#)),
                "wasm leave log missing: {wasm_logs:?}"
            );
            assert!(
                wasm_logs
                    .iter()
                    .any(|(id, msg)| id == "wasm-tick-log" && msg.contains(r#""frame_index":2"#)),
                "wasm tick log missing: {wasm_logs:?}"
            );
        }

        manager.disable_all();
        assert!(!hooks.has_any_hooks());
        events.lock().unwrap().clear();
        tracker.on_world_snapshot_with(&hooks, Some(40), 1, 2);
        tracker.on_frame_tick_with(&hooks, t0 + Duration::from_millis(32));
        tracker.on_world_leave_with(&hooks);
        assert!(events.lock().unwrap().is_empty());
    }
}
