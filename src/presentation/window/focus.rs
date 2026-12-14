//! Whether the game window owns mouse input.
//!
//! A stale focus flag can block mouse clicks after closing the waypoint menu even while keyboard input works.
//!
//! **winit 0.30.13 on Windows:** `has_focus` is a cached `is_active && is_focused`. `is_active` changes only on
//! `WM_NCACTIVATE` and `is_focused` only on `WM_SETFOCUS` / `WM_KILLFOCUS`. A stray `WM_NCACTIVATE(FALSE)` while
//! the window stays the foreground window clears it, and a click on the foreground window sends no new activation.
//! The cached flag then stays false for the rest of the session. Every pointer gate of the window uses it. Keys still
//! arrive because the window still has the keyboard focus. Which message cleared the flag after the waypoint menu
//! is UNRESOLVED: the field log is only the tail of the session.
//!
//! **Rule (HOST POLICY):** the window owns the input when winit says so or when the OS foreground window is this
//! window (`GetForegroundWindow`). A real switch to another application clears both. Disagreements are logged once
//! per change. Off switch: `D2R_FOCUS=0` (winit's flag alone, as in ZIP 6).

/// Off switch (module note).
pub(super) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_FOCUS").map(|v| v.trim() != "0").unwrap_or(true))
}

/// The rule of the module note: winit's cached flag, or the OS foreground window (None: not known on this OS).
pub(super) fn owns_input(winit_focus: bool, os_foreground: Option<bool>, on: bool) -> bool {
    winit_focus || (on && os_foreground == Some(true))
}

/// Whether `window` is the OS foreground window (None off Windows or without a Win32 handle).
fn os_foreground(window: &winit::window::Window) -> Option<bool> {
    #[cfg(windows)]
    {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = window.window_handle().ok()?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else { return None };
        let foreground = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        Some(foreground == handle.hwnd.get())
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

/// The window's input focus (module note); a disagreement with winit is logged once per change.
pub(super) fn window_focused(window: &winit::window::Window) -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static STALE: AtomicBool = AtomicBool::new(false);
    if super::hand::active() { return true; } // The test hand's script owns the input
    let winit_focus = window.has_focus();
    if winit_focus || !on() {
        STALE.store(false, Ordering::Relaxed);
        return winit_focus;
    }
    let foreground = os_foreground(window);
    let owns = owns_input(winit_focus, foreground, true);
    if STALE.swap(owns, Ordering::Relaxed) != owns && owns {
        eprintln!("d2r-client input: winit reports no focus but the window is the foreground window; the input stays on (focus, D2R_FOCUS=0 off)");
    }
    owns
}

#[cfg(test)]
mod tests {
    use super::owns_input;

    #[test]
    fn focus_ownership_distinguishes_unavailable_foreground_from_a_positive_match() {
        // Columns: foreground unavailable, another window, this window.
        for (cached, fallback, expected) in [
            (false, false, [false, false, false]),
            (false, true, [false, false, true]),
            (true, false, [true, true, true]),
            (true, true, [true, true, true]),
        ] {
            let actual = [None, Some(false), Some(true)].map(|os| owns_input(cached, os, fallback));
            assert_eq!(actual, expected, "cached={cached} fallback={fallback}");
        }
    }

    /// ZIP 6 field log: winit's cached focus is false while the window is the foreground window. The clicks reach
    /// the game again; a real switch to another application still stops them; the off switch keeps ZIP 6.
    #[test]
    fn a_stale_winit_focus_does_not_block_the_foreground_window() {
        // the field state: winit false, OS foreground this window
        assert!(owns_input(false, Some(true), true), "the stuck-click state of the ZIP 6 log");
        assert!(!owns_input(false, Some(true), false), "D2R_FOCUS=0 keeps the ZIP 6 behavior");
        // another application in front
        assert!(!owns_input(false, Some(false), true));
        // no OS answer: winit decides
        assert!(!owns_input(false, None, true));
        assert!(owns_input(true, None, true));
        assert!(owns_input(true, Some(false), true), "winit's own focus is kept");
    }
}
