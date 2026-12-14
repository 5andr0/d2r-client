//! In-process stack sampler for `join-bench --profile` (Windows x64, no administrator rights).
//!
//! One thread wakes `hz` times a second. For every other thread of the process it reads the thread's cycle counter;
//! a thread that ran since the last sweep is suspended, its stack is walked from the unwind tables and it is resumed.
//! A thread that did not run is walked once (the place it waits at) and then skipped until it runs again, so the
//! file shows both where the CPU time goes and where each thread waits. Nothing is allocated while a thread is
//! suspended (the sample buffer is reserved up front).
//!
//! File format, one record per line:
//!
//!     T <tid> <thread name>
//!     M <module base, hex> <module path>
//!     S <microseconds since start> <tid> <1 ran | 0 waiting> <address, hex>;<address, hex>;...   (leaf first)
//!
//! Addresses are resolved afterwards from the modules' symbol files (a return address is written minus one, so it
//! falls into the calling instruction).

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

type Handle = *mut c_void;

#[repr(C, align(16))]
struct Context([u8; 1232]);

const CONTEXT_FLAGS: usize = 0x30;
const CONTEXT_RSP: usize = 0x98;
const CONTEXT_RIP: usize = 0xF8;
/// CONTEXT_AMD64 | CONTEXT_CONTROL | CONTEXT_INTEGER
const CONTEXT_CONTROL_INTEGER: u32 = 0x0010_0003;
/// THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION
const THREAD_ACCESS: u32 = 0x0002 | 0x0008 | 0x0040;
const MAX_FRAMES: usize = 72;
/// A thread counts as running when it used more than this many cycles since the last sweep.
const RAN_CYCLES: u64 = 200_000;
/// 192 MiB of sample words.
const CAPACITY: usize = 24 << 20;

