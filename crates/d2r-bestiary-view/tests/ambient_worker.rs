//! Exercise the renderer's worker and job guard without a device or installed assets.
//! Keep the sibling scopes used by the cinematic stage.
mod residency {
    use std::sync::atomic::{AtomicUsize, Ordering};

    include!("../src/bestiary_job_custody.rs");

    #[cfg(d2r_private_overlay)]
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.workspace/private/crates/d2r-bestiary-view/tests/_hook_ambient_residency.rs"));
}

mod ambient {
    use std::{sync::mpsc, thread::JoinHandle, time::Instant};

    include!("../src/bestiary_ambient_worker.rs");

    #[cfg(d2r_private_overlay)]
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.workspace/private/crates/d2r-bestiary-view/tests/_hook_ambient_worker.rs"));
    // Public builds run these cases independently.
    #[cfg(not(d2r_private_overlay))]
    fn hold() {}

    fn wait_finished<K, T: Send + 'static>(
        slot: &mut Option<Staged<K, T>>,
    ) -> (K, Result<T, String>, f64, f64) {
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        loop {
            if let Some(done) = Staged::take_finished(slot) {
                return done;
            }
            assert!(Instant::now() < deadline, "staged worker did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Signals when the staged result is released.
    struct Released(mpsc::Sender<()>);
    impl Drop for Released {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    /// The frame thread's poll never waits for the GPU worker: a pending build
    /// is invisible, and the finished build arrives with its own key and result.
    #[test]
    fn cinematic_ambient_staged_gpu_build_never_blocks_the_frame_poll() {
        let _serial = hold();
        let (release, gate) = mpsc::channel::<()>();
        let mut slot = Some(
            Staged::start("staged test".into(), 7u32, move || {
                gate.recv().map_err(|e| e.to_string())?;
                Ok::<_, String>("programs")
            })
            .unwrap(),
        );
        for _ in 0..50 {
            assert!(Staged::take_finished(&mut slot).is_none());
            assert!(slot.is_some(), "a pending build stays owned by its slot");
        }
        release.send(()).unwrap();
        let (key, result, built_ms, taken_ms) = wait_finished(&mut slot);
        assert_eq!((key, result), (7, Ok("programs")));
        assert!(built_ms >= 0. && taken_ms >= built_ms * 0.5);
        assert!(slot.is_none() && Staged::take_finished(&mut slot).is_none());
    }

    /// A failed or panicking build is reported once through the same slot, so
    /// `encode` returns it and the scene withholds the ambient as before.
    #[test]
    fn cinematic_ambient_staged_gpu_failures_reach_the_render_error_path() {
        let _serial = hold();
        let mut failed = Some(
            Staged::start("staged test".into(), (), || Err::<(), _>("validation".to_owned())).unwrap(),
        );
        assert_eq!(wait_finished(&mut failed).1, Err("validation".to_owned()));
        let mut stopped = Some(
            Staged::start("staged test".into(), (), || -> Result<(), String> {
                panic!("staged test panic")
            })
            .unwrap(),
        );
        assert_eq!(wait_finished(&mut stopped).1, Err("GPU preparation worker stopped".to_owned()));
    }

    /// Dropping a pending build (scene dropped, ambient disabled) returns at once
    /// and the worker releases its result when it finishes.
    #[test]
    fn cinematic_ambient_staged_gpu_drop_detaches_and_releases_the_result() {
        let _serial = hold();
        let (release, gate) = mpsc::channel::<()>();
        let (dropped, released) = mpsc::channel();
        let slot = Some(
            Staged::start("staged test".into(), (), move || {
                gate.recv().map_err(|e| e.to_string())?;
                Ok::<_, String>(Released(dropped))
            })
            .unwrap(),
        );
        drop(slot);
        assert!(released.try_recv().is_err(), "the worker is still building");
        release.send(()).unwrap();
        released
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the detached worker released its result");
    }
}
