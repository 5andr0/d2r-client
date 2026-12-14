//! Aggregate dedicated occupancy, across applications, on the rendering adapter.
//! PDH sampling stays on its own reader. Dropping the menu disconnects the timeout wait.
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

type Reading = (Instant, u64, u64);
pub(super) struct Monitor {
    last: Arc<Mutex<Option<Reading>>>,
    _stop: mpsc::Sender<()>,
}
impl Monitor {
    pub(super) fn start(vendor: u32, device: u32) -> Option<Self> {
        let (stop, done) = mpsc::channel();
        let last = Arc::new(Mutex::new(None));
        let output = Arc::clone(&last);
        std::thread::Builder::new()
            .name("bestiary-video-memory".into())
            .spawn(move || {
                let Some((high, low, capacity)) =
                    d2r_render::vram_tracking::dedicated_adapter(vendor, device)
                else {
                    return;
                };
                if capacity == 0 {
                    return;
                }
                let mut counter = None;
                loop {
                    let usage = counter
                        .get_or_insert_with(|| Counter::open(high, low))
                        .as_mut()
                        .and_then(Counter::read);
                    if usage.is_none() {
                        counter = None;
                    }
                    if let Ok(mut o) = output.lock() {
                        *o = usage.map(|bytes| (Instant::now(), capacity, bytes));
                    }
                    if !matches!(
                        done.recv_timeout(Duration::from_secs(1)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { last, _stop: stop })
    }
    pub(super) fn sample(&mut self) -> Option<(u64, u64)> {
        let (when, size, used) = (*self.last.try_lock().ok()?)?;
        (when.elapsed() < Duration::from_secs(3)).then_some((size, used))
    }
}

#[cfg(windows)]
struct Counter {
    query: usize,
    counter: usize,
}
#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct Raw {
    status: u32,
    filetime: [u32; 2],
    first: i64,
    second: i64,
    multiple: u32,
}
#[cfg(windows)]
#[link(name = "pdh")]
unsafe extern "system" {
    fn PdhOpenQueryW(source: *const u16, user: usize, query: *mut usize) -> i32;
    fn PdhAddEnglishCounterW(
        query: usize,
        path: *const u16,
        user: usize,
        counter: *mut usize,
    ) -> i32;
    fn PdhCollectQueryData(query: usize) -> i32;
    fn PdhGetRawCounterValue(counter: usize, typ: *mut u32, value: *mut Raw) -> i32;
    fn PdhCloseQuery(query: usize) -> i32;
}
#[cfg(windows)]
impl Counter {
    fn open(high: u32, low: u32) -> Option<Self> {
        let path: Vec<_> =
            format!(r"\GPU Adapter Memory(luid_0x{high:08x}_0x{low:08x}_phys_0)\Dedicated Usage")
                .encode_utf16()
                .chain([0])
                .collect();
        let mut value = Self {
            query: 0,
            counter: 0,
        };
        // SAFETY: output handles point into this owned instance, and the UTF-16 path is terminated.
        unsafe {
            if PdhOpenQueryW(std::ptr::null(), 0, &mut value.query) != 0 {
                return None;
            }
            if PdhAddEnglishCounterW(value.query, path.as_ptr(), 0, &mut value.counter) != 0 {
                return None;
            }
        }
        Some(value)
    }
    fn read(&mut self) -> Option<u64> {
        let mut value = Raw::default();
        // SAFETY: both handles are from one live query. Raw has the pdh.h PDH_RAW_COUNTER layout.
        unsafe {
            if PdhCollectQueryData(self.query) != 0
                || PdhGetRawCounterValue(self.counter, std::ptr::null_mut(), &mut value) != 0
                || value.status > 1
            {
                return None;
            }
        }
        u64::try_from(value.first).ok()
    }
}
#[cfg(windows)]
impl Drop for Counter {
    fn drop(&mut self) {
        if self.query != 0 {
            // SAFETY: this query owns its counter and is closed exactly once.
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}
#[cfg(not(windows))]
struct Counter;
#[cfg(not(windows))]
impl Counter {
    fn open(_: u32, _: u32) -> Option<Self> {
        None
    }
    fn read(&mut self) -> Option<u64> {
        None
    }
}
