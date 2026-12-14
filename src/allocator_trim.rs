//! Opt-in periodic allocator trim for the world client. Set `D2R_ALLOC_TRIM=2000` for the measured two-second period.
//! Unset, invalid and zero values leave it off. Only a positive integer in milliseconds enables it with rusty_alloc.
//! Trimming can reduce resident pages without releasing committed memory. The benefit varies at 4K.
//!
//! Like mimalloc v2, rusty_alloc puts an exiting thread's segments on the abandoned list. Other threads adopt
//! those segments on demand or during a forced collection (see the thread-exit tests in `allocator`). The loader
//! threads exit after a join, so empty segments may otherwise stay on the abandoned list.
//!
//! When enabled, this module starts one low-priority thread that sleeps for the period and runs one pass on a short-lived
//! helper thread: `collect(true)` adopts the abandoned segments, frees the empty ones and retires the empty pages,
//! and the arena chunks whose purge delay has passed are purged. When the helper ends, the segments that still hold
//! blocks are abandoned again with their free spans purged, so the next thread that needs a segment reuses them.
//! A long-lived helper would retain the segments it adopted without allocating from them.
//! The system heap never starts the helper.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const ENV: &str = "D2R_ALLOC_TRIM";
/// The shortest period accepted; a smaller value is raised to it.
pub const MIN_MS: u64 = 100;

static RUNS: AtomicUsize = AtomicUsize::new(0);
static ADOPTED: AtomicUsize = AtomicUsize::new(0);
static TOTAL_US: AtomicU64 = AtomicU64::new(0);
static MAX_US: AtomicU64 = AtomicU64::new(0);
static PURGED: AtomicUsize = AtomicUsize::new(0);
static REABANDONED: AtomicUsize = AtomicUsize::new(0);
static PERIOD: OnceLock<Option<Duration>> = OnceLock::new();

/// The trim period for a value of `D2R_ALLOC_TRIM`: `None` is off.
pub fn period_from(v: Option<&str>) -> Option<Duration> {
    let ms = v?.trim().parse::<u64>().ok()?;
    if ms == 0 {
        return None;
    }
    Some(Duration::from_millis(ms.max(MIN_MS)))
}

/// The period in effect, or `None` without an explicit period or with the system heap.
pub fn period() -> Option<Duration> {
    *PERIOD.get_or_init(|| {
        if !crate::allocator::is_rusty() {
            return None;
        }
        period_from(std::env::var(ENV).ok().as_deref())
    })
}

/// One trim pass on the calling thread. Returns the abandoned segments it took.
pub fn trim_once() -> usize {
    trim_once_with(false)
}

/// One forced trim pass on the calling thread, immediately purging retired arena chunks without
/// waiting for the purge delay. Returns the abandoned segments it took.
pub fn trim_once_force() -> usize {
    trim_once_with(true)
}

fn trim_once_with(force_purge: bool) -> usize {
    // Counted before the heap promotion: the promotion itself may adopt an abandoned segment when it needs one.
    let before = rusty_alloc::init::ABANDONED_COUNT.load(Ordering::Acquire);
    let t = Instant::now();
    // A thread starts without a heap of its own (rusty_alloc's light threads), and `collect` on such a thread adopts
    // nothing. A medium block always gives the calling thread its own heap (taken from rusty_alloc directly, so the
    // pass is the same under any global allocator, as in the lib tests).
    {
        use std::alloc::{GlobalAlloc, Layout};
        let layout = Layout::from_size_align(1 << 20, 16).expect("1 MiB layout");
        // SAFETY: non-zero size; the block is freed at once with its layout and never read.
        unsafe {
            let p = rusty_alloc_api::RustyAlloc.alloc(layout);
            if !p.is_null() {
                rusty_alloc_api::RustyAlloc.dealloc(std::hint::black_box(p), layout);
            }
        }
    }
    rusty_alloc::alloc::collect(true);
    let purged = rusty_alloc::arena::purge_due(force_purge);
    let us = t.elapsed().as_micros() as u64;
    let after = rusty_alloc::init::ABANDONED_COUNT.load(Ordering::Acquire);
    let taken = before.saturating_sub(after);
    RUNS.fetch_add(1, Ordering::Relaxed);
    ADOPTED.fetch_add(taken, Ordering::Relaxed);
    PURGED.fetch_add(purged, Ordering::Relaxed);
    TOTAL_US.fetch_add(us, Ordering::Relaxed);
    MAX_US.fetch_max(us, Ordering::Relaxed);
    taken
}

