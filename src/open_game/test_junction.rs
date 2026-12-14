//! Synthetic Windows test directories only. Use the same junction format as stablepath.
//! The core library keeps its junction functions private. These binary tests need no shell or elevated symlink rights.
use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

pub(crate) fn create(link: &Path, target: &Path) {
    let real = std::fs::canonicalize(target).unwrap();
    make_junction(link, &drive_path(&real).expect("local test directory")).unwrap();
    assert_eq!(std::fs::canonicalize(link).unwrap(), real);
}

const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn DeviceIoControl(device: *mut c_void, code: u32, input: *const c_void, input_size: u32, output: *mut c_void, output_size: u32, returned: *mut u32, overlapped: *mut c_void) -> i32;
}

fn reparse_data(target: &OsStr) -> Option<Vec<u8>> {
    let print: Vec<u16> = target.encode_wide().collect();
    let substitute: Vec<u16> = OsStr::new(r"\??\").encode_wide().chain(print.iter().copied()).collect();
    let (s, p) = (substitute.len() * 2, print.len() * 2);
    let data = 8 + s + 2 + p + 2;
    if data + 8 > 16 * 1024 {
        return None;
    }
    let mut out = Vec::with_capacity(8 + data);
    out.extend(IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    for v in [data, 0, 0, s, s + 2, p] {
        out.extend((v as u16).to_le_bytes());
    }
    for unit in substitute.iter().chain([0u16].iter()).chain(print.iter()).chain([0u16].iter()) {
        out.extend(unit.to_le_bytes());
    }
    Some(out)
}

/// `path` without the `\\?\` prefix `canonicalize` gives. Returns `None` for a network share or a device path.
fn drive_path(path: &Path) -> Option<OsString> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let prefix: Vec<u16> = OsStr::new(r"\\?\").encode_wide().collect();
    let rest = wide.strip_prefix(&prefix[..]).unwrap_or(&wide);
    let drive = rest.len() >= 3 && rest[1] == b':' as u16 && rest[2] == b'\\' as u16 && (rest[0] as u8 as char).is_ascii_alphabetic() && rest[0] < 128;
    drive.then(|| OsString::from_wide(rest))
}

/// Makes the empty folder `link` a junction to `target`.
fn make_junction(link: &Path, target: &OsStr) -> std::io::Result<()> {
    let data = reparse_data(target).ok_or_else(|| std::io::Error::other("the folder's path is too long for a junction"))?;
    std::fs::create_dir(link)?;
    let set = || -> std::io::Result<()> {
        let dir = std::fs::OpenOptions::new().write(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(link)?;
        let mut returned = 0u32;
        // SAFETY: a live directory handle, an input buffer of the stated size, no output buffer, no overlapped use.
        let ok = unsafe { DeviceIoControl(dir.as_raw_handle().cast(), FSCTL_SET_REPARSE_POINT, data.as_ptr().cast(), data.len() as u32, std::ptr::null_mut(), 0, &mut returned, std::ptr::null_mut()) };
        if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    };
    set().inspect_err(|_| {
        let _ = std::fs::remove_dir(link);
    })
}
