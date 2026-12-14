//! Optional GitHub invitation after the full client has closed following an interactive game.
//! Leaving an in-game match back to Character Select or Lobby only marks this client session
//! eligible; the prompt runs once right before process exit, never while the client window is open.

#[cfg(any(all(unix, not(target_os = "macos")), test))]
mod linux;
#[cfg(any(target_os = "macos", test))]
mod macos;
mod state;

const REPOSITORY: &str = "https://github.com/5andr0/d2r-client";

const PROMPT_TITLE: &str = "d2r-client";

const PROMPT_TEXT: &str =
    "If you enjoyed the game, would you like to open GitHub to give d2r-client a star?\n\n\
     You can add a star on the project page.";

pub(crate) const UNATTENDED_ENVS: &[&str] = &[
    "D2R_NO_STAR_PROMPT",
    "D2R_STOP_FILE",
    "D2R_CLIENT_EXIT_AFTER_WORLD_S",
    "D2R_CLIENT_FRAME_DUMP_DIR",
    "D2R_CLIENT_MOVE_SCRIPT",
    "D2R_HAND",
    "D2R_REALM_LOOP",
    "D2R_TCPIP_AUTO",
    "D2R_NATIVE_LIFECYCLE",
    "D2R_CLIENT_PROFILE",
];

pub(crate) fn allowed_by_env(test_drivers: bool, set: impl Fn(&str) -> bool) -> bool {
    !test_drivers && !UNATTENDED_ENVS.iter().copied().any(set)
}

/// Tracks whether this client process completed at least one interactive in-game session.
/// Returning from a match to Character Select or Lobby only records eligibility without
/// displaying any dialog; the prompt runs only after the full client has closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClientExitPrompt {
    played_game: bool,
}

impl ClientExitPrompt {
    pub(crate) fn record_game_completed(&mut self) {
        self.played_game = true;
    }

    #[cfg(test)]
    pub(crate) fn played_game(&self) -> bool {
        self.played_game
    }

    pub(crate) fn should_prompt_on_exit(self, allowed: bool) -> bool {
        self.played_game && allowed
    }