/// Reclaim retired pages and cross-thread frees on the calling thread when `rusty_alloc` is active.
pub fn collect_current_thread() {
    if crate::allocator::is_rusty() {
        rusty_alloc::alloc::collect(true);
    }
}

/// Run one forced abandoned-segment adoption and arena purge pass on a short-lived helper thread
/// so segments that still hold live blocks are immediately re-abandoned cleanly.
pub fn trim_on_helper_force() {
    if !crate::allocator::is_rusty() {
        return;
    }
    match std::thread::Builder::new().name("alloc-trim-once".into()).spawn(trim_once_force) {
        Ok(h) => {
            let _ = h.join();
            REABANDONED.store(rusty_alloc::init::ABANDONED_COUNT.load(Ordering::Acquire), Ordering::Relaxed);
        }
        Err(_) => {
            trim_once_force();
        }
    }
}

/// Starts the trim thread once, when the period is set. Call it from `main` after the allocator is chosen.
pub fn start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    let Some(period) = period() else { return };
    STARTED.get_or_init(|| {
        let spawned = std::thread::Builder::new().name("alloc-trim".into()).spawn(move || {
            lower_priority();
            loop {
                std::thread::sleep(period);
                // The pass runs on a helper that ends with it (see the module note).
                let pass = std::thread::Builder::new().name("alloc-trim pass".into()).spawn(trim_once);
                match pass {
                    Ok(h) => {
                        let _ = h.join();
                        REABANDONED.store(rusty_alloc::init::ABANDONED_COUNT.load(Ordering::Acquire), Ordering::Relaxed);
                    }
                    Err(_) => {
                        trim_once();
                    }
                }
            }
        });
        if let Err(e) = spawned {
            eprintln!("alloc-trim: thread not started: {e}");
        }
    });
}

#[cfg(windows)]
fn lower_priority() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    }
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    // SAFETY: documented Win32 call on the current thread's pseudo handle.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}
#[cfg(not(windows))]
fn lower_priority() {}

