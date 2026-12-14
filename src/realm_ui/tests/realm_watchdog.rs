use super::super::note_presented;
use d2r_render::world_limits::{heartbeat_beat, heartbeat_ms};
use std::time::Duration;

/// A realm screen without a 3D frame (a closed session) still presents; each present keeps the armed watchdog fed.
#[test]
fn a_presented_realm_frame_refreshes_the_armed_frame_watchdog() {
    heartbeat_beat();
    let armed = heartbeat_ms();
    assert_ne!(armed, 0);
    std::thread::sleep(Duration::from_millis(30));
    note_presented();
    assert!(heartbeat_ms() >= armed + 30, "{} after {armed}", heartbeat_ms());
}
