//! crates/client-split: the source-rule tests of `ui::cursor::tests` that read bin files
//! (presentation/window.rs), moved unchanged from src/ui/cursor.rs.
//! They compile with the bin's tests at the same module path (main.rs `mod ui`), so the d2r_client_core
//! test target does not depend on, and rebuild after, every edit of those bin files.
//! One directory deeper than the original, so the include paths have one more `../`.

#[test]
fn window_hooks_feed_the_hand_cursor() {
    let w = include_str!("../../presentation/window.rs");
    let ev = w.find("fn dispatch_window_event(").unwrap();
    let observe = w[ev..].find("ui.ui.cursor.observe(&event, Instant::now());").expect("every window event");
    assert!(observe < w[ev..].find("match event {").unwrap(), "before the arms that return early");
    let wait = w.find("fn presentation_deadline(").unwrap(); // about_to_wait delegates to it
    let update = w[wait..].find("ui.ui.cursor.update(event_loop, &g.window, Instant::now());").expect("each loop turn");
    assert!(update < w[wait..].find("if self.occluded").unwrap());
    let capture = w.find("ui.ui.cursor.capture(ui.cursor, [frame.texture.width(), frame.texture.height()]);").expect("recorder");
    assert!(capture < w.find("ui.ui.rec.frame(").unwrap());
    assert!(include_str!("../recorder.rs").contains("&win32::Window(pointer)"));
}
