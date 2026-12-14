//! Console input for the launcher.
//!
//! Lines are read from the raw standard input handle one byte at a time, never through the
//! buffered `Stdin`: on a pipe, a buffer would also swallow the lines meant for the console
//! client that inherits stdin after the launcher (the C# launcher reads pipes the same way).
//! Passwords are read with console echo off when stdin is a Windows console; a redirected
//! stdin is read as is.

use std::fs::File;
use std::io::{self, Read, Write};
use std::mem::ManuallyDrop;

fn raw_stdin() -> ManuallyDrop<File> {
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        // SAFETY: the handle is the process's standard input; ManuallyDrop never closes it.
        ManuallyDrop::new(unsafe { File::from_raw_handle(io::stdin().as_raw_handle()) })
    }
    #[cfg(not(windows))]
    {
        use std::os::fd::{AsRawFd, FromRawFd};
        // SAFETY: as above, for descriptor 0.
        ManuallyDrop::new(unsafe { File::from_raw_fd(io::stdin().as_raw_fd()) })
    }
}

fn read_line() -> Result<String, String> {
    let mut input = raw_stdin();
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match input.read(&mut byte) {
            Ok(0) if line.is_empty() => return Err("input ended".into()),
            Ok(0) => break,
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) => line.push(byte[0]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            // A console read interrupted by Ctrl+C reports "operation aborted".
            Err(e) => return Err(format!("input ended ({e})")),
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

/// Prints `label` and reads one line.
pub fn prompt(label: &str) -> Result<String, String> {
    print!("{label}");
    io::stdout().flush().ok();
    read_line()
}

/// Prints `label` and reads one line without echo on a console.
pub fn secret(label: &str) -> Result<String, String> {
    print!("{label}");
    io::stdout().flush().ok();
    let hidden = echo::off();
    let line = read_line();
    if hidden.is_some() {
        println!();
    }
    drop(hidden);
    line
}

#[cfg(windows)]
mod echo {
    use core::ffi::c_void;

    type Handle = *mut c_void;
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const ENABLE_ECHO_INPUT: u32 = 0x0004;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> Handle;
        fn GetConsoleMode(handle: Handle, mode: *mut u32) -> i32;
        fn SetConsoleMode(handle: Handle, mode: u32) -> i32;
    }

    /// Restores the console mode when dropped.
    pub struct Restore {
        handle: Handle,
        mode: u32,
    }

    impl Drop for Restore {
        fn drop(&mut self) {
            // SAFETY: the handle and mode came from GetStdHandle / GetConsoleMode.
            unsafe { SetConsoleMode(self.handle, self.mode) };
        }
    }

    /// Turns console echo off; None when stdin is not a console.
    pub fn off() -> Option<Restore> {
        // SAFETY: plain Win32 console calls on the process's own input handle.
        unsafe {
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0;
            if handle.is_null() || handle as isize == -1 || GetConsoleMode(handle, &mut mode) == 0 {
                return None;
            }
            if SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) == 0 {
                return None;
            }
            Some(Restore { handle, mode })
        }
    }
}

#[cfg(not(windows))]
mod echo {
    pub struct Restore;

    /// Echo control is implemented for the Windows console only.
    pub fn off() -> Option<Restore> {
        None
    }
}
