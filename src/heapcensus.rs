//! mem-footprint 1212: live Rust heap by size class and by call stack (a diagnostic, off by default).
//!
//! `D2R_HEAPCENSUS=1` (read once, by the first allocation of the process, `allocator`) makes the process allocator
//! report every allocation and free here:
//! - exact live bytes and blocks per size class (all allocations);
//! - a sampled set of live allocations with their call stacks. An allocation of at least the sampling interval is always
//!   recorded with its own size; a smaller one is recorded when the thread's byte budget runs out (one per interval of
//!   allocated bytes) and stands for one interval of bytes. The sum of the weights of the live records estimates the
//!   live bytes of each stack; the error shrinks with the bytes a stack holds. `D2R_HEAPCENSUS=<n>` with n > 1
//!   sets the interval to n KiB (default 64 KiB).
//!
//! [`snapshot`] aggregates the live records by stack; the caller writes them with module bases so the addresses resolve
//! afterwards from the symbol files. The tracker's own maps allocate through the same allocator while a thread-local
//! flag is set: those blocks are counted in the size classes but never sampled, so the tracker never re-enters itself.
//! Counting only; with the switch unset the allocator never calls in here.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering::Relaxed};

/// Upper bounds (inclusive) of the size classes; the last class takes the rest.
pub const CLASS_BOUNDS: [usize; 8] = [64, 256, 1 << 10, 4 << 10, 64 << 10, 1 << 20, 16 << 20, usize::MAX];
pub const CLASS_NAMES: [&str; 8] = ["<=64", "<=256", "<=1K", "<=4K", "<=64K", "<=1M", "<=16M", ">16M"];
const FRAMES: usize = 48;
const SHARDS: usize = 64;

static INTERVAL: AtomicUsize = AtomicUsize::new(64 << 10);
static LIVE_BYTES: [AtomicI64; 8] = [const { AtomicI64::new(0) }; 8];
static LIVE_COUNT: [AtomicI64; 8] = [const { AtomicI64::new(0) }; 8];
static PEAK: AtomicI64 = AtomicI64::new(0);
static TOTAL: AtomicI64 = AtomicI64::new(0);

thread_local! {
    /// Set while this thread runs tracker code: its own allocations are not sampled.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// Bytes left until this thread's next sampled small allocation.
    static BUDGET: Cell<isize> = const { Cell::new(0) };
}

/// Multiplicative hash of a pointer or stack id (the keys are addresses: no attacker-chosen input).
#[derive(Default)]
struct KeyHash(u64);
impl Hasher for KeyHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    fn write_usize(&mut self, v: usize) {
        self.0 = (self.0 ^ v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29);
    }
}
type Fast = BuildHasherDefault<KeyHash>;

#[derive(Clone, Copy)]
struct Rec {
    size: usize,
    weight: usize,
    stack: u32,
}

static RECORDS: [Mutex<Option<HashMap<usize, Rec, Fast>>>; SHARDS] = [const { Mutex::new(None) }; SHARDS];
/// Interned stacks: frames -> id, and id -> frames.
static STACKS: Mutex<Option<(HashMap<Box<[usize]>, u32>, Vec<Box<[usize]>>)>> = Mutex::new(None);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn RtlCaptureStackBackTrace(skip: u32, count: u32, frames: *mut *mut c_void, hash: *mut u32) -> u16;
}

/// The interval for the switch's value (`1`: the default 64 KiB; n > 1: n KiB).
pub fn interval_for(value_kib: usize) -> usize {
    if value_kib > 1 { value_kib << 10 } else { 64 << 10 }
}

pub fn set_interval(bytes: usize) {
    INTERVAL.store(bytes.max(256), Relaxed);
}

pub fn class_of(size: usize) -> usize {
    CLASS_BOUNDS.iter().position(|&b| size <= b).unwrap_or(7)
}

fn shard(p: usize) -> usize {
    (p >> 4 ^ p >> 12) % SHARDS
}

