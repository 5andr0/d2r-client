//! crates/client-split: the source-rule tests of `ui::hud::device_epoch_tests` that read bin files
//! (presentation/window.rs, window/world_host.rs), moved unchanged from src/ui/hud.rs.
//! They compile with the bin's tests at the same module path (main.rs `mod ui`), so the d2r_client_core
//! test target does not depend on, and rebuild after, every edit of those bin files.
//! One directory deeper than the original, so the include paths have one more `../`.

/// Source rule: every window device (`Gfx`) takes its own epoch and the window hands it to the HUD before the
/// HUD pass of the frame.
#[test]
fn window_hands_its_device_epoch_to_the_hud() {
    let window = include_str!("../../presentation/window.rs");
    let host = include_str!("../../presentation/window/world_host.rs");
    // The epoch is made before the UI renderer, which keys its texture cache on it.
    let made = |s: &str| s.matches("let device_epoch = crate::ui::hud::next_device_epoch();").count();
    assert_eq!(made(window), 1, "Gfx::new");
    assert_eq!(made(host), 1, "Gfx::with_world");
    let told = window.find("ui.ui.hud.on_device(g.device_epoch)").expect("the window tells the HUD its device");
    let pass = window.find("crate::ui::hud_pass(").expect("the HUD pass");
    assert!(told < pass, "the device first, then the pass");
    // The pass goes whenever the window lets go of a device: world adopt, level reopen, exit.
    let release = "ui.ui.hud.release_device_pass()";
    assert_eq!(host.matches(release).count(), 2, "adopt_host and reopen_world");
    let adopt = host.find("fn adopt_host").expect("adopt_host");
    let reopen = host.find("fn reopen_world").expect("reopen_world");
    let after = |from: usize, a: &str, b: &str| host[from..].find(a).expect(a) < host[from..].find(b).expect(b);
    assert!(after(adopt, release, "self.gfx = None;"), "before the window's own device goes");
    assert!(after(reopen, release, "drop((renderer, surface, queue, device));"), "before the world device handles go");
    let exiting = window.find("fn exiting(").expect("exiting");
    assert!(window[exiting..].find("self.release_ui_gpu();").expect("exit release") < window[exiting..].find("self.shared.close()").expect("close"));
    let release_ui = window.find("fn release_ui_gpu(").expect("release_ui_gpu");
    assert!(window[release_ui..].split("
}").next().unwrap().contains(release), "the exit path releases the HUD pass");
}
