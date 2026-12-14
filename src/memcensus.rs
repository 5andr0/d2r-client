//! mem-footprint 1212: memory census of the running client at one point (`frame-bench --census <points>`).
//!
//! Writes, under the bench's output folder:
//! - `census-<point>.txt`: process counters (working set, private working set, private bytes), the address space by
//!   region type (image / mapped / private, committed and resident) and private memory by page protection
//!   (write-combined = CPU mappings of D3D12 heaps, no-cache, read-write, other), the live Rust heap by size class
//!   (with `D2R_HEAPCENSUS`), the local video memory (DXGI, `vram_tracking`) and the wgpu allocator: blocks, reserved,
//!   allocated, dedicated blocks, and every owner (allocation label with digit runs folded, `gpumem::owner`)
//!   with its bytes, count and largest allocation;
//!   It also carries the catalogue source caches, the particle program sharing (`share`) and the
//!   shared direct-PVM session's file cache.
//! - `gpu-<point>.csv`: every live wgpu allocation (label, owner, size, block, block size, dedicated);
//! - `heap-<point>.txt` (with `D2R_HEAPCENSUS`): the sampled live heap by call stack, in the sampler's module and
//!   address format, for resolving afterwards from the symbol files:
//!       I <interval> <live bytes> <peak bytes>
//!       M <module base, hex> <module path>
//!       S <estimated bytes> <samples> <sampled bytes> <address, hex>;<address, hex>;...   (callee first)
//!
//! Counting only. The address walk allocates one working-set snapshot (8 bytes per resident page).

use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::fmt::Write as _;
use std::path::Path;

#[repr(C)]
#[derive(Default)]
struct Mbi {
    base: usize,
    alloc_base: usize,
    alloc_protect: u32,
    partition: u16,
    region: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Default)]
struct MemoryCounters {
    cb: u32,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_non_paged: usize,
    quota_non_paged: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn VirtualQuery(addr: usize, mbi: *mut Mbi, len: usize) -> usize;
    fn K32QueryWorkingSet(p: *mut c_void, pv: *mut usize, cb: u32) -> i32;
    fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut MemoryCounters, cb: u32) -> i32;
    fn RtlPcToFileHeader(pc: usize, base: *mut usize) -> *mut c_void;
    fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
    fn GetProcessHeaps(n: u32, heaps: *mut *mut c_void) -> u32;
    fn HeapSummary(heap: *mut c_void, flags: u32, summary: *mut HeapSummary) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct HeapSummary {
    cb: u32,
    allocated: usize,
    committed: usize,
    reserved: usize,
    max_reserve: usize,
}

/// The process's NT heaps (the system heap, the driver's and other libraries' heaps): (heaps, allocated, committed).
pub fn nt_heaps() -> (usize, u64, u64) {
    let mut hs = vec![std::ptr::null_mut::<c_void>(); 256];
    // SAFETY: a buffer of the length passed; the call writes at most that many handles.
    let n = unsafe { GetProcessHeaps(hs.len() as u32, hs.as_mut_ptr()) } as usize;
    let (mut a, mut c) = (0u64, 0u64);
    for &h in &hs[..n.min(hs.len())] {
        let mut s = HeapSummary { cb: std::mem::size_of::<HeapSummary>() as u32, ..Default::default() };
        // SAFETY: a heap handle of this process and a summary struct of the size stated in `cb`.
        if unsafe { HeapSummary(h, 0, &mut s) } != 0 {
            a += s.allocated as u64;
            c += s.committed as u64;
        }
    }
    (n, a, c)
}

const MIB: f64 = (1u64 << 20) as f64;
fn mb(b: u64) -> f64 {
    b as f64 / MIB
}

fn counters() -> MemoryCounters {
    let mut c = MemoryCounters { cb: std::mem::size_of::<MemoryCounters>() as u32, ..Default::default() };
    // SAFETY: the pseudo handle of this process and a counters struct of the size passed.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    c
}

/// Address-space walk: committed and resident bytes per region type, private committed and resident per protection.
#[derive(Default, Debug)]
pub struct Walk {
    /// image, mapped, private
    pub committed: [u64; 3],
    pub resident: [u64; 3],
    /// Private memory by protection: write-combined, no-cache, read-write, other.
    pub private_committed: [u64; 4],
    pub private_resident: [u64; 4],
    /// Read-write private memory inside rusty_alloc's segments and outside them (NT heaps, drivers, direct
    /// VirtualAlloc): committed and resident.
    pub rw_rusty: [u64; 2],
    pub rw_other: [u64; 2],
    /// Resident pages not shared with another process (Task Manager's "Memory (private working set)").
    pub private_ws: u64,
    pub ws_pages: u64,
}