impl Context {
    fn word(&self, at: usize) -> u64 {
        u64::from_le_bytes(self.0[at..at + 8].try_into().unwrap())
    }
    fn set_word(&mut self, at: usize, v: u64) {
        self.0[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> Handle;
    fn GetCurrentThreadId() -> u32;
    fn GetThreadId(thread: Handle) -> u32;
    fn SuspendThread(thread: Handle) -> u32;
    fn ResumeThread(thread: Handle) -> u32;
    fn GetThreadContext(thread: Handle, context: *mut Context) -> i32;
    fn QueryThreadCycleTime(thread: Handle, cycles: *mut u64) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetThreadDescription(thread: Handle, description: *mut *mut u16) -> i32;
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
    fn RtlLookupFunctionEntry(pc: u64, image_base: *mut u64, history: *mut c_void) -> *mut c_void;
    fn RtlVirtualUnwind(handler_type: u32, image_base: u64, pc: u64, function: *mut c_void, context: *mut Context,
        handler_data: *mut *mut c_void, establisher: *mut u64, pointers: *mut c_void) -> *mut c_void;
    fn GetModuleFileNameW(module: Handle, name: *mut u16, size: u32) -> u32;
    fn RtlPcToFileHeader(pc: u64, base: *mut u64) -> *mut c_void;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtGetNextThread(process: Handle, thread: Handle, access: u32, attributes: u32, flags: u32, next: *mut Handle) -> i32;
}

struct Thread {
    handle: Handle,
    cycles: u64,
    waiting_recorded: bool,
    name: String,
    seen: u32,
    /// Set after a walk waited on this thread's kernel call: no walk before this time.
    skip_until: Option<Instant>,
}

struct Data {
    words: Vec<u64>,
    names: HashMap<u32, String>,
    dropped: u64,
    sweeps: u64,
    /// Walks that waited more than 10 ms on the thread's kernel call, and their total time.
    stalls: u64,
    stalled: Duration,
}

pub struct Sampler {
    stop: Arc<AtomicBool>,
    job: std::thread::JoinHandle<Data>,
}

fn description(handle: Handle) -> String {
    let mut p: *mut u16 = std::ptr::null_mut();
    // SAFETY: the handle is open with query access; the returned buffer is freed with LocalFree.
    unsafe {
        if GetThreadDescription(handle, &mut p) < 0 || p.is_null() {
            return String::new();
        }
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        LocalFree(p.cast());
        s
    }
}

fn enumerate(threads: &mut HashMap<u32, Thread>, names: &mut HashMap<u32, String>, me: u32, pass: u32) {
    // SAFETY: plain handle enumeration of this process; every returned handle is closed or kept in `threads`.
    unsafe {
        let process = GetCurrentProcess();
        let mut current: Handle = std::ptr::null_mut();
        loop {
            let mut next: Handle = std::ptr::null_mut();
            let status = NtGetNextThread(process, current, THREAD_ACCESS, 0, 0, &mut next);
            if !current.is_null() {
                let tid = GetThreadId(current);
                match threads.get_mut(&tid) {
                    Some(t) => {
                        t.seen = pass;
                        if t.name.is_empty() {
                            t.name = description(t.handle);
                        }
                        CloseHandle(current);
                    }
                    None if tid == me || tid == 0 => {
                        CloseHandle(current);
                    }
                    None => {
                        threads.insert(tid, Thread { handle: current, cycles: 0, waiting_recorded: false, name: description(current), seen: pass, skip_until: None });
                    }
                }
            }
            if status < 0 {
                break;
            }
            current = next;
        }
    }
    threads.retain(|tid, t| {
        if t.seen == pass {
            return true;
        }
        names.insert(*tid, std::mem::take(&mut t.name));
        // SAFETY: the handle was opened by `enumerate` and is not used again.
        unsafe { CloseHandle(t.handle) };
        false
    });
}

/// Walks the suspended thread's stack into `words` (which has room for `MAX_FRAMES` more entries).
///
/// # Safety
/// `thread` is suspended and `words` has spare capacity for `MAX_FRAMES` pushes.
unsafe fn walk(thread: Handle, words: &mut Vec<u64>) {
    let mut context = Context([0; 1232]);
    context.0[CONTEXT_FLAGS..CONTEXT_FLAGS + 4].copy_from_slice(&CONTEXT_CONTROL_INTEGER.to_le_bytes());
    // SAFETY: the caller's contract; the context buffer has the size and alignment of CONTEXT.
    unsafe {
        if GetThreadContext(thread, &mut context) == 0 {
            return;
        }
        for _ in 0..MAX_FRAMES {
            let rip = context.word(CONTEXT_RIP);
            if rip == 0 {
                break;
            }
            words.push(rip);
            let mut base = 0u64;
            let function = RtlLookupFunctionEntry(rip, &mut base, std::ptr::null_mut());
            if function.is_null() {
                // A leaf without unwind data: the return address is on top of the stack.
                let rsp = context.word(CONTEXT_RSP);
                if rsp < 0x1_0000 || rsp % 8 != 0 {
                    break;
                }
                context.set_word(CONTEXT_RIP, *(rsp as *const u64));
                context.set_word(CONTEXT_RSP, rsp + 8);
            } else {
                let (mut data, mut establisher) = (std::ptr::null_mut(), 0u64);
                RtlVirtualUnwind(0, base, rip, function, &mut context, &mut data, &mut establisher, std::ptr::null_mut());
            }
        }
    }
}

fn sample(stop: &AtomicBool, hz: u32, only: Option<u32>) -> Data {
    // SAFETY: no arguments.
    let me = unsafe { GetCurrentThreadId() };
    let mut threads: HashMap<u32, Thread> = HashMap::with_capacity(512);
    let mut names = HashMap::new();
    let mut words: Vec<u64> = Vec::with_capacity(CAPACITY);
    let (mut dropped, mut sweeps, mut pass) = (0u64, 0u64, 0u32);
    let (mut stalls, mut stalled) = (0u64, Duration::ZERO);
    let started = Instant::now();
    let period = Duration::from_micros(1_000_000 / u64::from(hz.max(1)));
    let mut next_enumeration = started;
    let mut due = started;
    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        if now >= next_enumeration {
            pass += 1;
            enumerate(&mut threads, &mut names, me, pass);
            next_enumeration = now + Duration::from_millis(50);
        }
        let t_us = started.elapsed().as_micros() as u64;
        sweeps += 1;
        for (tid, t) in threads.iter_mut() {
            if only.is_some_and(|o| o != *tid) {
                continue;
            }
            let mut cycles = 0u64;
            // SAFETY: an open thread handle with query access.
            if unsafe { QueryThreadCycleTime(t.handle, &mut cycles) } == 0 {
                continue;
            }
            // Being suspended and resumed costs the thread a few thousand cycles of its own.
            let ran = cycles.wrapping_sub(t.cycles) > RAN_CYCLES;
            t.cycles = cycles;
            if !ran && t.waiting_recorded {
                continue;
            }
            // A thread inside a long kernel call (a file open or read, a driver call) cannot hand out its context
            // until the call returns, and the sweep waits with it. Such a thread is left alone for a while (its
            // samples keep the running flag and have no stack). The driver's background threads sit in such reads
            // for seconds and are never walked.
            let skip = t.name.starts_with("D3D Background") || t.skip_until.is_some_and(|until| Instant::now() < until);
            // A waiting thread is recorded once, with the stack it waits in.
            t.waiting_recorded = !ran && !skip;
            if skip && !ran {
                continue;
            }
            if words.len() + MAX_FRAMES + 3 > words.capacity() {
                dropped += 1;
                continue;
            }
            let at = words.len();
            words.extend([t_us, u64::from(*tid) | (u64::from(ran) << 32), 0]);
            if !skip {
                let before = Instant::now();
                // SAFETY: the thread is suspended for the walk only; nothing here allocates or takes a lock of ours.
                unsafe {
                    if SuspendThread(t.handle) != u32::MAX {
                        walk(t.handle, &mut words);
                        ResumeThread(t.handle);
                    }
                }
                let took = before.elapsed();
                t.skip_until = (took > Duration::from_millis(10)).then(|| Instant::now() + (took * 8).min(Duration::from_secs(2)));
                if took > Duration::from_millis(10) {
                    stalls += 1;
                    stalled += took;
                }
            }
            words[at + 2] = (words.len() - at - 3) as u64;
        }
        due += period;
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        } else {
            due = now;
        }
    }
    for (tid, t) in threads.iter_mut() {
        if t.name.is_empty() {
            t.name = description(t.handle);
        }
        names.insert(*tid, std::mem::take(&mut t.name));
        // SAFETY: opened by `enumerate`, not used again.
        unsafe { CloseHandle(t.handle) };
    }
    Data { words, names, dropped, sweeps, stalls, stalled }
}

