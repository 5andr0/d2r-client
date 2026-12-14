//! Knight actions and state lengths are whole classic ticks. Compare their sums
//! on the viewer's Duration clock: e.g. 11/25 + 130/25 is slightly above 141/25.
//! Leave clip-derived times and particle simulation ages in their original units.
#[derive(Clone, Copy)]
pub(crate) enum Clock {
    Clip,
    Knight,
}

impl Clock {
    fn units(self, seconds: f64) -> f64 {
        match self {
            Self::Clip => seconds,
            Self::Knight => (seconds * 1_000_000_000.).round(),
        }
    }

    fn seconds(self, units: f64) -> f64 {
        match self {
            Self::Clip => units,
            Self::Knight => units / 1_000_000_000.,
        }
    }

    pub(crate) fn reached(self, elapsed: f64, deadline: f64) -> bool {
        self.units(elapsed) >= self.units(deadline)
    }

    pub(crate) fn updates_due(self, elapsed: f64, born: f64, hz: f64) -> u64 {
        // Step zero runs on admission. A Knight sample and its birth are both
        // on the viewer clock. Compare the next deadline there too, since
        // even an exact 60 Hz boundary can round down in the product.
        let age = self.local(elapsed, born).max(0.0);
        let due = (age * hz).floor() as u64 + 1;
        due + u64::from(matches!(self, Self::Knight) && self.reached(age, due as f64 / hz))
    }

    pub(crate) fn fixed(self, elapsed: f64, period: f64) -> (u64, f64) {
        let now = self.units(elapsed);
        let step = self.units(period);
        ((now / step).floor() as u64, self.seconds(now.rem_euclid(step)))
    }

    pub(crate) fn local(self, elapsed: f64, start: f64) -> f64 {
        self.seconds(self.units(elapsed) - self.units(start))
    }

    pub(crate) fn next(self, start: f64, period: f64) -> f64 {
        // Keep the original period, without accumulating roundoff across picks.
        self.seconds(self.units(start)) + period
    }
}

#[cfg(test)]
mod tests {
    use super::Clock::{Clip, Knight};
    use std::time::Duration;

    fn sample(tick: u64) -> Duration {
        Duration::from_millis(tick * 40)
    }

    #[test]
    fn knight_fixed_pose_and_recast_share_the_expiry_tick() {
        let period = 11. / 25. + 130. / 25.;
        for cycle in [1, 2, 10, 1000] {
            let at = sample(141 * cycle);
            let before = (at - Duration::from_nanos(1)).as_secs_f64();
            assert_eq!(Knight.fixed(before, period).0, cycle - 1);
            assert!(!Knight.reached(before, cycle as f64 * period));
            assert_eq!(Knight.fixed(at.as_secs_f64(), period), (cycle, 0.));
            assert!(Knight.reached(at.as_secs_f64(), cycle as f64 * period));
        }
    }

    #[test]
    fn knight_group_deadlines_and_waves_never_admit_a_nanosecond_early() {
        let mut start = 0.;
        let mut tick = 0;
        for length in [600, 600, 470, 520, 130, 350].into_iter().cycle().take(1000) {
            let action = start + 11. / 25.;
            for offset in [0, 3, 6, length] {
                let at = sample(tick + 11 + offset);
                let due = action + offset as f64 / 25.;
                assert!(!Knight.reached((at - Duration::from_nanos(1)).as_secs_f64(), due));
                assert!(Knight.reached(at.as_secs_f64(), due));
            }
            start = Knight.next(start, 11. / 25. + length as f64 / 25.);
            tick += 11 + length;
            assert_eq!(Knight.local(sample(tick).as_secs_f64(), start), 0.);
        }
    }

    #[test]
    fn receiver_and_area_steps_use_their_own_births() {
        let ns = Duration::from_nanos(1);
        let action = 11. / 25.;
        for (born, tick, updates) in [
            (action, 21, 25),
            (action + 3. / 25., 19, 13),
            (action + 6. / 25., 22, 13),
            (611. / 25. + action, 627, 13),
        ] {
            let at = sample(tick);
            assert_eq!(Knight.updates_due(born, born, 60.), 1);
            assert_eq!(Knight.updates_due((at - ns).as_secs_f64(), born, 60.), updates - 1);
            assert_eq!(Knight.updates_due(at.as_secs_f64(), born, 60.), updates);
            assert_eq!(Knight.updates_due((at + ns).as_secs_f64(), born, 60.), updates);
        }
        // Unrounded clip placement keeps its original count.
        assert_eq!(Clip.updates_due(sample(21).as_secs_f64(), action, 60.), 24);
    }

    #[test]
    fn repeated_samples_do_not_advance_the_mount_twice() {
        let born = sample(622);
        let due = |time: Duration| Knight.updates_due(time.as_secs_f64(), 611. / 25. + 11. / 25., 60.);
        let mut completed = 0;
        for step in 0..1440 {
            let at = born + Duration::from_secs_f64(step as f64 / 60.);
            if step > 0 {
                assert_eq!(due(at - Duration::from_nanos(1)), completed);
            }
            completed = due(at);
            assert_eq!(completed, step + 1);
            assert_eq!(due(at + Duration::from_nanos(1)), completed);
        }
    }

    #[test]
    fn receiver_stop_keeps_the_authored_hit_duration() {
        let born = 611. / 25. + 11. / 25.;
        let lifetime = (born + 20. / 25.) - born;
        assert!(!Clip.reached(48. / 60., lifetime));
        assert!(Knight.reached(48. / 60., lifetime));
        assert!(!Knight.reached(47. / 60., lifetime));
        let hit = f64::from(0.4_f32);
        assert!(!Knight.reached(24. / 60., hit));
        assert!(Knight.reached(25. / 60., hit));
    }

    #[test]
    fn clip_clock_preserves_fractional_boundaries() {
        let period = 11. / 25. + 130. / 25.;
        let time = 141. / 25.;
        assert!(!Clip.reached(time, period));
        assert_eq!(Clip.fixed(time, period), (0, time));
        assert_eq!(Clip.local(time, period), time - period);
    }
}
