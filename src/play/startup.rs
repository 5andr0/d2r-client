//! crates/client-split: `open_assets` (moved from play.rs unchanged): the game files and the prewarm threads
//! before a window opens. play.rs re-exports it as `crate::play::open_assets`.

pub fn open_assets() -> Result<(), Box<dyn std::error::Error>> {
    use d2r_assets::gamefiles;
    if gamefiles::init_from_env()?.is_none() {
        let cache = d2r_assets::app_paths::cache_root();
        gamefiles::init(&cache)?;
    }
    // Bind before starting prewarm. Realm startup reuses this cached profile.
    // The engine queries the live session on each frame, including after disconnect.
    #[cfg(feature = "world")]
    if crate::ruleset::d2r() {
        crate::ruleset::bind_installed_profile()?;
        d2r_render::map_particles::castapi::monfx::warlock_demon::register_native(
            crate::world_feed::warlock_enabled,
        );
        d2r_render::map_particles::castapi::register_warlock_flights(
            crate::world_feed::warlock_enabled,
        );
    }
    // Pre-open CASC storage off the main thread so it overlaps D2GS handshake,
    // item sounds, and Gfx::new instead of stalling [main] (~247 ms) on the first mirror miss
    // (`D2R_CASC_PREOPEN=0`: open lazily on first read).
    if std::env::var("D2R_CASC_PREOPEN").map_or(true, |v| v.trim() != "0") {
        if let Some(files) = gamefiles::active() {
            let _ = std::thread::Builder::new()
                .name("casc-preopen".into())
                .spawn(move || {
                    let _ = files.open_storage();
                });
        }
    }
    #[cfg(all(windows, feature = "world"))]
    d2r_render::prepared::packaging::direct::DirectSession::prewarm_shared();
    crate::presentation::prewarm_ui_instance();
    Ok(())
}
