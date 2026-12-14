/// One immutable GPU build owned by a worker thread. The frame thread only asks
/// whether it has finished; dropping a pending build detaches the worker, which
/// then releases its result.
struct Staged<K, T> {
    key: K,
    started: Instant,
    worker: JoinHandle<(Result<T, String>, f64)>,
}

impl<K, T: Send + 'static> Staged<K, T> {
    fn start(
        name: String,
        key: K,
        build: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> std::io::Result<Self> {
        let custody = super::residency::JobCustody::reserve();
        let worker = std::thread::Builder::new().name(name).spawn(move || {
            let _custody = custody;
            let started = Instant::now();
            let result = build();
            (result, started.elapsed().as_secs_f64() * 1e3)
        })?;
        Ok(Self { key, started: Instant::now(), worker })
    }

    /// Never waits: `None` while the worker runs. Returns the key, the result,
    /// the worker's build time and the time from the start until this take (ms).
    fn take_finished(slot: &mut Option<Self>) -> Option<(K, Result<T, String>, f64, f64)> {
        if !slot.as_ref()?.worker.is_finished() {
            return None;
        }
        let Self { key, started, worker } = slot.take()?;
        let (result, built_ms) = worker
            .join()
            .unwrap_or_else(|_| (Err("GPU preparation worker stopped".into()), 0.));
        Some((key, result, built_ms, started.elapsed().as_secs_f64() * 1e3))
    }
}
