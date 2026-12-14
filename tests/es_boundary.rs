//! The connected client must use engine item effects and keep Evil Survivors crates out of its dependency graph.
//!
//! The connected client draws the class-independent item effects (the Fallen torch flame) from the engine
//! (`d2r_render::world_host::item_fx`), never from the Evil Survivors crates. The test reads the client's
//! committed `Cargo.lock` (compiled in, so the check does not depend on a source checkout or a cargo binary at run
//! time) and fails when the resolved graph holds an ES crate under any feature set, and checks that the world build
//! opts in to the engine item effects.

use std::collections::BTreeSet;

const ES_CRATES: [&str; 3] = ["d2r-es", "d2r-es-viewer", "d2r-runtime"];
const CARGO_LOCK: &str = include_str!("../Cargo.lock");
const MAIN_RS: &str = include_str!("../src/main.rs");

/// Package names of the client's lockfile: every crate the workspace resolves, for every feature and target.
fn locked_packages(lock: &str) -> BTreeSet<String> {
    lock.lines()
        .filter_map(|line| line.strip_prefix("name = \""))
        .filter_map(|rest| rest.strip_suffix('"'))
        .map(str::to_owned)
        .collect()
}

fn es_links(reach: &BTreeSet<String>) -> Vec<&'static str> {
    ES_CRATES.iter().copied().filter(|c| reach.contains(*c)).collect()
}

#[test]
fn client_does_not_link_evil_survivors_crates() {
    let locked = locked_packages(CARGO_LOCK);
    assert!(locked.contains("d2r-client") && locked.contains("d2-gs"), "Cargo.lock package list incomplete");
    assert!(es_links(&locked).is_empty(), "d2r-client resolves ES crates {:?}", es_links(&locked));
}

#[test]
fn guard_detects_an_es_crate() {
    let reach: BTreeSet<String> = ["d2r-client", "d2r-render", "d2r-es-viewer"].map(String::from).into();
    assert_eq!(es_links(&reach), ["d2r-es-viewer"]);
    let lock = "[[package]]\nname = \"d2r-runtime\"\nversion = \"0.1.0\"\n";
    assert_eq!(es_links(&locked_packages(lock)), ["d2r-runtime"]);
}

#[test]
fn world_build_opts_in_to_the_engine_item_effects() {
    assert!(MAIN_RS.contains("item_fx::use_engine_item_fx()"), "d2r-client main no longer opts in to the engine torch / item effects");
}