pub fn walk() -> Walk {
    const COMMIT: u32 = 0x1000;
    const IMAGE: u32 = 0x100_0000;
    const MAPPED: u32 = 0x4_0000;
    let ty = |k: u32| match k {
        IMAGE => 0,
        MAPPED => 1,
        _ => 2,
    };
    let prot = |p: u32| if p & 0x400 != 0 { 0 } else if p & 0x200 != 0 { 1 } else if p & 0xff == 0x04 { 2 } else { 3 };
    let mut w = Walk::default();
    // (start, end, type, protection class, inside a rusty_alloc segment)
    let mut regions: Vec<(usize, usize, usize, usize, bool)> = Vec::new();
    let seg = rusty_alloc::types::SEGMENT_SIZE;
    let mut addr = 0usize;
    loop {
        let mut m = Mbi::default();
        // SAFETY: documented Win32 query into a correctly sized struct.
        if unsafe { VirtualQuery(addr, &mut m, std::mem::size_of::<Mbi>()) } == 0 || m.region == 0 {
            break;
        }
        if m.state == COMMIT {
            let (t, p) = (ty(m.kind), prot(m.protect));
            w.committed[t] += m.region as u64;
            if t == 2 {
                w.private_committed[p] += m.region as u64;
            }
            if t == 2 && p == 2 {
                // Split at segment boundaries: each piece is inside one segment window or none.
                let (mut a, end) = (m.base, m.base + m.region);
                while a < end {
                    let b = ((a / seg + 1) * seg).min(end);
                    let r = rusty_alloc::alloc::is_in_heap_region(a as *const u8);
                    if r {
                        w.rw_rusty[0] += (b - a) as u64;
                    } else {
                        w.rw_other[0] += (b - a) as u64;
                    }
                    regions.push((a, b, t, p, r));
                    a = b;
                }
            } else {
                regions.push((m.base, m.base + m.region, t, p, false));
            }
        }
        match m.base.checked_add(m.region) {
            Some(n) if n > addr => addr = n,
            _ => break,
        }
    }
    let mut cap = counters().working_set / 4096 + (1 << 18);
    for _ in 0..4 {
        let mut buf = vec![0usize; cap + 1];
        // SAFETY: the buffer holds `cap` entries after the count word, as `cb` states.
        let ok = unsafe { K32QueryWorkingSet(GetCurrentProcess(), buf.as_mut_ptr(), (buf.len() * 8).min(u32::MAX as usize) as u32) } != 0;
        let n = buf[0];
        if !ok {
            cap = n.max(cap) + (1 << 18);
            continue;
        }
        let mut pages: Vec<usize> = buf[1..1 + n.min(cap)].to_vec();
        drop(buf);
        w.ws_pages = pages.len() as u64;
        w.private_ws = pages.iter().filter(|e| *e & 0x100 == 0).count() as u64 * 4096;
        pages.iter_mut().for_each(|e| *e &= !0xfff);
        pages.sort_unstable();
        let mut r = 0;
        for va in pages {
            while r < regions.len() && regions[r].1 <= va {
                r += 1;
            }
            if r < regions.len() && regions[r].0 <= va {
                w.resident[regions[r].2] += 4096;
                if regions[r].2 == 2 {
                    w.private_resident[regions[r].3] += 4096;
                    if regions[r].3 == 2 {
                        if regions[r].4 {
                            w.rw_rusty[1] += 4096;
                        } else {
                            w.rw_other[1] += 4096;
                        }
                    }
                }
            }
        }
        break;
    }
    w
}

/// One GPU owner: bytes, allocations, largest allocation.
#[derive(Default, Clone, Copy)]
struct Owner {
    bytes: u64,
    count: u64,
    largest: u64,
    dedicated: u64,
}

fn module_path(base: usize) -> String {
    let mut name = [0u16; 1024];
    // SAFETY: a module base of this process and a buffer of the length passed.
    let n = unsafe { GetModuleFileNameW(base as *mut c_void, name.as_mut_ptr(), 1024) } as usize;
    String::from_utf16_lossy(&name[..n.min(1024)])
}