    #[cfg(test)]
    pub(crate) fn on_client_exit(
        self,
        allowed: bool,
        claim: impl FnOnce() -> bool,
        ask: impl FnOnce() -> bool,
        open: impl FnOnce(&'static str),
    ) {
        if self.should_prompt_on_exit(allowed) {
            invite(claim, ask, open);
        }
    }
}

/// Called on the main thread right before process exit, after the client window,
/// event loop, and game workers have completely closed.
pub(crate) fn after_client_exit() {
    #[cfg(all(windows, not(test)))]
    invite(state::claim, win::ask, win::open);
    #[cfg(all(target_os = "macos", not(test)))]
    invite(state::claim, macos::ask, macos::open);
    #[cfg(all(unix, not(target_os = "macos"), not(test)))]
    invite_if(linux::can_ask, state::claim, linux::ask, linux::open);
}

#[cfg(any(windows, target_os = "macos", test))]
fn invite(claim: impl FnOnce() -> bool, ask: impl FnOnce() -> bool, open: impl FnOnce(&'static str)) {
    invite_if(|| true, claim, ask, open);
}

#[cfg(any(windows, unix, test))]
fn invite_if(
    ready: impl FnOnce() -> bool,
    claim: impl FnOnce() -> bool,
    ask: impl FnOnce() -> bool,
    open: impl FnOnce(&'static str),
) {
    // Only claim the marker when this session can actually present a dialog.
    // Once claimed before showing it, declining or a failed launch is final.
    if ready() && claim() && ask() {
        open(REPOSITORY);
    }
}

#[cfg(windows)]
mod win {
    use super::{PROMPT_TEXT, PROMPT_TITLE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_SETFOREGROUND, MB_TASKMODAL, MB_YESNO, MessageBoxW,
    };

    pub(super) fn dialog_flags() -> u32 {
        MB_YESNO | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TASKMODAL
    }

    pub(super) fn answered_yes(answer: i32) -> bool {
        answer == IDYES
    }

    pub(super) fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    #[cfg_attr(all(test, not(feature = "world")), allow(dead_code))]
    pub(super) fn ask() -> bool {
        let title = wide(PROMPT_TITLE);
        let text = wide(PROMPT_TEXT);
        // SAFETY: Both strings are terminated and live through this synchronous call.
        // Owner HWND is 0 (no owner) because the client window has already closed.
        let answer = unsafe {
            MessageBoxW(0, text.as_ptr(), title.as_ptr(), dialog_flags())
        };
        answered_yes(answer)
    }

    #[cfg(not(test))]
    // The existing windows-sys feature set does not include Win32_UI_Shell.
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: isize, operation: *const u16, file: *const u16, parameters: *const u16,
            directory: *const u16, show: i32,
        ) -> isize;
    }

    #[cfg(not(test))]
    pub(super) fn open(repository: &'static str) {
        use std::ptr::null;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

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
    fn unavailable_ready_check_skips_claim_and_dialog() {
        invite_if(
            || false,
            || panic!("unexpected claim"),
            || panic!("unexpected dialog"),
            |_| panic!("unexpected browser"),
        );
    }

    #[test]
    fn macos_dialog_uses_argv_defaults_to_no_and_only_yes_opens_repository() {
        assert_eq!(macos::PROGRAM, "osascript");
        assert_eq!(macos::open_command(REPOSITORY), ("open", [REPOSITORY]));

        let args = macos::dialog_args(PROMPT_TITLE, PROMPT_TEXT);
        let sep = args.iter().position(|&arg| arg == "--").expect("missing argv separator");
        assert_eq!(&args[sep + 1..], &[PROMPT_TITLE, PROMPT_TEXT]);

        let script: Vec<&str> = args[..sep]
            .chunks_exact(2)
            .map(|pair| {
                assert_eq!(pair[0], "-e");
                pair[1]
            })
            .collect();
        let joined = script.join("\n");
        assert!(joined.contains("on run argv"));
        assert!(joined.contains("item 1 of argv"));
        assert!(joined.contains("item 2 of argv"));
        assert!(joined.contains(r#"buttons {"No", "Yes"}"#));
        assert!(joined.contains(r#"default button "No""#));
        assert!(joined.contains(r#"cancel button "No""#));
        assert!(!joined.contains(PROMPT_TITLE));
        assert!(!joined.contains(PROMPT_TEXT));

        // Verify adversarial strings stay strictly in argv, never interpolated into AppleScript.
        let evil_title = r#"-e "do shell script \"id\"""#;
        let evil_text = "line1\n\"quote\"\\backslash";
        let evil_args = macos::dialog_args(evil_title, evil_text);
        assert_eq!(&evil_args[sep + 1..], &[evil_title, evil_text]);
        assert_eq!(&evil_args[..sep], &args[..sep]);

        assert!(macos::answered_yes(true, b"button returned:Yes\n"));
        assert!(macos::answered_yes(true, b"button returned:Yes"));
        assert!(macos::answered_yes(true, b"Yes\n"));
        assert!(!macos::answered_yes(false, b"button returned:Yes\n"));
        assert!(!macos::answered_yes(false, b"Yes\n"));
        assert!(!macos::answered_yes(true, b"button returned:No\n"));
        assert!(!macos::answered_yes(true, b"No\n"));
        assert!(!macos::answered_yes(true, b""));
        assert!(!macos::answered_yes(true, b"button returned:Yes, gave up:true\n"));
        assert!(!macos::answered_yes(true, &[0xFF, 0xFE]));
    }

    #[test]
    fn linux_dialog_builders_default_to_no_and_open_uses_xdg_open() {
        assert_eq!(linux::open_command(REPOSITORY), ("xdg-open", [REPOSITORY]));

        assert_eq!(linux::DialogTool::Zenity.program(), "zenity");
        assert_eq!(
            linux::DialogTool::Zenity.args(PROMPT_TITLE, PROMPT_TEXT),
            vec![
                "--question",
                "--title=d2r-client",
                &format!("--text={PROMPT_TEXT}"),
                "--ok-label=Yes",
                "--cancel-label=No",
                "--default-cancel",
            ],
        );

        assert_eq!(linux::DialogTool::Kdialog.program(), "kdialog");
        assert_eq!(
            linux::DialogTool::Kdialog.args(PROMPT_TITLE, PROMPT_TEXT),
            vec!["--title", PROMPT_TITLE, "--defaultno", "--yesno", PROMPT_TEXT],
        );

        assert!(linux::answered_yes(Some(0)));
        for refused in [Some(1), Some(5), Some(255), Some(-1), None] {
            assert!(!linux::answered_yes(refused), "unexpected yes for {refused:?}");
        }
    }

    #[test]
    fn linux_fallback_probes_zenity_then_kdialog_and_handles_missing_helpers() {
        use std::io::{self, ErrorKind};

        // zenity answers Yes -> kdialog never invoked.
        let mut seen = Vec::new();
        assert!(linux::ask_with(PROMPT_TITLE, PROMPT_TEXT, |prog, _| {
            seen.push(prog.to_string());
            Ok(Some(0))
        }));
        assert_eq!(seen, ["zenity"]);

        // zenity answers No/Cancel -> stops immediately without probing kdialog.
        for code in [Some(1), Some(5), None] {
            let mut seen = Vec::new();
            assert!(!linux::ask_with(PROMPT_TITLE, PROMPT_TEXT, |prog, _| {
                seen.push(prog.to_string());
                Ok(code)
            }));
            assert_eq!(seen, ["zenity"]);
        }

        // zenity missing -> falls back to kdialog (Yes and No).
        for (kdialog_code, expected) in [(Some(0), true), (Some(1), false)] {
            let mut seen = Vec::new();
            let result = linux::ask_with(PROMPT_TITLE, PROMPT_TEXT, |prog, _| {
                seen.push(prog.to_string());
                if prog == "zenity" {
                    Err(io::Error::from(ErrorKind::NotFound))
                } else {
                    Ok(kdialog_code)
                }
            });
            assert_eq!(result, expected);
            assert_eq!(seen, ["zenity", "kdialog"]);
        }

        // Both missing -> returns false safely.
        let mut seen = Vec::new();
        assert!(!linux::ask_with(PROMPT_TITLE, PROMPT_TEXT, |prog, _| {
            seen.push(prog.to_string());
            Err(io::Error::from(ErrorKind::NotFound))
        }));
        assert_eq!(seen, ["zenity", "kdialog"]);

        // Non-NotFound spawn failure does not probe further.
        let mut seen = Vec::new();
        assert!(!linux::ask_with(PROMPT_TITLE, PROMPT_TEXT, |prog, _| {
            seen.push(prog.to_string());
            Err(io::Error::from(ErrorKind::PermissionDenied))
        }));
        assert_eq!(seen, ["zenity"]);
    }

    #[test]
    fn linux_display_and_helper_readiness_gates_claiming() {
        use std::ffi::{OsStr, OsString};
        use std::path::Path;

        let env_of = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| OsString::from(v))
        };

        assert!(!linux::has_display(env_of(&[])));
        assert!(!linux::has_display(env_of(&[("DISPLAY", ""), ("WAYLAND_DISPLAY", "")])));
        assert!(linux::has_display(env_of(&[("DISPLAY", ":0")])));
        assert!(linux::has_display(env_of(&[("WAYLAND_DISPLAY", "wayland-0")])));

        let zenity_bin = Path::new("/usr/bin").join("zenity");
        let kdialog_bin = Path::new("/usr/local/bin").join("kdialog");

        assert_eq!(
            linux::find_dialog_tool(Some(OsStr::new("/usr/local/bin:/usr/bin")), |p| {
                p == zenity_bin || p == kdialog_bin
            }),
            Some(linux::DialogTool::Zenity),
        );
        assert_eq!(
            linux::find_dialog_tool(Some(OsStr::new("/usr/local/bin:/usr/bin")), |p| p == kdialog_bin),
            Some(linux::DialogTool::Kdialog),
        );
        assert_eq!(
            linux::find_dialog_tool(Some(OsStr::new("/usr/local/bin:/usr/bin")), |_| false),
            None,
        );
        assert_eq!(linux::find_dialog_tool(Some(OsStr::new("")), |_| true), None);
        assert_eq!(
            linux::find_dialog_tool(None, |p| p == Path::new("/usr/bin").join("kdialog")),
            Some(linux::DialogTool::Kdialog),
        );

        // Headless or missing helpers suppress claiming so the marker is never burned unseen.
        let headless = env_of(&[("PATH", "/usr/bin")]);
        assert!(!linux::can_ask_with(headless, |p| p == zenity_bin));
        let desktop = env_of(&[("DISPLAY", ":0"), ("PATH", "/usr/local/bin:/usr/bin")]);
        assert!(!linux::can_ask_with(desktop, |_| false));
        assert!(linux::can_ask_with(desktop, |p| p == kdialog_bin));

        invite_if(
            || linux::can_ask_with(desktop, |_| false),
            || panic!("must not claim when no dialog helper is installed"),
            || panic!("must not ask when no dialog helper is installed"),
            |_| panic!("must not open browser"),
        );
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

    #[test]
    fn returning_from_game_only_marks_eligibility_without_prompting() {
        let mut session = ClientExitPrompt::default();
        assert!(!session.played_game());

        // Returning to Character Select or Lobby records eligibility in memory only.
        session.record_game_completed();
        assert!(session.played_game());

        // Subsequent matches in the same client run keep eligibility set without prompting.
        session.record_game_completed();
        assert!(session.played_game());
        assert!(session.should_prompt_on_exit(true));
        assert!(!session.should_prompt_on_exit(false));
    }

    #[test]
    fn exiting_client_after_playing_prompts_once_and_persists_across_runs() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static NEXT: AtomicUsize = AtomicUsize::new(0);
        #[cfg(windows)]
        let base = std::env::temp_dir();
        #[cfg(not(windows))]
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());

        for accept in [true, false] {
            let root = base.join(format!(
                "star-client-exit-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            std::fs::create_dir(&root).unwrap();

            let mut asks = 0usize;
            let mut opened = Vec::new();

            // Run 1: user plays a match, returns to Character Select, plays another, then exits client.
            let mut run1 = ClientExitPrompt::default();
            run1.record_game_completed();
            run1.record_game_completed();
            assert!(!state::marker_path(&root).exists());

            run1.on_client_exit(
                true,
                || state::claim_in_dir(&root),
                || {
                    asks += 1;
                    accept
                },
                |url| opened.push(url),
            );
            assert_eq!(asks, 1);
            assert_eq!(opened.len(), usize::from(accept));
            if accept {
                assert_eq!(opened, [REPOSITORY]);
            }
            assert!(state::marker_path(&root).is_file());

            // Run 2: new client process plays a match and exits; persisted marker suppresses prompting.
            let mut run2 = ClientExitPrompt::default();
            run2.record_game_completed();
            run2.on_client_exit(
                true,
                || state::claim_in_dir(&root),
                || panic!("must not prompt again once persisted"),
                |_| panic!("must not open browser again once persisted"),
            );
            assert_eq!(asks, 1);

            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn exiting_client_without_playing_never_prompts() {
        let session = ClientExitPrompt::default();
        assert!(!session.played_game());
        assert!(!session.should_prompt_on_exit(true));
        session.on_client_exit(
            true,
            || panic!("must not claim marker when no game was played"),
            || panic!("must not show dialog when no game was played"),
            |_| panic!("must not open browser when no game was played"),
        );
    }

    #[test]
    fn suppressed_client_exit_never_prompts_even_after_playing() {
        let mut session = ClientExitPrompt::default();
        session.record_game_completed();
        assert!(!session.should_prompt_on_exit(false));
        session.on_client_exit(
            false,
            || panic!("must not claim marker when suppressed"),
            || panic!("must not show dialog when suppressed"),
            |_| panic!("must not open browser when suppressed"),
        );
    }

    #[test]
    fn unattended_environment_suppresses_prompt() {
        assert!(allowed_by_env(false, |_| false));
        assert!(!allowed_by_env(true, |_| false));
        for key in UNATTENDED_ENVS {
            assert!(!allowed_by_env(false, |name| name == *key), "{key}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn dialog_defaults_to_no_and_only_yes_opens_repository() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IDCANCEL, IDNO, IDYES, MB_DEFBUTTON2, MB_SETFOREGROUND, MB_TASKMODAL, MB_YESNO,
        };
        const MB_DEFMASK: u32 = 0x0F00;

        let flags = win::dialog_flags();
        assert_ne!(flags & MB_YESNO, 0);
        assert_eq!(flags & MB_DEFMASK, MB_DEFBUTTON2);
        assert_ne!(flags & MB_TASKMODAL, 0);
        assert_ne!(flags & MB_SETFOREGROUND, 0);

        assert!(win::answered_yes(IDYES));
        for refused in [IDNO, IDCANCEL, 0, -1] {
            assert!(!win::answered_yes(refused), "unexpected yes for code {refused}");
        }
        assert_eq!(REPOSITORY, "https://github.com/5andr0/d2r-client");
        assert_eq!(PROMPT_TITLE, "d2r-client");
        assert!(PROMPT_TEXT.contains("GitHub") && PROMPT_TEXT.contains("star"));
        assert_eq!(win::wide(PROMPT_TITLE).last().copied(), Some(0));
    }

    #[cfg(all(windows, feature = "world"))]
    #[test]
    #[ignore = "Interactive Windows desktop dialog capture; run under gpu_run with D2R_STAR_DIALOG_SHOT=<png path>"]
    fn live_windows_dialog_defaults_to_no_and_captures_png() {
        use std::ffi::c_void;
        use std::fs::File;
        use std::io::BufWriter;
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
        use windows_sys::Win32::UI::WindowsAndMessaging::{IDNO, IDYES, IsWindowVisible, PostMessageW, WM_CLOSE};

        const DM_GETDEFID: u32 = 0x0400;
        const WM_KEYDOWN: u32 = 0x0100;
        const WM_KEYUP: u32 = 0x0101;
        const VK_RETURN: usize = 0x0D;
        const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;
        const BI_RGB: u32 = 0;
        const DIB_RGB_COLORS: u32 = 0;

        #[repr(C)]
        struct BitmapInfoHeader {
            size: u32,
            width: i32,
            height: i32,
            planes: u16,
            bit_count: u16,
            compression: u32,
            size_image: u32,
            x_pels: i32,
            y_pels: i32,
            clr_used: u32,
            clr_important: u32,
        }

        #[repr(C)]
        struct BitmapInfo {
            header: BitmapInfoHeader,
            colors: [u32; 1],
        }

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThreadId() -> u32;
        }

        #[link(name = "user32")]
        unsafe extern "system" {
            fn EnumThreadWindows(
                thread_id: u32,
                callback: unsafe extern "system" fn(HWND, LPARAM) -> BOOL,
                lparam: LPARAM,
            ) -> BOOL;
            fn EnumChildWindows(
                parent: HWND,
                callback: unsafe extern "system" fn(HWND, LPARAM) -> BOOL,
                lparam: LPARAM,
            ) -> BOOL;
            fn GetWindowTextW(hwnd: HWND, out: *mut u16, max_count: i32) -> i32;
            fn GetDlgItem(hwnd: HWND, id: i32) -> HWND;
            fn SendMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
            fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> BOOL;
            fn GetWindowDC(hwnd: HWND) -> isize;
            fn ReleaseDC(hwnd: HWND, hdc: isize) -> i32;
            fn PrintWindow(hwnd: HWND, hdc: isize, flags: u32) -> BOOL;
        }

        #[link(name = "gdi32")]
        unsafe extern "system" {
            fn CreateCompatibleDC(hdc: isize) -> isize;
            fn DeleteDC(hdc: isize) -> BOOL;
            fn CreateCompatibleBitmap(hdc: isize, w: i32, h: i32) -> isize;
            fn SelectObject(hdc: isize, obj: isize) -> isize;
            fn DeleteObject(obj: isize) -> BOOL;
            fn GetDIBits(
                hdc: isize,
                hbm: isize,
                start: u32,
                lines: u32,
                bits: *mut c_void,
                info: *mut BitmapInfo,
                usage: u32,
            ) -> i32;
        }

        fn window_text(hwnd: HWND) -> String {
            let mut buf = [0u16; 512];
            // SAFETY: Valid buffer and live HWND.
            let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
            if len <= 0 { String::new() } else { String::from_utf16_lossy(&buf[..len as usize]) }
        }

        unsafe extern "system" fn find_visible(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: lparam points to an Option<HWND> on the caller's stack.
            unsafe {
                if IsWindowVisible(hwnd) != 0 && window_text(hwnd) == PROMPT_TITLE {
                    *(lparam as *mut HWND) = hwnd;
                    return 0;
                }
            }
            1
        }

        unsafe extern "system" fn collect_child_text(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: lparam points to a Vec<String> on the caller's stack.
            unsafe {
                let text = window_text(hwnd);
                if !text.is_empty() {
                    (*(lparam as *mut Vec<String>)).push(text);
                }
            }
            1
        }

        fn capture_rgba(hwnd: HWND) -> (u32, u32, Vec<u8>) {
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            // SAFETY: Live dialog HWND.
            assert_ne!(unsafe { GetWindowRect(hwnd, &mut rect) }, 0, "GetWindowRect failed");
            let w = (rect.right - rect.left).max(1) as u32;
            let h = (rect.bottom - rect.top).max(1) as u32;
            // SAFETY: Matched GDI handles released before returning.
            unsafe {
                let win_dc = GetWindowDC(hwnd);
                assert_ne!(win_dc, 0, "GetWindowDC failed");
                let mem_dc = CreateCompatibleDC(win_dc);
                assert_ne!(mem_dc, 0, "CreateCompatibleDC failed");
                let bmp = CreateCompatibleBitmap(win_dc, w as i32, h as i32);
                assert_ne!(bmp, 0, "CreateCompatibleBitmap failed");
                let prev = SelectObject(mem_dc, bmp);
                assert_ne!(PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT), 0, "PrintWindow failed");
                let mut info = BitmapInfo {
                    header: BitmapInfoHeader {
                        size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                        width: w as i32,
                        height: -(h as i32), // top-down DIB
                        planes: 1,
                        bit_count: 32,
                        compression: BI_RGB,
                        size_image: 0,
                        x_pels: 0,
                        y_pels: 0,
                        clr_used: 0,
                        clr_important: 0,
                    },
                    colors: [0],
                };
                let mut bgra = vec![0u8; (w * h * 4) as usize];
                let rows = GetDIBits(mem_dc, bmp, 0, h, bgra.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
                SelectObject(mem_dc, prev);
                DeleteObject(bmp);
                DeleteDC(mem_dc);
                ReleaseDC(hwnd, win_dc);
                assert_eq!(rows as u32, h, "GetDIBits returned {rows} of {h} rows");
                for px in bgra.chunks_exact_mut(4) {
                    px.swap(0, 2);
                    px[3] = 255;
                }
                (w, h, bgra)
            }
        }

        fn write_png(path: &PathBuf, w: u32, h: u32, rgba: &[u8]) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            let file = File::create(path).unwrap();
            let mut enc = png::Encoder::new(BufWriter::new(file), w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(rgba).unwrap();
        }

        let shot = PathBuf::from(
            std::env::var_os("D2R_STAR_DIALOG_SHOT").expect("set D2R_STAR_DIALOG_SHOT=<png path>"),
        );
        let bg_path = std::env::var_os("D2R_STAR_DIALOG_BG_RGBA").map(PathBuf::from);
        let tid = Arc::new(AtomicU32::new(0));
        let worker_tid = Arc::clone(&tid);
        let dialog_thread = std::thread::spawn(move || {
            // SAFETY: Returns the current OS thread ID.
            worker_tid.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
            let mut asked = false;
            invite(
                || true,
                || {
                    asked = true;
                    win::ask()
                },
                |url| panic!("default No selection must never open {url}"),
            );
            assert!(asked);
        });

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut hwnd: HWND = 0;
        while Instant::now() < deadline {
            let id = tid.load(Ordering::Acquire);
            if id != 0 {
                // SAFETY: Enumerates top-level windows of the dialog worker thread.
                unsafe { EnumThreadWindows(id, find_visible, (&mut hwnd as *mut HWND) as LPARAM) };
                if hwnd != 0 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_ne!(hwnd, 0, "MessageBoxW dialog did not appear within 10 s");
        // Allow initial Win32 paint and focus setup to complete.
        std::thread::sleep(Duration::from_millis(150));

        // SAFETY: Querying live dialog controls and default button ID.
        let def_id = unsafe { SendMessageW(hwnd, DM_GETDEFID, 0, 0) } as u32 & 0xFFFF;
        let yes_btn = unsafe { GetDlgItem(hwnd, IDYES) };
        let no_btn = unsafe { GetDlgItem(hwnd, IDNO) };
        let mut texts: Vec<String> = Vec::new();
        unsafe { EnumChildWindows(hwnd, collect_child_text, (&mut texts as *mut Vec<String>) as LPARAM) };

        let (dw, dh, dialog_rgba) = capture_rgba(hwnd);

        // Press Enter on the default button so Windows itself exercises the default No path.
        // SAFETY: Posting key press to the live default button, then fallback WM_CLOSE if needed.
        unsafe {
            PostMessageW(no_btn, WM_KEYDOWN, VK_RETURN, 0);
            PostMessageW(no_btn, WM_KEYUP, VK_RETURN, 0);
        }
        let close_deadline = Instant::now() + Duration::from_secs(3);
        while !dialog_thread.is_finished() && Instant::now() < close_deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if !dialog_thread.is_finished() {
            // SAFETY: Fallback dismiss if desktop focus prevented Enter delivery.
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
        dialog_thread.join().expect("dialog thread panicked or opened URL");

        assert_eq!(def_id, IDNO as u32, "default button must be IDNO ({IDNO}), got {def_id}");
        assert_ne!(yes_btn, 0, "Yes button missing");
        assert_ne!(no_btn, 0, "No button missing");
        assert!(
            texts.iter().any(|t| t.contains("open GitHub to give d2r-client a star")),
            "unexpected dialog texts: {texts:?}",
        );

        let (cw, ch) = (1920u32, 1080u32);
        let mut canvas = if let Some(path) = bg_path {
            let bytes = std::fs::read(&path).expect("read background RGBA");
            assert_eq!(bytes.len(), (cw * ch * 4) as usize, "background must be 1920x1080 RGBA8");
            bytes
        } else {
            let mut buf = vec![0u8; (cw * ch * 4) as usize];
            for px in buf.chunks_exact_mut(4) {
                px.copy_from_slice(&[18, 18, 22, 255]);
            }
            buf
        };
        let ox = (cw.saturating_sub(dw)) / 2;
        let oy = (ch.saturating_sub(dh)) / 2;
        for y in 0..dh.min(ch) {
            let dy = (oy + y) as usize;
            let sx = (y * dw * 4) as usize;
            let dx = (dy * cw as usize + ox as usize) * 4;
            let copy_w = dw.min(cw - ox) as usize * 4;
            canvas[dx..dx + copy_w].copy_from_slice(&dialog_rgba[sx..sx + copy_w]);
        }
        write_png(&shot, cw, ch, &canvas);
        if let Some(stem) = shot.file_stem().and_then(|s| s.to_str()) {
            let raw_path = shot.with_file_name(format!("{stem}-dialog.png"));
            write_png(&raw_path, dw, dh, &dialog_rgba);
        }
        eprintln!("star-dialog verified def_id={def_id} (IDNO={IDNO}) size={dw}x{dh} shot={}", shot.display());
    }
}
