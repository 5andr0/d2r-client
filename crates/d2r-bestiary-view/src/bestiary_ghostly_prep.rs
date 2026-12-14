//! Ghostly and Normal surface preparation off the frame thread.
//!
//! A Ghostly Champion's source passes need translated programs, compiled modules and pipelines,
//! the skin lookup and installed mask and thickness maps; a Zombie-model unit's Normal surfaces
//! need their own pipelines. A worker thread prepares them (into the shared program and pipeline
//! caches) while the frame keeps drawing the unit exactly as it is; the frame swaps to the other
//! state only once it is complete, and a later unit drops this state with its load, so a stale
//! result never reaches another unit.
use d2r_render::{map_actor::ActorSet, map_ghostly::{Plan, Prepared}, map_zombie_surface::Programs, precise_stage::PreciseOwner};
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, time::Instant};

/// One preparation at a time: a job queued behind another (a quick unit change) then mostly finds
/// its programs and pipelines in the shared caches instead of compiling them twice.
static PREPARING: Mutex<()> = Mutex::new(());

/// Runs `work` under [`PREPARING`] unless the unit was dropped while the job waited.
fn exclusive<T>(dropped: &AtomicBool, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let _turn = PREPARING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if dropped.load(Ordering::Acquire) { return Err("superseded: the unit was released before its preparation started".into()); }
    work()
}

enum Job<T> {
    Idle,
    Running(mpsc::Receiver<Result<T, String>>, Instant),
    Done(Result<T, String>),
}

impl<T> Default for Job<T> {
    fn default() -> Self { Self::Idle }
}

impl<T: Send + 'static> Job<T> {
    fn idle(&self) -> bool { matches!(self, Self::Idle) }

    fn start(&mut self, label: &'static str, work: impl FnOnce() -> Result<T, String> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name(format!("906 {label}")).spawn(move || { let _ = tx.send(work()); });
        *self = match spawned {
            Ok(_) => Self::Running(rx, Instant::now()),
            Err(error) => Self::Done(Err(format!("{label} worker: {error}"))),
        };
    }

    /// `wait`: block until the worker answers (scripted stills that need a fixed frame).
    fn poll(&mut self, label: &str, wait: bool) {
        let Self::Running(rx, started) = self else { return };
        let result = if wait {
            rx.recv().unwrap_or_else(|_| Err(format!("{label} worker stopped")))
        } else {
            match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err(format!("{label} worker stopped")),
            }
        };
        println!("906 bestiary ghostfreeze {label} prepared off the frame thread in {:.1} ms{}",
            started.elapsed().as_secs_f64() * 1e3, result.as_ref().err().map_or(String::new(), |error| format!(" (failed: {error})")));
        *self = Self::Done(result);
    }
}

pub(super) enum Ghost<'a> {
    /// The unit has no Ghostly passes on this device; it is drawn Normal.
    Unavailable,
    Pending,
    Ready(&'a Plan, &'a Prepared),
    Failed(String),
}

pub(super) enum Ready {
    Pending,
    Ready,
    Failed(String),
}

#[derive(Default)]
pub(super) struct GhostPrep {
    ghost: Job<Option<(Plan, Prepared)>>,
    zombie: Job<()>,
    /// Set when the unit is released: its queued jobs stop before they start.
    dropped: Arc<AtomicBool>,
}

impl Drop for GhostPrep {
    fn drop(&mut self) { self.dropped.store(true, Ordering::Release); }
}

/// Speculative preparation of the Ghostly surfaces as soon as a unit loads (default on;
/// `D2R_GHOSTLY_PREWARM=0` prepares only when Ghostly is requested).
pub(super) fn speculative() -> bool {
    std::env::var("D2R_GHOSTLY_PREWARM").map_or(true, |value| value != "0")
}

/// `D2R_GHOSTLY_SYNC=1`: wait for the preparation on the frame thread (fixed-frame stills only).
fn synchronous() -> bool {
    std::env::var("D2R_GHOSTLY_SYNC").is_ok_and(|value| value == "1")
}

