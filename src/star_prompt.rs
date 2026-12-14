//! Optional GitHub invitation after an interactive game has finished.
//! The realm window and direct graphical play own game completion and exclude unattended sessions.

#[cfg(any(windows, test))]
mod state;

#[cfg(any(windows, test))]
const REPOSITORY: &str = "https://github.com/5andr0/d2r-client";

#[cfg(any(windows, test))]
const PROMPT_TITLE: &str = "d2r-client";

#[cfg(any(windows, test))]
const PROMPT_TEXT: &str =
    "If you enjoyed the game, would you like to open GitHub to give d2r-client a star?\n\n\
     You can add a star on the project page.";

pub(crate) const UNATTENDED_ENVS: &[&str] = &[
    "D2R_STOP_FILE",
    "D2R_CLIENT_EXIT_AFTER_WORLD_S",
    "D2R_CLIENT_FRAME_DUMP_DIR",
    "D2R_HAND",
    "D2R_REALM_LOOP",
    "D2R_TCPIP_AUTO",
    "D2R_NATIVE_LIFECYCLE",
    "D2R_CLIENT_PROFILE",
];

pub(crate) fn allowed_by_env(test_drivers: bool, set: impl Fn(&str) -> bool) -> bool {
    !test_drivers && !UNATTENDED_ENVS.iter().copied().any(set)
}

/// Called on the UI thread after the game workers have drained and no owner window remains.
pub(crate) fn after_game() {
    after_game_on(0);
}

/// Called on the UI thread after the game workers have drained, optionally owned by `owner`.
pub(crate) fn after_game_on(owner: isize) {
    #[cfg(all(windows, not(test)))]
    invite(state::claim, || win::ask(owner), win::open);
    #[cfg(not(all(windows, not(test))))]
    let _ = owner;
}

#[cfg(any(windows, test))]
fn invite(claim: impl FnOnce() -> bool, ask: impl FnOnce() -> bool, open: impl FnOnce(&'static str)) {
    // Record the invitation before showing it. Declining or a failed launch is final.
    if claim() && ask() {
        open(REPOSITORY);
    }
}

#[cfg(windows)]
mod win {
    use super::{PROMPT_TEXT, PROMPT_TITLE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_SETFOREGROUND, MB_TASKMODAL, MB_YESNO, MessageBoxW,
    };

    pub(super) fn dialog_flags(owner: isize) -> u32 {
        let modality = if owner == 0 { MB_TASKMODAL } else { 0 };
        MB_YESNO | MB_DEFBUTTON2 | MB_SETFOREGROUND | modality
    }

    pub(super) fn answered_yes(answer: i32) -> bool {
        answer == IDYES
    }

    pub(super) fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    #[cfg_attr(all(test, not(feature = "world")), allow(dead_code))]
    pub(super) fn ask(owner: isize) -> bool {
        let title = wide(PROMPT_TITLE);
        let text = wide(PROMPT_TEXT);
        // SAFETY: Both strings are terminated and live through this synchronous call.
        let answer = unsafe {
            MessageBoxW(owner, text.as_ptr(), title.as_ptr(), dialog_flags(owner))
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

        let unowned = win::dialog_flags(0);
        assert_ne!(unowned & MB_YESNO, 0);
        assert_eq!(unowned & MB_DEFMASK, MB_DEFBUTTON2);
        assert_ne!(unowned & MB_TASKMODAL, 0);
        assert_ne!(unowned & MB_SETFOREGROUND, 0);

        let owned = win::dialog_flags(0x1234);
        assert_ne!(owned & MB_YESNO, 0);
        assert_eq!(owned & MB_DEFMASK, MB_DEFBUTTON2);
        assert_eq!(owned & MB_TASKMODAL, 0);
        assert_ne!(owned & MB_SETFOREGROUND, 0);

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
                    win::ask(0)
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
