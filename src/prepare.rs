//! `d2r-client prepare-casts` builds and publishes the same `cast-sorc` entry as the first world launch after an update.
//!
//! - No window, no device, no network: the game files (`play::open_assets`, as `play`) and the cast catalogue build
//!   (`cast::extend_catalogue`, the same `build_cast_state` the world host runs) only.
//! - The same entry identity as the world host of this package: the same converter, the same installed inputs and
//!   the same root (`D2R_CLIENT_WORLD_ROOT`, default the working directory, as `world_root`). `D2R_CAST_CLASSES`
//!   filters the runtime build only, so the published entry is the same with or without it.
//! - A conversion stopped part way (window closed, cap) keeps its journal, and the next run or start takes the
//!   journaled bundles (resume).
//! - glass2: also the glass programs (`world_host::glass::prepare_programs_cpu`), into the translator
//!   cache the world reads.
//! - Use: once per new package, before a capped GPU hold, so the hold starts with a warm cache. Exit 0 when the
//!   catalogue holds cast effects, 2 when none were built (the console names the failure).
use std::path::PathBuf;

pub const VERB: &str = "prepare-casts";

pub fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if !args.is_empty() {
        return Err(format!("usage: d2r-client {VERB}").into());
    }
    let t0 = std::time::Instant::now();
    crate::play::open_assets()?;
    let root = std::env::var_os("D2R_CLIENT_WORLD_ROOT").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let mut catalogue = d2r_render::map_particles::Catalogue { effects: Default::default() };
    // Under the world host's scope, so the entry key is the one the world host reads (its params carry the
    // world-only catalogue tag); before, this published an entry the client never reused.
    #[cfg(windows)]
    d2r_render::world_host::client::prepare_as_world(|| d2r_render::map_particles::cast::extend_catalogue(&mut catalogue, &root))?;
    #[cfg(not(windows))]
    d2r_render::map_particles::cast::extend_catalogue(&mut catalogue, &root);
    let n = catalogue.effects.len();
    // The glass programs too (a glass item can drop at join; on a cold translator cache they needed
    // about 10 s after the join). A failure is reported and does not fail the verb (the world prepares them again).
    #[cfg(windows)]
    match d2r_render::world_host::glass::prepare_programs_cpu(&root) {
        Ok((pairs, ms)) => println!("prepare: glass programs prepared on the CPU in {:.1} s: {pairs} pairs", ms / 1e3),
        Err(e) => println!("prepare: glass programs WITHHELD ({e}); the world prepares them when it opens"),
    }
    if d2r_render::prepared::packaging::direct::direct_pvm_on() {
        println!(
            "prepare: direct live PVM is active ({}=1 default) — no cast .pack cache written; verified {n} cast effects in memory in {:.1} s",
            d2r_render::prepared::packaging::direct::DIRECT_PVM_ENV,
            t0.elapsed().as_secs_f64()
        );
    } else {
        println!("prepare: skill effects prepared on the CPU in {:.1} s: {n} cast effects", t0.elapsed().as_secs_f64());
    }
    if n == 0 {
        std::process::exit(2);
    }
    Ok(())
}