/// One census line: switch, passes, segments adopted, arena chunks purged, time per pass, abandoned segments now.
pub fn census() -> String {
    let runs = RUNS.load(Ordering::Relaxed);
    let total = TOTAL_US.load(Ordering::Relaxed);
    let state = match period() {
        Some(p) => format!("every {} ms", p.as_millis()),
        None if crate::allocator::is_rusty() => "off".to_string(),
        None => "off (system heap)".to_string(),
    };
    format!(
        "alloc trim {state}: {runs} passes, {} abandoned segments adopted, {} arena chunks purged, {:.2} ms per pass (max {:.2}); {} abandoned after the last pass, {} now",
        ADOPTED.load(Ordering::Relaxed),
        PURGED.load(Ordering::Relaxed),
        if runs == 0 { 0.0 } else { total as f64 / runs as f64 / 1000.0 },
        MAX_US.load(Ordering::Relaxed) as f64 / 1000.0,
        REABANDONED.load(Ordering::Relaxed),
        rusty_alloc::init::ABANDONED_COUNT.load(Ordering::Acquire),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_values() {
        assert_eq!(period_from(None), None);
        for value in ["", "  ", "0", " 00 ", "off", "x", "-1", "2000ms", "18446744073709551616"] {
            assert_eq!(period_from(Some(value)), None, "{value:?}");
        }
        assert_eq!(period_from(Some("2000")), Some(Duration::from_secs(2)));
        assert_eq!(period_from(Some(" 500 ")), Some(Duration::from_millis(500)));
        assert_eq!(period_from(Some("5")), Some(Duration::from_millis(MIN_MS)));
    }

    /// Runs `body` in a test process of its own (this test binary, this one test), so no other test's collect
    /// adopts the segments first. Same pattern as `allocator`'s tests.
    fn isolated(name: &str, body: impl FnOnce()) {
        const MARKER: &str = "D2R_ALLOCTRIM_ISOLATED";
        if std::env::var_os(MARKER).is_some() {
            return body();
        }
        let path = format!("{}::{name}", module_path!().split_once("::").map_or("", |(_, rest)| rest));
        let out = std::process::Command::new(std::env::current_exe().expect("current_exe"))
            .env(MARKER, "1")
            .args(["--exact", &path, "--test-threads=1", "--nocapture"])
            .stdin(std::process::Stdio::null())
            .output()
            .expect("start the isolated test process");
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        eprint!("{stdout}{stderr}");
        assert!(out.status.success() && stdout.contains("test result: ok. 1 passed"), "isolated run of {path} failed ({})", out.status);
    }

    /// Segments abandoned by ended threads are taken by one trim pass, run as in the product on a helper thread that
    /// ends with it, and the blocks the ended threads left alive stay intact and freeable. The lib test binary runs
    /// on the system heap, so the threads allocate through rusty_alloc directly.
    #[test]
    fn trim_adopts_abandoned_segments() {
        isolated("trim_adopts_abandoned_segments", adopts_abandoned_segments);
    }

    fn adopts_abandoned_segments() {
        use rusty_alloc_api::RustyAlloc;
        use std::alloc::{GlobalAlloc, Layout};
        let small = Layout::from_size_align(4096, 16).unwrap();
        let keep = Layout::from_size_align(1000, 16).unwrap();
        // All threads hold their segments at once and end together, so no thread adopts another's segment first.
        let gate = std::sync::Arc::new(std::sync::Barrier::new(8));
        let workers: Vec<_> = (0..8u8)
            .map(|i| {
                let gate = gate.clone();
                std::thread::spawn(move || {
                    // SAFETY: non-zero sizes; every block is written within its size and freed once with its layout.
                    unsafe {
                        let junk: Vec<usize> = (0..256).map(|_| RustyAlloc.alloc(small) as usize).collect();
                        assert!(junk.iter().all(|&p| p != 0));
                        let k = RustyAlloc.alloc(keep);
                        assert!(!k.is_null());
                        k.write_bytes(i, 1000);
                        for p in junk {
                            RustyAlloc.dealloc(p as *mut u8, small);
                        }
                        gate.wait();
                        k as usize
                    }
                })
            })
            .collect();
        let kept: Vec<usize> = workers.into_iter().map(|h| h.join().unwrap()).collect();
        let before = rusty_alloc::init::ABANDONED_COUNT.load(Ordering::Acquire);
        let taken = std::thread::spawn(trim_once).join().unwrap();
        let after = rusty_alloc::init::ABANDONED_COUNT.load(Ordering::Acquire);
        println!("abandoned before {before}, taken {taken}, abandoned again after the helper ended {after}");
        assert!(before > 0, "the ended threads left segments with a live block");
        assert!(taken > 0, "the trim pass adopted abandoned segments");
        for (i, &p) in kept.iter().enumerate() {
            // SAFETY: a live block of 1000 bytes from rusty_alloc, read within it and freed once with its layout.
            unsafe {
                assert!(std::slice::from_raw_parts(p as *const u8, 1000).iter().all(|&b| b == i as u8), "block {i} intact");
                RustyAlloc.dealloc(p as *mut u8, keep);
            }
        }
        trim_once_force();
        assert!(census().contains("passes"));
    }
}
