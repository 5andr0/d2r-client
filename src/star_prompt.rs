//! Optional GitHub invitation after an interactive game has finished.
//! The realm window owns game completion and excludes unattended sessions.

#[cfg(any(windows, test))]
mod state;

#[cfg(any(windows, test))]
const REPOSITORY: &str = "https://github.com/5andr0/d2r-client";

/// Called on the UI thread after the game workers have drained.
pub(crate) fn after_game() {
    #[cfg(all(windows, not(test)))]
    invite(state::claim, win::ask, win::open);
}

#[cfg(any(windows, test))]
fn invite(claim: impl FnOnce() -> bool, ask: impl FnOnce() -> bool, open: impl FnOnce(&'static str)) {
    // Record the invitation before showing it. Declining or a failed launch is final.
    if claim() && ask() {
        open(REPOSITORY);
    }
}

#[cfg(all(windows, not(test)))]
mod win {
    use std::ptr::null;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_TASKMODAL, MB_YESNO, MessageBoxW, SW_SHOWNORMAL,
    };

    // The existing windows-sys feature set does not include Win32_UI_Shell.
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: isize, operation: *const u16, file: *const u16, parameters: *const u16,
            directory: *const u16, show: i32,
        ) -> isize;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub(super) fn ask() -> bool {
        let title = wide("d2r-client");
        let text = wide(
            "If you enjoyed the game, would you like to open GitHub to give d2r-client a star?\n\n\
             You can add a star on the project page.",
        );
        // SAFETY: Both strings are terminated and live through this synchronous call.
        let answer = unsafe {
            MessageBoxW(0, text.as_ptr(), title.as_ptr(), MB_YESNO | MB_DEFBUTTON2 | MB_TASKMODAL)
        };
        answer == IDYES
    }

    pub(super) fn open(repository: &'static str) {
        let verb = wide("open");
        let url = wide(repository);
        // SAFETY: Pass the fixed HTTPS URL directly to the registered handler.
        // Both strings live through the call. There are no arguments or working directory.
        let result = unsafe {
            ShellExecuteW(0, verb.as_ptr(), url.as_ptr(), null(), null(), SW_SHOWNORMAL)
        };
        if result <= 32 {
            eprintln!("Could not open the d2r-client project page (Windows error {result}).");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_claim_suppresses_the_dialog() {
        invite(|| false, || panic!("unexpected dialog"), |_| panic!("unexpected browser"));
    }

    #[test]
    fn refusal_consumes_the_invitation() {
        let mut claimed = false;
        let mut asks = 0;
        for _ in 0..2 {
            invite(
                || !std::mem::replace(&mut claimed, true),
                || {
                    asks += 1;
                    false
                },
                |_| panic!("unexpected browser"),
            );
        }
        assert_eq!(asks, 1);
    }

    #[test]
    fn yes_opens_only_the_project_once() {
        let mut claimed = false;
        let mut opened = Vec::new();
        for _ in 0..2 {
            invite(
                || !std::mem::replace(&mut claimed, true),
                || true,
                |url| opened.push(url),
            );
        }
        assert_eq!(opened, ["https://github.com/5andr0/d2r-client"]);
    }
}
