//! One world-to-stage feed per load. Promotion keeps it, cancellation drops its only sender.
use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

// Allow cold world pipeline preparation to overlap the source load. Bound only the
// additional wait after the packet is known, with a late upgrade for slower arrivals.
pub(super) const MAX_WAIT: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct World {
    pub alpha: bool,
    pub raw24: bool,
    pub stride20: bool,
    pub casters: bool,
    pub refused: [bool; 2],
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Needs {
    shadows: bool,
    raw24: bool,
    stride20: bool,
}

impl Needs {
    // The stride-20 pass follows raw24 and can start at either end of the packet.
    // Both shadow rigs also need the raw24 caster for stride-20-only colour draws.
    pub fn from_packet(shadows: bool, draws: u32, first20: Option<u32>) -> Option<Self> {
        let split = first20.unwrap_or(draws);
        (draws != 0).then_some(Self {
            shadows,
            raw24: shadows || split != 0,
            stride20: split < draws,
        })
    }

    pub(super) fn refused(self, world: World) -> bool {
        (self.raw24 && world.refused[0]) || (self.stride20 && world.refused[1])
    }

    fn ready(self, world: World) -> bool {
        (!self.raw24 || world.raw24)
            && (!self.stride20 || world.stride20)
            && (!self.shadows || (world.alpha && world.casters))
            && !self.refused(world)
    }
}

pub(super) struct Feed<T> {
    last: World,
    tx: mpsc::Sender<(World, T)>,
}

pub(super) struct Pending<T> {
    initial: (World, T),
    rx: mpsc::Receiver<(World, T)>,
}

pub(super) fn channel<T>(last: World, resources: T) -> (Feed<T>, Pending<T>) {
    let (tx, rx) = mpsc::channel();
    (
        Feed { last, tx },
        Pending {
            initial: (last, resources),
            rx,
        },
    )
}

impl<T> Feed<T> {
    // A shared Arc can acquire a second kind and casters without changing identity.
    // Only readiness transitions enqueue a snapshot. Never wait on the frame thread.
    pub fn update(&mut self, world: World, resources: impl FnOnce() -> T) {
        if self.last != world {
            self.last = world;
            let _ = self.tx.send((world, resources()));
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Admission {
    Disabled,
    FoliageReady,
    // Foliage and scene-shadow inputs ready.
    Ready,
    Refused,
    TimedOut(Needs, World),
}

// A change of selection cancels any unrelated speculative job by dropping it.
pub(super) fn promote<T>(warm: &mut Option<(u8, T)>, selected: Option<u8>) -> Option<(u8, T)> {
    warm.take().filter(|(id, _)| Some(*id) == selected)
}

impl Admission {
    fn can_upgrade(self, world: impl FnOnce() -> World) -> bool {
        matches!(self, Self::TimedOut(needs, _) if needs.ready(world()))
    }

    // Admission covers inputs only. The caller also checks actual bound layers.
    pub fn replaces(self, selected: Option<u8>, old: u8, new: u8, shadows: bool) -> bool {
        selected == Some(new)
            && old == new
            && matches!(
                (self, shadows),
                (Self::Ready, true) | (Self::FoliageReady, false)
            )
    }
}

// One foreground slot per selection, including promotion and late recovery. Dropping
// the slot on navigation cancels the worker and discards even an already queued result.
#[derive(Default)]
pub(super) enum Foreground<J> {
    #[default]
    Idle,
    Loading(J),
    Failed(String),
}

impl<J> Foreground<J> {
    pub fn started(result: Result<J, String>) -> Self {
        match result {
            Ok(job) => Self::Loading(job),
            Err(error) => Self::Failed(error),
        }
    }

    pub fn needs_replacement(&self, admission: Admission, world: impl FnOnce() -> World) -> bool {
        matches!(self, Self::Idle) && admission.can_upgrade(world)
    }

    // Return the displaced or rejected scene for off-thread destruction. A failed
    // attempt is terminal for this selection, even if the worker timed out again.
    pub fn poll<T>(
        &mut self,
        live: &mut Option<Box<T>>,
        receive: impl FnOnce(&mut J) -> Result<Result<T, String>, mpsc::TryRecvError>,
        accept_replacement: impl FnOnce(&T, &T) -> bool,
    ) -> Option<Box<T>> {
        let Self::Loading(job) = self else { return None };
        let result = match receive(job) {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("Character-select stage loader ended".into()),
        };
        match result {
            Ok(scene) => {
                if let Some(old) = live.as_deref()
                    && !accept_replacement(old, &scene)
                {
                    *self = Self::Failed("Incomplete character-select stage replacement".into());
                    return Some(Box::new(scene));
                }
                *self = Self::Idle;
                live.replace(Box::new(scene))
            }
            Err(error) => {
                *self = Self::Failed(error);
                None
            }
        }
    }

    pub fn status(&self, visible: bool) -> Option<String> {
        match self {
            _ if visible => None,
            Self::Idle => None,
            Self::Loading(_) => Some("Loading character-select scene...".into()),
            Self::Failed(error) => Some(error.clone()),
        }
    }
}

// Cache hits have already moved to live. Only unselected scenes may be
// discarded before their replacement exists.
pub(super) fn retire_incomplete<T>(
    retained: &mut BTreeMap<u8, T>,
    admission: impl Fn(&T) -> Admission,
    world: impl Fn() -> World,
) -> Vec<T> {
    let mut retired = Vec::new();
    for id in 1..=5 {
        if retained
            .get(&id)
            .is_some_and(|scene| admission(scene).can_upgrade(&world))
        {
            retired.extend(retained.remove(&id));
        }
    }
    retired
}

impl<T> Pending<T> {
    // Worker only, after leaving the production gate and before starting uploads.
    // One deadline across all partial arrivals. Job drop wakes recv_timeout immediately.
    pub fn admit(self, needs: Option<Needs>, limit: Duration) -> Result<(Admission, T), String> {
        let (mut world, mut resources) = self.initial;
        let Some(needs) = needs else {
            return Ok((Admission::Disabled, resources));
        };
        let started = Instant::now();
        loop {
            if needs.refused(world) {
                return Ok((Admission::Refused, resources));
            }
            if needs.ready(world) {
                let admission = if needs.shadows {
                    Admission::Ready
                } else {
                    Admission::FoliageReady
                };
                return Ok((admission, resources));
            }
            let remaining = limit.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Ok((Admission::TimedOut(needs, world), resources));
            }
            match self.rx.recv_timeout(remaining) {
                Ok(update) => (world, resources) = update,
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok((Admission::TimedOut(needs, world), resources)),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Character-select stage request cancelled".into());
                }
            }
        }
    }
}