/// Runs `f` with this thread's tracker flag set; `None` when the flag was already set (re-entry) or the thread's
/// locals are gone.
fn guarded<R>(f: impl FnOnce() -> R) -> Option<R> {
    let entered = BUSY.try_with(|b| !b.replace(true)).unwrap_or(false);
    if !entered {
        return None;
    }
    let r = f();
    let _ = BUSY.try_with(|b| b.set(false));
    Some(r)
}

/// The sampling weight of a new block, or `None` when it is not sampled.
fn weight(size: usize) -> Option<usize> {
    let interval = INTERVAL.load(Relaxed);
    if size >= interval {
        return Some(size);
    }
    BUDGET
        .try_with(|b| {
            let left = b.get() - size as isize;
            if left <= 0 {
                // A fresh thread starts at 0: its first allocation is sampled, then one per interval.
                b.set(left + interval as isize);
                Some(interval)
            } else {
                b.set(left);
                None
            }
        })
        .ok()
        .flatten()
}

fn intern(frames: &[usize]) -> u32 {
    let mut g = STACKS.lock().unwrap_or_else(|e| e.into_inner());
    let (map, list) = g.get_or_insert_with(Default::default);
    if let Some(&id) = map.get(frames) {
        return id;
    }
    let id = list.len() as u32;
    let b: Box<[usize]> = frames.into();
    list.push(b.clone());
    map.insert(b, id);
    id
}

/// A new block `p` of `size` bytes (called by the allocator after a successful allocation).
#[inline]
pub fn on_alloc(p: *mut u8, size: usize) {
    if p.is_null() {
        return;
    }
    let c = class_of(size);
    LIVE_BYTES[c].fetch_add(size as i64, Relaxed);
    LIVE_COUNT[c].fetch_add(1, Relaxed);
    let total = TOTAL.fetch_add(size as i64, Relaxed) + size as i64;
    if total > PEAK.load(Relaxed) {
        PEAK.fetch_max(total, Relaxed);
    }
    if BUSY.try_with(|b| b.get()).unwrap_or(true) {
        return;
    }
    let Some(w) = weight(size) else { return };
    guarded(|| {
        let mut frames = [std::ptr::null_mut::<c_void>(); FRAMES];
        // SAFETY: a buffer of FRAMES pointers; the call writes at most `count` of them.
        let n = unsafe { RtlCaptureStackBackTrace(2, FRAMES as u32, frames.as_mut_ptr(), std::ptr::null_mut()) } as usize;
        let words: Vec<usize> = frames[..n].iter().map(|f| *f as usize).collect();
        let stack = intern(&words);
        let mut g = RECORDS[shard(p as usize)].lock().unwrap_or_else(|e| e.into_inner());
        g.get_or_insert_with(Default::default).insert(p as usize, Rec { size, weight: w, stack });
    });
}

/// Block `p` of `size` bytes is about to be freed (called by the allocator before the free).
#[inline]
pub fn on_free(p: *mut u8, size: usize) {
    let c = class_of(size);
    LIVE_BYTES[c].fetch_sub(size as i64, Relaxed);
    LIVE_COUNT[c].fetch_sub(1, Relaxed);
    TOTAL.fetch_sub(size as i64, Relaxed);
    guarded(|| {
        let mut g = RECORDS[shard(p as usize)].lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = g.as_mut() {
            m.remove(&(p as usize));
        }
    });
}

/// Live bytes and blocks of one stack.
#[derive(Clone, Debug, Default)]
pub struct StackLive {
    pub frames: Vec<usize>,
    /// Estimated live bytes (sum of the weights).
    pub estimate: u64,
    /// Sampled live blocks.
    pub samples: u64,
    /// Exact bytes of the sampled blocks.
    pub sampled_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub interval: usize,
    pub live_bytes: [i64; 8],
    pub live_count: [i64; 8],
    pub total: i64,
    pub peak: i64,
    /// By estimated bytes, largest first.
    pub stacks: Vec<StackLive>,
}