/// One thread's stack at a [`snapshot`]: its id, its name and the walked addresses (leaf first; return addresses
/// minus one, so each falls into its calling instruction).
pub(crate) struct ThreadStack {
    pub tid: u32,
    pub name: String,
    pub addresses: Vec<u64>,
}

/// The stack of every other thread of the process, each walked once while it is briefly suspended. The driver's
/// background threads (which can sit in long kernel calls) are listed without a stack.
pub(crate) fn snapshot() -> Vec<ThreadStack> {
    // SAFETY: no arguments.
    let me = unsafe { GetCurrentThreadId() };
    let mut threads: HashMap<u32, Thread> = HashMap::with_capacity(512);
    let mut names = HashMap::new();
    enumerate(&mut threads, &mut names, me, 1);
    let mut stacks = Vec::with_capacity(threads.len());
    for (tid, t) in threads.iter_mut() {
        let mut words: Vec<u64> = Vec::with_capacity(MAX_FRAMES);
        if !t.name.starts_with("D3D Background") {
            // SAFETY: the thread is suspended for the walk only; `words` has room for MAX_FRAMES entries.
            unsafe {
                if SuspendThread(t.handle) != u32::MAX {
                    walk(t.handle, &mut words);
                    ResumeThread(t.handle);
                }
            }
        }
        for (depth, address) in words.iter_mut().enumerate() {
            if depth > 0 {
                *address -= 1;
            }
        }
        stacks.push(ThreadStack { tid: *tid, name: std::mem::take(&mut t.name), addresses: words });
    }
    for (_, t) in threads.drain() {
        // SAFETY: opened by `enumerate`, not used again.
        unsafe { CloseHandle(t.handle) };
    }
    stacks.sort_by_key(|s| s.tid);
    stacks
}

