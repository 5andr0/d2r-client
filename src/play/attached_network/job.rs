//! A single owned worker and a one-message startup mailbox.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

pub(super) enum Notice<G, Start, End> {
    Started { id: G, startup: Start },
    Finished(Joined<G, End>),
}

pub(super) struct Joined<G, End> {
    id: G,
    result: thread::Result<End>,
}

impl<G, End> Joined<G, End> {
    pub(super) fn into_result(self) -> (G, thread::Result<End>) {
        (self.id, self.result)
    }
}

#[derive(Debug)]
pub(super) enum StartError<G> {
    Rejected(io::Error),
    NoWorker { id: G, error: io::Error },
}

pub(super) struct Control<'a, Start> {
    stop: &'a AtomicBool,
    startup: Option<mpsc::Sender<Start>>,
    wake: &'a dyn Fn(),
}

impl<Start> Control<'_, Start> {
    pub(super) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub(super) fn stop_flag(&self) -> &AtomicBool {
        self.stop
    }

    pub(super) fn send_start(&mut self, startup: Start) -> bool {
        if self.stopped() {
            return false;
        }
        let Some(tx) = self.startup.take() else { return false };
        if tx.send(startup).is_err() {
            return false;
        }
        (self.wake)();
        true
    }
}

struct FinalWake<'a>(&'a dyn Fn());

impl Drop for FinalWake<'_> {
    fn drop(&mut self) {
        (self.0)();
    }
}

struct Active<G, Start, End> {
    id: G,
    stop: Arc<AtomicBool>,
    startup: mpsc::Receiver<Start>,
    thread: JoinHandle<End>,
}

pub(super) struct Slot<G, Start, End> {
    latest: Option<G>,
    #[cfg(test)]
    spawn_stack: Option<usize>,
    active: Option<Active<G, Start, End>>,
}

impl<G, Start, End> Default for Slot<G, Start, End> {
    fn default() -> Self {
        Self {
            latest: None, active: None,
            #[cfg(test)]
            spawn_stack: None,
        }
    }
}

impl<G: Copy + Ord, Start: Send + 'static, End: Send + 'static> Slot<G, Start, End> {
    pub(super) fn start<Ticket: Send + 'static>(
        &mut self,
        id: G,
        ticket: Ticket,
        wake: impl Fn() + Send + 'static,
        run: impl FnOnce(Ticket, &mut Control<'_, Start>) -> End + Send + 'static,
    ) -> Result<(), StartError<G>> {
        if self.active.is_some() {
            return Err(StartError::Rejected(io::Error::new(io::ErrorKind::AlreadyExists, "attached network still owns a worker")));
        }
        if self.latest.is_some_and(|latest| id <= latest) {
            return Err(StartError::Rejected(io::Error::new(io::ErrorKind::InvalidInput, "attached network generation already passed")));
        }
        self.latest = Some(id);
        let (tx, startup) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let builder = thread::Builder::new().name("d2r-client attached network".into());
        #[cfg(test)]
        let builder = match self.spawn_stack.take() {
            Some(size) => builder.stack_size(size),
            None => builder,
        };
        let thread = builder.spawn(move || {
            let _ended = FinalWake(&wake);
            let mut control = Control { stop: &worker_stop, startup: Some(tx), wake: &wake };
            run(ticket, &mut control)
        }).map_err(|error| StartError::NoWorker { id, error })?;
        self.active = Some(Active { id, stop, startup, thread });
        Ok(())
    }

    pub(super) fn request_stop(&self, id: G) -> bool {
        self.active.as_ref().is_some_and(|job| job.id == id && !job.stop.swap(true, Ordering::AcqRel))
    }

    pub(super) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    #[cfg(test)]
    pub(super) fn next_stack_size(&mut self, size: usize) { self.spawn_stack = Some(size); }

    pub(super) fn is_live(&self, id: G) -> bool {
        self.active.as_ref().is_some_and(|job| job.id == id && !job.stop.load(Ordering::Acquire) && !job.thread.is_finished())
    }

    /// Sample thread completion first. A startup published before completion then
    /// cannot be overtaken by a finished result.
    pub(super) fn poll(&mut self, id: G) -> Option<Notice<G, Start, End>> {
        let job = self.active.as_ref().filter(|job| job.id == id)?;
        let finished = job.thread.is_finished();
        if !job.stop.load(Ordering::Acquire)
            && let Ok(startup) = job.startup.try_recv()
        {
            return Some(Notice::Started { id, startup });
        }
        if !finished {
            return None;
        }
        let job = self.active.take().expect("the finished worker is still owned");
        let result = job.thread.join();
        Some(Notice::Finished(Joined { id: job.id, result }))
    }
}

impl<G, Start, End> Drop for Slot<G, Start, End> {
    fn drop(&mut self) {
        if let Some(job) = &self.active {
            // The event loop normally requests stop and polls to completion before it drops us.
            job.stop.store(true, Ordering::Release);
        }
    }
}
