//! crates/client-split: the approach switch and the monster unit type of `play::approach` (moved unchanged),
//! read by the library modules (`play::movement`, `inventory_actions`). approach re-exports both.

pub const UNIT_MONSTER: u32 = 1;

pub fn enabled() -> bool {
    std::env::var("D2R_APPROACH").map_or(true, |v| v.trim() != "0")
}