/// The loaded module that holds `address`: (its base, its path).
pub(crate) fn module_of(address: u64) -> Option<(u64, String)> {
    let mut base = 0u64;
    // SAFETY: a lookup in the loaded module list.
    unsafe { RtlPcToFileHeader(address, &mut base) };
    (base != 0).then(|| (base, module(base)))
}

fn module(base: u64) -> String {
    let mut name = [0u16; 1024];
    // SAFETY: the base of a loaded module is its module handle.
    let n = unsafe { GetModuleFileNameW(base as Handle, name.as_mut_ptr(), 1024) } as usize;
    String::from_utf16_lossy(&name[..n])
}

impl Sampler {
    pub fn start(hz: u32) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        // `D2R_BENCH_PROFILE_MAIN_ONLY=1`: the starting (frame) thread only. A sweep over every thread waits with
        // any thread that sits in a long kernel call, and leaves holes of seconds in the frame thread's samples.
        // SAFETY: no arguments.
        let only = std::env::var("D2R_BENCH_PROFILE_MAIN_ONLY").is_ok_and(|v| v.trim() == "1").then(|| unsafe { GetCurrentThreadId() });
        let job = std::thread::Builder::new().name("joinbench sampler".into()).spawn(move || sample(&flag, hz, only)).expect("sampler thread");
        Self { stop, job }
    }

    /// Stops sampling, resolves the symbols and writes the profile. Returns a one-line summary.
    pub fn finish(self, path: &Path) -> Result<String, String> {
        self.stop.store(true, Ordering::Relaxed);
        let data = self.job.join().map_err(|_| "the sampler thread panicked")?;
        let mut out = std::io::BufWriter::new(std::fs::File::create(path).map_err(|e| e.to_string())?);
        let io = |r: std::io::Result<()>| r.map_err(|e| e.to_string());
        for (tid, name) in &data.names {
            io(writeln!(out, "T {tid} {name}"))?;
        }
        let mut modules = std::collections::BTreeSet::new();
        let (mut at, mut samples) = (0, 0u64);
        let mut line = String::new();
        while at + 3 <= data.words.len() {
            let (t_us, tag, n) = (data.words[at], data.words[at + 1], data.words[at + 2] as usize);
            line.clear();
            for (depth, &address) in data.words[at + 3..at + 3 + n].iter().enumerate() {
                // A return address belongs to the call before it.
                let lookup = if depth == 0 { address } else { address - 1 };
                let mut base = 0u64;
                // SAFETY: a lookup in the loaded module list.
                unsafe { RtlPcToFileHeader(lookup, &mut base) };
                if base != 0 && modules.insert(base) {
                    io(writeln!(out, "M {base:x} {}", module(base)))?;
                }
                if depth > 0 {
                    line.push(';');
                }
                use std::fmt::Write as _;
                let _ = write!(line, "{lookup:x}");
            }
            io(writeln!(out, "S {t_us} {} {} {line}", tag as u32, tag >> 32))?;
            samples += 1;
            at += 3 + n;
        }
        io(out.flush())?;
        Ok(format!("{samples} samples, {} sweeps, {} dropped, {} threads, {} modules, {} walks waited on a kernel call ({:.2} s)", data.sweeps, data.dropped, data.names.len(), modules.len(), data.stalls, data.stalled.as_secs_f64()))
    }
}
