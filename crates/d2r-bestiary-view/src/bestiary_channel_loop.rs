//! Bestiary presentation timing, measured from the first cast release in 25 Hz game ticks.
//! Releasing a channel ends new emissions. Existing missiles, sounds and particles keep
//! advancing on their own clocks until their original retirement events.

const HOLD_TICKS: u32 = 5 * 25;
const DRAIN_TICKS: u32 = 2 * 25;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ChannelLoop {
    period: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChannelEdge {
    Start,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChannelSample {
    pub cycle: u64,
    pub local_tick: u32,
    pub emitting: bool,
}

impl ChannelLoop {
    /// The host starts the next channel after exactly two seconds without emissions.
    pub(crate) fn new() -> Self {
        Self { period: HOLD_TICKS + DRAIN_TICKS }
    }

    pub(crate) fn sample(self, tick: u64) -> ChannelSample {
        let period = u64::from(self.period);
        let local_tick = (tick % period) as u32;
        ChannelSample { cycle: tick / period, local_tick, emitting: local_tick < HOLD_TICKS }
    }

    /// All boundaries in (previous, now], including tick zero for a fresh preview.
    /// Passing the same tick twice never issues duplicate starts or releases.
    pub(crate) fn transitions(self, previous: Option<u64>, now: u64) -> impl Iterator<Item = (u64, ChannelEdge)> {
        let next_after = move |tick: u64| {
            let sample = self.sample(tick);
            let (boundary, edge) = if sample.emitting {
                (HOLD_TICKS, ChannelEdge::Release)
            } else {
                (self.period, ChannelEdge::Start)
            };
            tick.checked_add(u64::from(boundary - sample.local_tick)).map(|at| (at, edge))
        };
        let first = match previous {
            Some(tick) => next_after(tick),
            None => Some((0, ChannelEdge::Start)),
        };
        std::iter::successors(first, move |&(tick, _)| next_after(tick))
            .take_while(move |&(tick, _)| tick <= now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChannelEdge::{Release, Start};

    #[test]
    fn view_rate_and_skipped_frames_preserve_the_same_channel_edges() {
        let channel = ChannelLoop::new();
        let wanted = [(0, Start), (125, Release), (175, Start), (300, Release), (350, Start)];
        for fps in [12, 25, 60, 144] {
            let mut previous = None;
            let mut edges = Vec::new();
            for frame in 0..=14 * fps {
                let tick = frame * 25 / fps;
                edges.extend(channel.transitions(previous, tick));
                previous = Some(tick);
            }
            assert_eq!(edges, wanted);
        }
        assert_eq!(channel.transitions(None, 350).collect::<Vec<_>>(), wanted);
        assert_eq!(channel.transitions(Some(124), 125).collect::<Vec<_>>(), [(125, Release)]);
        assert_eq!(channel.transitions(Some(125), 125).count(), 0);
    }

    #[test]
    fn drain_suppresses_all_new_births_until_the_next_start() {
        let channel = ChannelLoop::new();
        assert!(channel.sample(124).emitting);
        assert!((125..175).all(|tick| !channel.sample(tick).emitting));
        assert_eq!(channel.sample(175), ChannelSample { cycle: 1, local_tick: 0, emitting: true });
        assert_eq!(channel.transitions(Some(u64::MAX), u64::MAX).count(), 0);
    }
}
