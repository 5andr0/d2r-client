use std::time::{Duration, Instant};

/// The elapsed time of a retained Act counts only frames for which it was active.
#[derive(Default)]
pub(super) struct StageClock {
    previous: Option<Instant>,
    elapsed: Duration,
}

impl StageClock {
    pub(super) fn sample(&mut self, now: Instant) -> f32 {
        if let Some(previous) = self.previous.replace(now) {
            self.elapsed += now.saturating_duration_since(previous);
        }
        self.elapsed.as_secs_f32()
    }

    pub(super) fn pause(&mut self) {
        self.previous = None;
    }
}

/// An asynchronously prepared particle collection starts on its first sampled frame.
pub(super) fn particle_seconds(first_sample: &mut Option<f32>, stage_seconds: f32) -> f64 {
    f64::from(stage_seconds) - f64::from(*first_sample.get_or_insert(stage_seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flames_and_gusts_resume_at_the_last_visible_phase() {
        let start = Instant::now();
        let mut acts = [StageClock::default(), StageClock::default()];
        let mut origins = [None, None];
        for (act, millis, expected_ms) in [
            (0, 5000, 0), (0, 5250, 250), (1, 20000, 0), (1, 20500, 500),
            (0, 50000, 250), (0, 50250, 500), (1, 90000, 500), (1, 90250, 750),
        ] {
            acts[1 - act].pause();
            let scene = acts[act].sample(start + Duration::from_millis(millis));
            let effect = particle_seconds(&mut origins[act], scene);
            assert_eq!(f64::from(scene) * 1000., expected_ms as f64);
            assert_eq!(effect * 1000., expected_ms as f64);
        }
    }

    #[test]
    fn late_particle_load_starts_at_zero_and_shares_one_age_for_light_and_draw() {
        let mut first = None;
        assert_eq!(particle_seconds(&mut first, 8.), 0.);
        assert_eq!(particle_seconds(&mut first, 8.), 0.);
        assert_eq!(particle_seconds(&mut first, 8.25), 0.25);
    }
}
