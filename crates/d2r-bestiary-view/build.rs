//! The private test overlay of the integration tests: see the client's build.rs (`private_overlay`). The overlay
//! tree is the client checkout's `.workspace/private`, two levels above this crate.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(d2r_private_overlay)");
    println!("cargo:rerun-if-env-changed=D2R_PRIVATE_OVERLAY");
    let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let manifest = root.join("../../.workspace/private/MANIFEST.sha256");
    let off = std::env::var("D2R_PRIVATE_OVERLAY").is_ok_and(|v| v == "off");
    if manifest.is_file() {
        println!("cargo:rerun-if-changed={}", manifest.display());
        if !off {
            println!("cargo:rustc-cfg=d2r_private_overlay");
            return;
        }
    }
    println!("cargo:warning=private test overlay not used (.workspace/private): its tests are compiled out");
}
