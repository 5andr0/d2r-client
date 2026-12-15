//! The client's start-up pieces of the HUD, menu and options lane.
//!
//! - [`settings_folder`] (`main`, first): the client's settings folder `~/.d2r-client` (below).
//! - [`early_exports`] (`main`, before any thread): the stored Video values as the environment variables the engine
//!   crates of the world host read at their start (`d2r_options::video::exports`, as the viewer's
//!   `ui::early_store`). The run's own variable wins. Not exported: Vertical Sync (`D2R_PRESENT`) and Framerate
//!   Cap (`D2R_FRAMECAP`): the client window presents and paces itself; and no viewer or gameplay export (the
//!   viewer's monsters, difficulty, loading screen and players count are the server's in a connected game).
//! - [`start_modules`] (the window's UI creation): the client's module root through the d2r-modules init graph. Its
//!   one module, `bestiary` (phase Cpu, off with `D2R_CLIENT_BESTIARY=0` or `D2R_MODULE_BESTIARY=0`), loads the
//!   Bestiary catalogue from the installed game on its own thread; the page adopts the pending result
//!   (`Bestiary::adopt_pending`), so opening it never starts a second load.
use std::sync::mpsc;

use d2r_modules::{FnModule, Handle, Phase, Registry, Status, Switches};
use d2r_ui::bestiary::Catalogue;
use d2r_ui::options::store;

/// The client keeps its settings (options, key bindings, the saved sign-in,
/// character bindings, `settings1300.json`) in `~/.d2r-client` (`%USERPROFILE%\.d2r-client`). On the first start
/// the older folders are copied into it once, newest first, never over a newer file (`d2r_options::migrate`):
/// the engine's default `%LOCALAPPDATA%\D2RES` (without its `cache` and the `app` junction), the
/// older files in `%LOCALAPPDATA%\d2r-client` and `~/.d2rvs`. The older folders stay with a
/// note file (Evil Survivors and older builds still read them). A failed copy makes nothing and this run keeps the
/// `D2RES` folder; the next start tries again. `D2R_SETTINGS_DIR` moves the folder and skips the copy.
pub fn settings_folder() {
    use store::file::{self, SettingsPlace};
    use store::migrate::Legacy;
    let mut legacy = Vec::new();
    if let Some(d) = file::place_dir(SettingsPlace::DEFAULT) {
        legacy.push(Legacy::all(d, &["cache", "app"]));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        legacy.push(Legacy::only(std::path::PathBuf::from(local).join("d2r-client"), &["settings1300.json", "character_bindings"]));
    }
    if let Some(d) = file::place_dir(SettingsPlace::HomeDot(".d2rvs")) {
        legacy.push(Legacy::all(d, &[]));
    }
    for line in file::init_settings(SettingsPlace::HomeDot(".d2r-client"), &legacy, "d2r-client") {
        eprintln!("d2r-client {line}");
    }
}

/// The Video exports the client takes from the store (variable names; [`super::support::START_EXPORTS`]).
pub const EXPORTED: &[&str] = &[
    "D2R_ANTIALIASING", "D2R_AMBIENT_OCCLUSION", "D2R_PERSPECTIVE", "D2R_TEXTURE_QUALITY", "D2R_TEXTURE_ANISOTROPY",
    "D2R_CHARACTER_DETAIL", "D2R_ENVIRONMENT_DETAIL", "D2R_TRANSPARENCY_QUALITY", "D2R_VFX_QUALITY",
    "D2R_VFX_LIGHTING_QUALITY", "D2R_SHADOW_QUALITY", "D2R_SHARPENING", "D2R_GAMMA_HD",
];

/// The exports of `s` the client sets, in the store's order (a variable the run already has is left out).
pub fn exports_of(s: &store::Store, has: impl Fn(&str) -> bool) -> Vec<(&'static str, String)> {
    store::video::exports(s).into_iter().filter(|(k, _)| EXPORTED.contains(k) && !has(k)).collect()
}

/// The variables [`early_exports`] set (not the run's own: the live rows apply the store over them).
static EXPORTED_NOW: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// The variables [`early_exports`] set for this run.
#[cfg_attr(not(feature = "world"), allow(dead_code))]
pub fn exported_vars() -> &'static [String] {
    EXPORTED_NOW.get().map_or(&[], Vec::as_slice)
}

/// The stored Video values for this run (module note), and the stored Sound and Music for the front end's movie
/// sound and jukebox (`music`, cinema note). Call it first in `main`, before any thread exists.
pub fn early_exports() {
    if !super::switch_on(super::OPTIONS_ENV) {
        return;
    }
    let s = store::Store::load(Box::new(store::file::FileBackend::user()), |k| std::env::var(k).ok());
    if let Some(e) = &s.last_error {
        eprintln!("d2r-client options file: {e}");
    }
    if super::switch_on(super::SOUND_ENV) {
        let v = |id: &str| s.get_i64(id).clamp(0, 100) as u8;
        super::audio::feed_music(v(store::ids::SOUND), v(store::ids::MUSIC));
    }
    if !super::switch_on(super::EXPORTS_ENV) {
        return;
    }
    let mut set = Vec::new();
    for (k, v) in exports_of(&s, |k| std::env::var_os(k).is_some()) {
        // SAFETY: called as the first statement of `main` after the process caches, before any thread exists.
        unsafe { std::env::set_var(k, &v) };
        println!("d2r-client options file: {k}={v} for this run (Options window, applies at start)");
        set.push(k.to_string());
    }
    let _ = EXPORTED_NOW.set(set);
}

/// The started module root of the window.
pub struct Modules {
    pub boot: d2r_modules::Boot,
    /// the catalogue the `bestiary` module sends (None: the module is off)
    pub bestiary: Option<mpsc::Receiver<Result<Catalogue, String>>>,
}

/// The client's module registry: `bestiary` sends its catalogue on `tx`.
pub fn registry(tx: mpsc::Sender<Result<Catalogue, String>>) -> Registry {
    let mut r = Registry::new();
    r.add(
        FnModule::new("bestiary", Phase::Cpu, move |ctx| {
            if ctx.cancelled() {
                return Err("cancelled".into());
            }
            let loaded = load_catalogue();
            let summary = loaded.as_ref().map(|c| (c.entries.len(), c.load_ms)).map_err(Clone::clone);
            let _ = tx.send(loaded);
            summary.map(|(n, ms)| Box::new(format!("{n} entries, {ms:.0} ms")) as Handle)
        })
        .legacy(super::BESTIARY_ENV),
    );
    r
}

fn load_catalogue() -> Result<Catalogue, String> {
    use d2r_ui::assets::Files;
    let g = d2r_ui::assets::GameReader::new().map_err(|e| format!("game files: {e}"))?;
    d2r_ui::bestiary::load_catalogue(&|p: &str| g.read(p), None)
}

/// Starts the module root (module note); `switches` and `env` decide which modules run.
pub fn start_with(switches: &Switches, env: &dyn Fn(&str) -> Option<String>) -> Modules {
    let (tx, rx) = mpsc::channel();
    let boot = registry(tx).start_with(switches, env);
    boot.open(Phase::Cpu);
    let bestiary = match boot.status("bestiary") {
        Some(Status::Off(why)) => {
            println!("d2r-client modules: bestiary off ({why})");
            None
        }
        _ => Some(rx),
    };
    Modules { boot, bestiary }
}

/// [`start_with`] under the process environment.
pub fn start_modules() -> Modules {
    start_with(&Switches::from_env(), &|k| std::env::var(k).ok())
}
