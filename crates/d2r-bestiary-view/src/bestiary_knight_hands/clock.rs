//! Knight hand attachments step at 60 Hz, including a first step at time zero.
use std::time::Duration;

pub(crate) fn update_end(seconds: f64, completed: u64) -> u64 {
    let seconds = seconds.max(0.0);
    // Keep the existing catch-up limit after stage stalls.
    let limit = completed.saturating_add(8);
    let next = ((seconds * 60.0).floor() as u64).saturating_add(1);
    if next >= limit {
        return limit;
    }
    // The preview presents Duration timestamps. For example, 2/60 s is
    // presented as 33,333,333 ns, just below the floating-point boundary.
    let reached = Duration::from_secs_f64(seconds) >= Duration::from_secs_f64(next as f64 / 60.0);
    next + u64::from(reached)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knight_hands_step_once_at_each_presented_deadline() {
        let ns = Duration::from_nanos(1);
        assert_eq!(update_end(0., 0), 1);
        for tick in 1..=600 {
            let at = Duration::from_secs_f64(tick as f64 / 60.);
            assert_eq!(update_end((at - ns).as_secs_f64(), tick), tick);
            assert_eq!(update_end(at.as_secs_f64(), tick), tick + 1);
            assert_eq!(update_end(at.as_secs_f64(), tick + 1), tick + 1);
            assert_eq!(update_end((at + ns).as_secs_f64(), tick + 1), tick + 1);
        }
    }

    #[test]
    fn knight_hands_use_local_recast_time_and_limit_catch_up() {
        let start = Duration::from_millis(1200).as_secs_f64();
        let now = Duration::from_millis(1400).as_secs_f64();
        assert_eq!(update_end(now - start, 10), 13);
        assert_eq!(update_end(now - start - 1e-9, 10), 12);
        assert_eq!(update_end(1., 0), 8);
        assert_eq!(update_end(1., 8), 16);
        assert_eq!(update_end(1., 54), 61);
    }
}