impl GhostPrep {
    /// The Ghostly surfaces of `set`; `start` begins their preparation when none is running.
    pub(super) fn ghost(&mut self, owner: &PreciseOwner, root: &Path, set: &Arc<ActorSet>, start: bool) -> Ghost<'_> {
        if start && self.ghost.idle() {
            let (owner, root, set): (PreciseOwner, PathBuf, Arc<ActorSet>) = (owner.clone(), root.to_path_buf(), set.clone());
            let dropped = self.dropped.clone();
            self.ghost.start("Ghostly surfaces", move || exclusive(&dropped, || {
                let Some(plan) = Plan::new(&owner, &root, &set).map_err(|error| format!("Ghostly plan: {error:?}"))? else { return Ok(None) };
                let prepared = d2r_render::map_ghostly::prepare(&owner, &plan).map_err(|error| format!("Ghostly surfaces: {error:?}"))?;
                Ok(Some((plan, prepared)))
            }));
        }
        self.ghost.poll("Ghostly surfaces", start && synchronous());
        match &self.ghost {
            Job::Idle | Job::Running(..) => Ghost::Pending,
            Job::Done(Ok(None)) => Ghost::Unavailable,
            Job::Done(Ok(Some((plan, prepared)))) => Ghost::Ready(plan, prepared),
            Job::Done(Err(error)) => Ghost::Failed(error.clone()),
        }
    }

    /// The Zombie surface pipelines of `set` (needed when a unit first shown Ghostly turns Normal).
    pub(super) fn zombie(&mut self, owner: &PreciseOwner, programs: &Programs, set: &Arc<ActorSet>) -> Ready {
        if self.zombie.idle() {
            let (owner, programs, set, dropped) = (owner.clone(), programs.clone(), set.clone(), self.dropped.clone());
            self.zombie.start("Zombie surfaces", move || exclusive(&dropped, || programs.prewarm(&owner, &set).map_err(|error| format!("Zombie surfaces: {error:?}"))));
        }
        self.zombie.poll("Zombie surfaces", synchronous());
        match &self.zombie {
            Job::Idle | Job::Running(..) => Ready::Pending,
            Job::Done(Ok(())) => Ready::Ready,
            Job::Done(Err(error)) => Ready::Failed(error.clone()),
        }
    }
}

/// What the frame does with the shown surface state this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Swap {
    /// Keep drawing the shown state (nothing requested, or the requested state is still preparing).
    Keep,
    ShowGhostly,
    ShowNormal,
}

/// The swap for a `requested` Ghostly state while `shown` is drawn. `normal_ready` (which may
/// start the Normal surfaces' preparation) is asked only when Normal is requested over Ghostly.
/// A request that is reverted before its preparation completes swaps nothing: the frame keeps
/// the shown state and the finished preparation is only kept for a later request.
pub(super) fn swap(requested: bool, shown: bool, ghost_ready: bool, normal_ready: impl FnOnce() -> Result<bool, String>) -> Result<Swap, String> {
    Ok(match (requested, shown) {
        (true, false) if ghost_ready => Swap::ShowGhostly,
        (false, true) if normal_ready()? => Swap::ShowNormal,
        _ => Swap::Keep,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never() -> Result<bool, String> { panic!("Normal readiness asked without a Normal request") }

    #[test]
    fn keeps_the_shown_state_until_the_requested_one_is_prepared() {
        assert_eq!(swap(true, false, false, never), Ok(Swap::Keep));
        assert_eq!(swap(true, false, true, never), Ok(Swap::ShowGhostly));
        assert_eq!(swap(false, true, true, || Ok(false)), Ok(Swap::Keep));
        assert_eq!(swap(false, true, false, || Ok(true)), Ok(Swap::ShowNormal));
    }

    #[test]
    fn a_reverted_request_swaps_nothing() {
        // on (preparing) then off before it completes: Normal stays, no Normal preparation starts
        assert_eq!(swap(true, false, false, never), Ok(Swap::Keep));
        assert_eq!(swap(false, false, true, never), Ok(Swap::Keep));
        // off (Normal preparing) then on again: Ghostly stays drawn
        assert_eq!(swap(false, true, true, || Ok(false)), Ok(Swap::Keep));
        assert_eq!(swap(true, true, true, never), Ok(Swap::Keep));
    }

    #[test]
    fn a_failed_normal_preparation_is_reported() {
        assert_eq!(swap(false, true, true, || Err("no".into())), Err("no".to_string()));
    }

    #[test]
    fn job_reports_once_and_keeps_its_result() {
        let mut job = Job::<u32>::default();
        assert!(job.idle());
        let (go, wait) = mpsc::channel::<()>();
        job.start("test", move || { wait.recv().map_err(|e| e.to_string())?; Ok(7) });
        job.poll("test", false);
        assert!(matches!(job, Job::Running(..)), "an unfinished job must not block the frame");
        go.send(()).unwrap();
        job.poll("test", true);
        assert!(matches!(job, Job::Done(Ok(7))));
        job.poll("test", false);
        assert!(matches!(job, Job::Done(Ok(7))));
        assert!(!job.idle(), "a finished job is not started again");
    }

    #[test]
    fn a_released_unit_stops_its_queued_preparation() {
        let dropped = AtomicBool::new(true);
        assert!(exclusive(&dropped, || -> Result<(), String> { panic!("a superseded preparation must not run") }).is_err());
        let live = AtomicBool::new(false);
        assert_eq!(exclusive(&live, || Ok(3)), Ok(3));
    }

    #[test]
    fn job_reports_a_stopped_worker() {
        let mut job = Job::<u32>::default();
        job.start("test", || panic!("worker stops"));
        job.poll("test", true);
        assert!(matches!(job, Job::Done(Err(_))));
    }
}
