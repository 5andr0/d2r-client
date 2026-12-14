//! Stack size configuration for spawned worker threads that enter render, asset, or map paths.
//!
//! Matches `build.rs`'s 64 MiB PE main-thread stack reserve (`/STACK:67108864,4096`) on Windows,
//! where spawned threads otherwise default to Rust's 2 MiB stack and can overflow under release
//! inlining.

use std::thread;

/// Reserved stack size in bytes for heavy worker threads (64 MiB).
pub const WORKER_STACK_BYTES: usize = 64 << 20;

/// Create a named thread builder reserved with [`WORKER_STACK_BYTES`].
pub fn builder(name: impl Into<String>) -> thread::Builder {
    thread::Builder::new().name(name.into()).stack_size(WORKER_STACK_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_stack_matches_pe_reserve() {
        assert_eq!(WORKER_STACK_BYTES, 67_108_864);
    }

    #[test]
    fn worker_stack_builder_supports_multi_megabyte_frame() {
        // Exceeds Rust's 2 MiB default spawned-thread stack on Windows.
        let sum = builder("worker-stack-test")
            .spawn(|| {
                let mut buf = [0u8; 3 * 1024 * 1024];
                buf[0] = 1;
                buf[buf.len() - 1] = 2;
                let buf = std::hint::black_box(buf);
                usize::from(buf[0]) + usize::from(buf[buf.len() - 1])
            })
            .expect("spawn worker-stack-test")
            .join()
            .expect("join worker-stack-test");
        assert_eq!(sum, 3);
    }
}
