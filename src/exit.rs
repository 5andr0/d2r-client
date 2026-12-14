//! Timed stages of the client's exit, one stderr line each (`d2r-client exit: +MS ms STAGE`), counted
//! from the first stage (the end of the window's event loop). The launcher's session log carries them, so a slow
//! close shows which teardown step holds the process: the UI state, the world host, the window device, the session
//! thread (network, audio) or the process end after `main` (the last line printed before the launcher's
//! `Client exit`).
//!
//! [`raise_for_exit`] raises other process threads below THREAD_PRIORITY_NORMAL to normal just before
//! exit. Low-priority D3D12 and driver threads can otherwise delay shutdown on a busy host.
//! `D2R_EXIT_PRIORITY=0` preserves the existing priorities. Print one thread census line.

use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();

/// Prints one stage line; the first call starts the clock.
pub fn mark(stage: &str) {
    let start = *START.get_or_init(Instant::now);
    eprintln!("d2r-client exit: +{} ms {stage}", start.elapsed().as_millis());
}

/// Whether the exit has begun (the first [`mark`] ran).
pub fn begun() -> bool {
    START.get().is_some()
}

/// Marks its stage when dropped: declared before the values it follows, it prints after they are gone.
pub struct Stamp(pub &'static str);

impl Drop for Stamp {
    fn drop(&mut self) {
        if begun() {
            mark(self.0);
        }
    }
}

/// `D2R_EXIT_PRIORITY=0`: the thread priorities stay as they are at the exit (former behaviour).
pub fn raise_on(value: Option<&str>) -> bool {
    value.map_or(true, |v| v.trim() != "0")
}

#[cfg(windows)]
mod sys {
    use core::ffi::c_void;
    #[repr(C)]
    pub struct ThreadEntry32 {
        pub size: u32,
        pub usage: u32,
        pub thread_id: u32,
        pub owner_pid: u32,
        pub base_pri: i32,
        pub delta_pri: i32,
        pub flags: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        pub fn Thread32First(snap: *mut c_void, e: *mut ThreadEntry32) -> i32;
        pub fn Thread32Next(snap: *mut c_void, e: *mut ThreadEntry32) -> i32;
        pub fn OpenThread(access: u32, inherit: i32, tid: u32) -> *mut c_void;
        pub fn GetThreadDescription(h: *mut c_void, out: *mut *mut u16) -> i32;
        pub fn GetThreadPriority(h: *mut c_void) -> i32;
        pub fn SetThreadPriority(h: *mut c_void, priority: i32) -> i32;
        pub fn LocalFree(p: *mut c_void) -> *mut c_void;
        pub fn CloseHandle(h: *mut c_void) -> i32;
        pub fn GetCurrentProcessId() -> u32;
        pub fn GetCurrentThreadId() -> u32;
    }
}

/// Raises the other below-normal threads of this process to normal (unless `D2R_EXIT_PRIORITY=0`) and prints
/// one census line; returns the number raised. Touches no device, queue or loader lock (Toolhelp, OpenThread,
/// thread description and priority only); a thread that ended meanwhile is skipped.
#[cfg(windows)]
pub fn raise_for_exit() -> usize {
    use sys::*;
    const SNAPTHREAD: u32 = 4;
    const QUERY_LIMITED: u32 = 0x0800;
    const SET_LIMITED: u32 = 0x0400;
    const NORMAL: i32 = 0;
    const ERROR_RETURN: i32 = 0x7FFF_FFFF; // THREAD_PRIORITY_ERROR_RETURN
    let on = raise_on(std::env::var("D2R_EXIT_PRIORITY").ok().as_deref());
    let (mut total, mut raised) = (0usize, 0usize);
    let (mut d3d, mut low) = (Vec::new(), Vec::new());
    // SAFETY: Toolhelp and thread queries / SetThreadPriority on threads of this process only; every handle is closed
    // and every description freed.
    unsafe {
        let (pid, me) = (GetCurrentProcessId(), GetCurrentThreadId());
        let snap = CreateToolhelp32Snapshot(SNAPTHREAD, 0);
        if snap.is_null() || snap as isize == -1 {
            mark("process exit: thread census unavailable (Toolhelp snapshot failed)");
            return 0;
        }
        let mut e = ThreadEntry32 { size: std::mem::size_of::<ThreadEntry32>() as u32, usage: 0, thread_id: 0, owner_pid: 0, base_pri: 0, delta_pri: 0, flags: 0 };
        let mut ok = Thread32First(snap, &mut e);
        while ok != 0 {
            if e.owner_pid == pid && e.thread_id != me {
                total += 1;
                let h = OpenThread(QUERY_LIMITED | SET_LIMITED, 0, e.thread_id);
                if !h.is_null() {
                    let mut name = String::new();
                    let mut p: *mut u16 = std::ptr::null_mut();
                    if GetThreadDescription(h, &mut p) >= 0 && !p.is_null() {
                        let mut n = 0;
                        while *p.add(n) != 0 {
                            n += 1;
                        }
                        name = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                        LocalFree(p.cast());
                    }
                    let pri = GetThreadPriority(h);
                    if name.starts_with("D3D ") {
                        d3d.push(format!("{name} pri {pri}"));
                    }
                    if pri != ERROR_RETURN && pri < NORMAL {
                        low.push(format!("{} {pri}", if name.is_empty() { format!("tid {}", e.thread_id) } else { name }));
                        if on && SetThreadPriority(h, NORMAL) != 0 {
                            raised += 1;
                        }
                    }
                    CloseHandle(h);
                }
            }
            ok = Thread32Next(snap, &mut e);
        }
        CloseHandle(snap);
    }
    mark(&format!(
        "process exit: {total} other threads, D3D runtime {} [{}]; below normal {} [{}]; {}",
        d3d.len(),
        d3d.join(", "),
        low.len(),
        low.join(", "),
        if on { format!("{raised} raised to normal (D2R_EXIT_PRIORITY=0 off)") } else { "priorities left (D2R_EXIT_PRIORITY=0)".to_owned() }
    ));
    raised
}

#[cfg(not(windows))]
pub fn raise_for_exit() -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exit raise is on unless D2R_EXIT_PRIORITY is 0, as in map-viewer.
    #[test]
    fn exit_priority_switch() {
        assert!(raise_on(None));
        assert!(raise_on(Some("1")));
        assert!(raise_on(Some("")));
        assert!(!raise_on(Some("0")));
        assert!(!raise_on(Some(" 0 ")));
    }

    /// The census runs on this test process (no device): it raises the one thread put below normal here.
    #[cfg(windows)]
    #[test]
    fn exit_raise_lifts_a_below_normal_thread() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut core::ffi::c_void;
            fn SetThreadPriority(h: *mut core::ffi::c_void, priority: i32) -> i32;
            fn GetThreadPriority(h: *mut core::ffi::c_void) -> i32;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            // SAFETY: the pseudo handle of this thread.
            unsafe { SetThreadPriority(GetCurrentThread(), -15) };
            tx.send(()).unwrap();
            done_rx.recv().unwrap();
            // SAFETY: the pseudo handle of this thread.
            unsafe { GetThreadPriority(GetCurrentThread()) }
        });
        rx.recv().unwrap();
        assert!(raise_for_exit() >= 1);
        done_tx.send(()).unwrap();
        assert_eq!(t.join().unwrap(), 0);
    }
}
