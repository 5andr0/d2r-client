//! Nonchannelled previews start a new cast on the first presentation after the
//! previous group retires and its cast animation is ready. Sampling the pose
//! and staging the effects use the same decision on the same presentation.

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::bestiary_view) enum CastPose {
    Casting(f32),
    Neutral { elapsed: f64 },
}

impl CastPose {
    pub(super) fn at(local: f64, duration: f32, clip_length: f32) -> Self {
        let end = f64::from(duration);
        if local >= end {
            Self::Neutral { elapsed: local - end }
        } else {
            Self::Casting(((local / end) as f32 * clip_length).min(clip_length.next_down().max(0.)))
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::bestiary_view) struct CastRepeat {
    cycle: u64,
    start: f64,
    finished: Option<f64>,
}

impl CastRepeat {
    pub(super) fn sample(self, now: f64, cast_seconds: f32) -> (u64, f64) {
        if self.finished.is_some_and(|at| now > at)
            && now >= self.start + f64::from(cast_seconds)
        {
            (self.cycle + 1, now)
        } else {
            (self.cycle, self.start)
        }
    }

    pub(super) fn begin(&mut self, now: f64, cast_seconds: f32) -> (u64, f64) {
        let (cycle, start) = self.sample(now, cast_seconds);
        if cycle != self.cycle {
            self.cycle = cycle;
            self.start = start;
            if std::env::var_os("D2R_BESTIARY_REPEAT_TRACE").is_some() {
                println!("906 Bestiary missile recast cycle={cycle} start={start:.6} previous_group_finished={:.6} cast_seconds={cast_seconds:.6}", self.finished.unwrap());
            }
            self.finished = None;
        }
        (cycle, start)
    }

    pub(super) fn finish(&mut self, now: f64) {
        if self.finished.is_none() {
            self.finished = Some(now);
            if std::env::var_os("D2R_BESTIARY_REPEAT_TRACE").is_some() {
                println!("906 Bestiary missile group finished cycle={} start={:.6} at={now:.6}", self.cycle, self.start);
            }
        }
    }

    pub(in crate::bestiary_view) fn actor_pose(self, elapsed: f64, duration: f32, clip_length: f32) -> CastPose {
        let (_, start) = self.sample(elapsed, duration);
        CastPose::at(elapsed - start, duration, clip_length)
    }

    pub(in crate::bestiary_view) fn pose(self, elapsed: f64, duration: f32, clip_length: f32) -> f32 {
        let (_, start) = self.sample(elapsed, duration);
        (((elapsed - start) as f32 / duration) * clip_length).min((clip_length - 0.0001).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_starts_at_cast_end_and_new_cast_starts_on_group_retirement() {
        let mut clock = CastRepeat::default();
        assert_eq!(clock.actor_pose(0.25, 0.5, 1.), CastPose::Casting(0.5));
        assert_eq!(clock.actor_pose(0.5, 0.5, 1.), CastPose::Neutral { elapsed: 0. });
        assert_eq!(clock.actor_pose(2.75, 0.5, 1.), CastPose::Neutral { elapsed: 2.25 });
        clock.finish(2.75);
        assert_eq!(clock.actor_pose(2.75, 0.5, 1.), CastPose::Neutral { elapsed: 2.25 });
        assert_eq!(clock.actor_pose(2.8, 0.5, 1.), CastPose::Casting(0.));
    }

    #[test]
    fn repeat_after_last_effect_and_source_readiness() {
        let mut clock = CastRepeat::default();
        assert_eq!(clock.begin(0., 1.), (0, 0.));
        assert_eq!(clock.begin(8., 1.), (0, 0.)); // a live group has no maximum wait
        clock.finish(8.);
        assert_eq!(clock.begin(8., 1.), (0, 0.)); // a second pass of the same frame
        assert_eq!(clock.pose(8.01, 1., 2.), 0.);
        assert_eq!(clock.begin(8.01, 1.), (1, 8.01));
        clock.finish(8.2); // a contact without any authored burst
        assert_eq!(clock.begin(8.9, 1.), (1, 8.01));
        assert_eq!(clock.begin(9.01, 1.), (2, 9.01));
    }
}
