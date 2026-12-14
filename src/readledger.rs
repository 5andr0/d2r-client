//! A per-file ledger of the process's own file reads (diagnostic, join bench only).
//!
//! Process counters give aggregate read volume. For per-file counts, enable `--ledger`. Then
//! the bench routes the executable's `NtReadFile` import (every `std::fs` read of the statically linked crates)
//! through [`hook`], which adds the bytes of each read of a disk file to that file's row. Reads made by other
//! modules (graphics driver, compiler libraries) and mapped files are not in the ledger; the process counter
//! beside it shows how much is missing.
//!
//! Off unless the bench asks for it: one path query per read.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[repr(C)]
struct IoStatus {
    status: isize,
    information: usize,
}
type NtReadFile = unsafe extern "system" fn(isize, isize, *mut c_void, *mut c_void, *mut IoStatus, *mut c_void, u32, *const i64, *const u32) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut u8;
    fn VirtualProtect(at: *mut c_void, len: usize, protect: u32, old: *mut u32) -> i32;
    fn GetFileType(file: isize) -> u32;
    fn GetFinalPathNameByHandleW(file: isize, out: *mut u16, len: u32, flags: u32) -> u32;
}

#[derive(Default, Clone)]
struct Row {
    bytes: u64,
    reads: u64,
    largest: u64,
    /// Bytes asked for (buffer lengths); far above `bytes` when a large buffer meets the end of a file.
    asked: u64,
}

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ROWS: Mutex<Option<HashMap<Vec<u16>, Row>>> = Mutex::new(None);

unsafe extern "system" fn hook(file: isize, event: isize, apc: *mut c_void, apc_context: *mut c_void, status: *mut IoStatus, buffer: *mut c_void, length: u32, offset: *const i64, key: *const u32) -> i32 {
    // SAFETY: ORIGINAL holds the import's first value, written before the slot was redirected here.
    let original: NtReadFile = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Relaxed)) };
    // SAFETY: the caller's arguments, passed on unchanged.
    let result = unsafe { original(file, event, apc, apc_context, status, buffer, length, offset, key) };
    if result == 0 && !status.is_null() {
        // SAFETY: a completed synchronous read wrote the status block.
        let got = unsafe { (*status).information } as u64;
        let mut name = [0u16; 600];
        // SAFETY: documented calls on the caller's live handle with a buffer of the stated length. Disk files only:
        // a path query on a pipe can wait for another thread's read.
        let n = unsafe { if GetFileType(file) == 1 { GetFinalPathNameByHandleW(file, name.as_mut_ptr(), name.len() as u32, 0) } else { 0 } } as usize;
        if n > 0 && n < name.len() {
            if let Ok(mut rows) = ROWS.lock() {
                if let Some(rows) = rows.as_mut() {
                    let row = match rows.get_mut(&name[..n]) {
                        Some(row) => row,
                        None => rows.entry(name[..n].to_vec()).or_default(),
                    };
                    row.bytes += got;
                    row.reads += 1;
                    row.largest = row.largest.max(got);
                    row.asked += u64::from(length);
                }
            }
        }
    }
    result
}

/// Redirects the executable's `NtReadFile` import to the ledger. `Err`: the import was not found (nothing changed).
pub fn install() -> Result<(), String> {
    if ORIGINAL.load(Ordering::Relaxed) != 0 {
        return Ok(());
    }
    // SAFETY: the loaded image of this executable is read through its own headers (PE32+): import directory,
    // descriptors, name and address tables. The one address slot of `NtReadFile` is made writable for the swap.
    unsafe {
        let base = GetModuleHandleW(std::ptr::null());
        let u32_at = |rva: usize| (base.add(rva) as *const u32).read_unaligned();
        let nt = u32_at(0x3C) as usize;
        let imports = u32_at(nt + 24 + 112 + 8) as usize;
        if imports == 0 {
            return Err("no import directory".into());
        }
        let text = |rva: usize| -> &'static [u8] { std::ffi::CStr::from_ptr(base.add(rva) as *const std::ffi::c_char).to_bytes() };
        let mut at = imports;
        loop {
            let (names, dll, slots) = (u32_at(at) as usize, u32_at(at + 12) as usize, u32_at(at + 16) as usize);
            if dll == 0 {
                return Err("NtReadFile is not among the imports".into());
            }
            if names != 0 && text(dll).eq_ignore_ascii_case(b"ntdll.dll") {
                let mut i = 0;
                loop {
                    let entry = (base.add(names + i * 8) as *const u64).read_unaligned();
                    if entry == 0 {
                        break;
                    }
                    if entry >> 63 == 0 && text(entry as usize + 2) == b"NtReadFile" {
                        let slot = base.add(slots + i * 8) as *mut usize;
                        let mut old = 0u32;
                        if VirtualProtect(slot.cast(), 8, 0x04, &mut old) == 0 {
                            return Err("the import slot could not be made writable".into());
                        }
                        *ROWS.lock().map_err(|_| "ledger lock")? = Some(HashMap::new());
                        ORIGINAL.store(slot.read(), Ordering::SeqCst);
                        slot.write(hook as usize);
                        VirtualProtect(slot.cast(), 8, old, &mut old);
                        return Ok(());
                    }
                    i += 1;
                }
            }
            at += 20;
        }
    }
}

/// Writes the rows collected since the last call (largest first) and starts a new ledger. Returns
/// (files, MiB) of the written part; nothing is written when the ledger is not installed.
pub fn write(path: &Path) -> std::io::Result<(usize, f64)> {
    let rows = match ROWS.lock() {
        Ok(mut rows) if rows.is_some() => rows.replace(HashMap::new()).unwrap_or_default(),
        _ => return Ok((0, 0.)),
    };
    let mut list: Vec<(String, Row)> = rows.into_iter().map(|(k, v)| (String::from_utf16_lossy(&k), v)).collect();
    list.sort_by(|a, b| b.1.bytes.cmp(&a.1.bytes).then_with(|| a.0.cmp(&b.0)));
    let mut out = String::from("bytes\treads\tlargest\tasked\tsize\tpath\n");
    let mut total = 0u64;
    for (name, row) in &list {
        let name = name.strip_prefix(r"\\?\").unwrap_or(name);
        let size = std::fs::metadata(name).map_or(0, |m| m.len());
        total += row.bytes;
        out.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{}\n", row.bytes, row.reads, row.largest, row.asked, size, name));
    }
    std::fs::write(path, out)?;
    Ok((list.len(), total as f64 / 1048576.0))
}