/// The live heap now. Allocations of other threads continue meanwhile; each shard is read under its lock.
pub fn snapshot() -> Snapshot {
    let mut s = Snapshot { interval: INTERVAL.load(Relaxed), total: TOTAL.load(Relaxed), peak: PEAK.load(Relaxed), ..Default::default() };
    for c in 0..8 {
        s.live_bytes[c] = LIVE_BYTES[c].load(Relaxed);
        s.live_count[c] = LIVE_COUNT[c].load(Relaxed);
    }
    let body = || {
        let mut by: HashMap<u32, (u64, u64, u64)> = HashMap::new();
        for sh in &RECORDS {
            let g = sh.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(m) = g.as_ref() {
                for r in m.values() {
                    let e = by.entry(r.stack).or_default();
                    e.0 += r.weight as u64;
                    e.1 += 1;
                    e.2 += r.size as u64;
                }
            }
        }
        let g = STACKS.lock().unwrap_or_else(|e| e.into_inner());
        let list = g.as_ref().map(|x| &x.1);
        let mut out: Vec<StackLive> = by
            .into_iter()
            .map(|(id, (w, n, b))| StackLive { frames: list.and_then(|l| l.get(id as usize)).map_or(Vec::new(), |f| f.to_vec()), estimate: w, samples: n, sampled_bytes: b })
            .collect();
        out.sort_by(|a, b| b.estimate.cmp(&a.estimate));
        out
    };
    // On a thread already inside the tracker (never: callers are not allocator hooks) the stacks stay empty.
    s.stacks = guarded(body).unwrap_or_default();
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_and_interval() {
        assert_eq!(class_of(1), 0);
        assert_eq!(class_of(64), 0);
        assert_eq!(class_of(65), 1);
        assert_eq!(class_of(4096), 3);
        assert_eq!(class_of(64 << 10), 4);
        assert_eq!(class_of((16 << 20) + 1), 7);
        assert_eq!(interval_for(1), 64 << 10);
        assert_eq!(interval_for(0), 64 << 10);
        assert_eq!(interval_for(16), 16 << 10);
    }

    /// Driving the hooks by hand (the test binary's allocator may not have the census on): a large block is recorded
    /// with its size, small blocks are sampled once per interval, and a freed block leaves the census.
    #[test]
    fn records_large_and_sampled_small_blocks() {
        set_interval(64 << 10);
        // Distinct fake addresses that no real allocation uses (the hooks only key on them).
        let big = 0x7000_0000_0010usize as *mut u8;
        on_alloc(big, 1 << 20);
        let before = snapshot();
        let mine = |s: &Snapshot| s.stacks.iter().filter(|x| x.sampled_bytes >= 1 << 20).map(|x| x.estimate).sum::<u64>();
        assert!(mine(&before) >= 1 << 20, "large block recorded");
        // 4096 small blocks of 64 bytes = 256 KiB: 4 (or 5, with the thread's first sample) samples of 64 KiB each.
        let base = 0x7100_0000_0000usize;
        let n0: u64 = before.stacks.iter().map(|x| x.samples).sum();
        for i in 0..4096 {
            on_alloc((base + i * 64) as *mut u8, 64);
        }
        let mid = snapshot();
        let n1: u64 = mid.stacks.iter().map(|x| x.samples).sum();
        assert!((4..=5).contains(&(n1 - n0)), "sampled {} small blocks", n1 - n0);
        for i in 0..4096 {
            on_free((base + i * 64) as *mut u8, 64);
        }
        on_free(big, 1 << 20);
        let after = snapshot();
        let n2: u64 = after.stacks.iter().map(|x| x.samples).sum();
        assert_eq!(n2, n0 - 1, "all freed blocks left the census");
        assert_eq!(mine(&after), mine(&before) - (1 << 20));
    }
}