/// Writes the census files of `point`; returns the one-line summary.
pub fn write(dir: &Path, point: &str, device: &wgpu::Device, scene: &str) -> Result<String, String> {
    let c = counters();
    let w = walk();
    let mut t = String::new();
    let _ = writeln!(t, "census {point}");
    let _ = writeln!(
        t,
        "process: working set {:.1} MB (peak {:.1}), private working set {:.1} MB, private bytes {:.1} MB (peak {:.1})",
        mb(c.working_set as u64),
        mb(c.peak_working_set as u64),
        mb(w.private_ws),
        mb(c.private as u64),
        mb(c.peak_pagefile as u64)
    );
    let _ = writeln!(
        t,
        "address space committed image/mapped/private {:.1}/{:.1}/{:.1} MB, resident {:.1}/{:.1}/{:.1} MB",
        mb(w.committed[0]),
        mb(w.committed[1]),
        mb(w.committed[2]),
        mb(w.resident[0]),
        mb(w.resident[1]),
        mb(w.resident[2])
    );
    let _ = writeln!(
        t,
        "private by protection write-combined/no-cache/read-write/other: committed {:.1}/{:.1}/{:.1}/{:.1} MB, resident {:.1}/{:.1}/{:.1}/{:.1} MB",
        mb(w.private_committed[0]),
        mb(w.private_committed[1]),
        mb(w.private_committed[2]),
        mb(w.private_committed[3]),
        mb(w.private_resident[0]),
        mb(w.private_resident[1]),
        mb(w.private_resident[2]),
        mb(w.private_resident[3])
    );
    let (nh, nh_alloc, nh_commit) = nt_heaps();
    let _ = writeln!(
        t,
        "read-write private: rusty_alloc segments committed {:.1} MB resident {:.1} MB; outside them committed {:.1} MB resident {:.1} MB; NT heaps {nh}: allocated {:.1} MB committed {:.1} MB",
        mb(w.rw_rusty[0]),
        mb(w.rw_rusty[1]),
        mb(w.rw_other[0]),
        mb(w.rw_other[1]),
        mb(nh_alloc),
        mb(nh_commit)
    );
    let _ = writeln!(t, "srccache {}", d2r_map::generation::window_packets::source_cache_census());
    let _ = writeln!(t, "{}", d2r_render::prepared::packaging::direct::share::census());
    let _ = writeln!(t, "{}", d2r_client_core::allocator_trim::census());
    let _ = writeln!(t, "scene memory {scene}");
    let _ = writeln!(t, "{}", d2r_render::prepared::packaging::direct::session_census());
    let census = d2r_client_core::allocator::census_on();
    let mut heap_line = String::from("heap census off (D2R_HEAPCENSUS unset)");
    if census {
        let s = d2r_client_core::heapcensus::snapshot();
        let classes: Vec<String> = (0..8).map(|i| format!("{} {:.1} MB/{}", d2r_client_core::heapcensus::CLASS_NAMES[i], s.live_bytes[i] as f64 / MIB, s.live_count[i])).collect();
        heap_line = format!("heap live {:.1} MB (peak {:.1}); by size class bytes/blocks: {}", s.total as f64 / MIB, s.peak as f64 / MIB, classes.join(", "));
        // Stack file: module bases of every address.
        let mut bases: BTreeMap<usize, String> = BTreeMap::new();
        let mut seen: HashMap<usize, usize> = HashMap::new();
        for st in &s.stacks {
            for &a in &st.frames {
                if let std::collections::hash_map::Entry::Vacant(e) = seen.entry(a) {
                    let mut base = 0usize;
                    // SAFETY: a code address of this process; the call only reads the loader's module list.
                    unsafe { RtlPcToFileHeader(a, &mut base) };
                    e.insert(base);
                    if base != 0 {
                        bases.entry(base).or_insert_with(|| module_path(base));
                    }
                }
            }
        }
        let mut h = String::new();
        let _ = writeln!(h, "I {} {} {}", s.interval, s.total, s.peak);
        for (b, p) in &bases {
            let _ = writeln!(h, "M {b:x} {p}");
        }
        for st in &s.stacks {
            // Return addresses minus one fall into the calling instruction (as the sampler writes them).
            let fr: Vec<String> = st.frames.iter().map(|a| format!("{:x}", a.saturating_sub(1))).collect();
            let _ = writeln!(h, "S {} {} {} {}", st.estimate, st.samples, st.sampled_bytes, fr.join(";"));
        }
        std::fs::write(dir.join(format!("heap-{point}.txt")), h).map_err(|e| e.to_string())?;
    }
    let _ = writeln!(t, "{heap_line}");
    let info = device.adapter_info();
    let vram = d2r_render::vram_tracking::query(info.vendor, info.device);
    let _ = writeln!(t, "adapter {} ({:?}); DXGI local video memory usage {} budget {}", info.name, info.device_type, vram.map_or("?".into(), |v| format!("{:.1} MB", mb(v.usage))), vram.map_or("?".into(), |v| format!("{:.1} MB", mb(v.budget))));
    let counts = d2r_render::gpumem::counts(device);
    let _ = writeln!(t, "{}", d2r_render::gpumem::counts_line(0., &counts, None));
    let mut gpu_line = String::from("wgpu allocator report unavailable");
    if let Some(r) = device.generate_allocator_report() {
        let mut csv = String::from("label,owner,size,block,block_size,dedicated\n");
        let mut owners: BTreeMap<String, Owner> = BTreeMap::new();
        let (mut ded_n, mut ded_b) = (0u64, 0u64);
        let mut in_block = vec![usize::MAX; r.allocations.len()];
        for (bi, b) in r.blocks.iter().enumerate() {
            let list = r.allocations.get(b.allocations.clone()).unwrap_or(&[]);
            let dedicated = list.len() == 1 && list[0].size >= b.size.saturating_sub(64 << 10) && b.size >= 64 << 20;
            if dedicated {
                ded_n += 1;
                ded_b += b.size;
            }
            for i in b.allocations.clone() {
                if let Some(x) = in_block.get_mut(i) {
                    *x = bi;
                }
            }
        }
        for (i, a) in r.allocations.iter().enumerate() {
            let bi = in_block[i];
            let bsize = r.blocks.get(bi).map_or(0, |b| b.size);
            let dedicated = r.blocks.get(bi).is_some_and(|b| b.allocations.len() == 1 && a.size >= b.size.saturating_sub(64 << 10) && b.size >= 64 << 20);
            let owner = d2r_render::gpumem::owner(&a.name);
            let label = a.name.replace([',', '\n', '\r'], " ");
            let _ = writeln!(csv, "{label},{},{},{bi},{bsize},{}", owner.replace(',', " "), a.size, u8::from(dedicated));
            let o = owners.entry(owner).or_default();
            o.bytes += a.size;
            o.count += 1;
            o.largest = o.largest.max(a.size);
            o.dedicated += u64::from(dedicated);
        }
        std::fs::write(dir.join(format!("gpu-{point}.csv")), csv).map_err(|e| e.to_string())?;
        gpu_line = format!(
            "wgpu allocator: blocks {} reserved {:.1} MB allocated {:.1} MB in {} allocations; dedicated blocks {ded_n} ({:.1} MB)",
            r.blocks.len(),
            mb(r.total_reserved_bytes),
            mb(r.total_allocated_bytes),
            r.allocations.len(),
            mb(ded_b)
        );
        let _ = writeln!(t, "{gpu_line}");
        let mut all: Vec<(&String, &Owner)> = owners.iter().collect();
        all.sort_by(|a, b| b.1.bytes.cmp(&a.1.bytes));
        for (k, o) in all {
            let _ = writeln!(t, "gpu owner {:10.1} MB {:6} allocations largest {:8.2} MB dedicated {} | {k}", mb(o.bytes), o.count, mb(o.largest), o.dedicated);
        }
    } else {
        let _ = writeln!(t, "{gpu_line}");
    }
    std::fs::write(dir.join(format!("census-{point}.txt")), &t).map_err(|e| e.to_string())?;
    Ok(format!(
        "census {point}: ws {:.0} MB, private ws {:.0} MB, private {:.0} MB, rw private committed {:.0} MB (rusty_alloc {:.0}, other {:.0}, NT heaps {:.0}), wc committed {:.0} MB; {heap_line}; {gpu_line}",
        mb(c.working_set as u64),
        mb(w.private_ws),
        mb(c.private as u64),
        mb(w.private_committed[2]),
        mb(w.rw_rusty[0]),
        mb(w.rw_other[0]),
        mb(nh_commit),
        mb(w.private_committed[0])
    ))
}
