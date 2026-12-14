//! A confirmed town waypoint leg can recover a detour without beating the
//! original route. Give that recovery credit once per pair of strict minima.

use super::{APPROACH_STALL_MS, CastFeed, MoveScript, stray_counts};
use crate::gate_approach::route_left;
use d2_gs::movement::MoveCommand;

type Cell = (u16, u16);

#[derive(Clone, Copy, Debug)]
struct Leg {
    from: Cell,
    to: Cell,
    left: u32,
}

#[derive(Debug, Default)]
pub(super) struct Watch {
    step: Option<(usize, &'static str)>,
    waypoint: Option<Cell>,
    planned: Option<Leg>,
    sent: Option<Leg>,
    credited: Option<(u32, u32)>,
}

impl MoveScript {
    /// Called only by the town waypoint driver, immediately before approach.
    pub(crate) fn town_waypoint(
        &mut self,
        here: Cell,
        wp: Cell,
        feed: &CastFeed,
        now: u64,
        menu_open: bool,
    ) {
        let Some(name) = self.name else { return };
        let watch = &mut self.wp_progress;
        let step = Some((self.at, name));
        if watch.step != step {
            *watch = Watch {
                step,
                ..Default::default()
            };
        }
        watch.planned = None;
        if watch.waypoint != Some(wp) {
            watch.sent = None;
            watch.waypoint = Some(wp);
        }
        if menu_open {
            watch.sent = None;
            return;
        }

        // A correction off the issued leg cannot be reclaimed on a later tick.
        // Keep the landing across the wait for its own route answer.
        if watch
            .sent
            .is_some_and(|leg| here != leg.from && here != leg.to)
        {
            watch.sent = None;
        }
        let (Some((target, path)), false) = feed.route() else {
            return;
        };
        if target != [wp.0, wp.1] || path.first() != Some(&[here.0, here.1]) {
            return;
        }
        let Some(left) = route_left(&path, target) else {
            return;
        };
        let next = path.get(1).map(|p| (p[0], p[1])).filter(|&p| p != here);
        if let Some(leg) = watch.sent.take()
            && next.is_some()
            && here == leg.to
            && left < leg.left
            && let Some((active, progress)) = self.approach.as_mut()
            && *active == name
            && progress.best_route == Some(left)
            && watch.credited != Some((progress.best_d, left))
            && !progress.stalled(now, APPROACH_STALL_MS)
        {
            // Normal sampling still owns both minima and the step budget. A
            // cycle back to the same minimum cannot keep extending the walk.
            watch.credited = Some((progress.best_d, left));
            progress.since = now;
        }
        watch.planned = next.map(|to| Leg {
            from: here,
            to,
            left,
        });
    }

    /// Unlike the script trace, observe the write result. A clipped run, an
    /// unrelated move or a failed write cannot validate a planned endpoint.
    pub(crate) fn waypoint_write(&mut self, command: &MoveCommand, ok: bool) {
        let watch = &mut self.wp_progress;
        if watch.step.is_none() || !stray_counts(command) {
            return;
        }
        watch.sent = match (watch.planned.take(), command) {
            (Some(leg), MoveCommand::Run(p))
                if ok
                    && self
                        .name
                        .is_some_and(|name| watch.step == Some((self.at, name)))
                    && leg.to == (p.x, p.y) =>
            {
                Some(leg)
            }
            _ => None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate_approach::Progress;
    use d2_gs::d2gs::Position;

    const STEP: &str = "town.wpnav";
    const WP: Cell = (100, 100);
    const START: Cell = (168, 138);
    const DETOUR: Cell = (167, 150);
    const LAND: Cell = (168, 134);
    const NEXT: Cell = (151, 129);

    fn route(from: Cell, to: Cell) -> CastFeed {
        let feed = CastFeed::default();
        feed.set_route([100, 100], vec![[from.0, from.1], [to.0, to.1], [100, 100]]);
        feed
    }

    fn issue(m: &mut MoveScript, target: Cell, ok: bool) {
        let run = MoveCommand::Run(Position {
            x: target.0,
            y: target.1,
        });
        m.waypoint_write(&run, ok);
    }

    // Mirror the driver's order. The shared approach samples the same confirmed
    // cell and route after the waypoint hook, before checking for a stall.
    fn sample(m: &mut MoveScript, at: Cell, to: Option<Cell>, now: u64) -> Progress {
        m.begin(STEP);
        let feed = to.map_or_else(CastFeed::default, |to| route(at, to));
        m.town_waypoint(at, WP, &feed, now, false);
        let left = feed
            .route()
            .0
            .and_then(|(target, path)| route_left(&path, target));
        let d = u32::from(at.0.abs_diff(WP.0).max(at.1.abs_diff(WP.1)));
        let p = match m.approach {
            Some((_, p)) => p.sample(d, left, now),
            None => Progress::start(d, left, now),
        };
        m.approach = Some((STEP, p));
        p
    }

    fn detour() -> MoveScript {
        let mut m = MoveScript::default();
        sample(&mut m, START, Some((153, 129)), 300);
        issue(&mut m, DETOUR, true); // the lane sent a different endpoint
        sample(&mut m, DETOUR, None, 1500);
        sample(&mut m, DETOUR, Some(LAND), 1800);
        m
    }

    #[test]
    fn confirmed_detour_recovers_a_tied_route_before_the_next_leg_lands() {
        let mut m = detour();
        issue(&mut m, LAND, true);
        let before = sample(&mut m, LAND, None, 4200);
        assert_eq!(
            (before.best_d, before.best_route, before.since),
            (67, Some(68), 1500)
        );
        let recovered = sample(&mut m, LAND, Some(NEXT), 4500);
        assert_eq!(
            recovered,
            Progress {
                since: 4500,
                ..before
            }
        );
        issue(&mut m, NEXT, true);
        assert!(before.stalled(6600, APPROACH_STALL_MS));
        assert!(!sample(&mut m, LAND, Some(NEXT), 6600).stalled(6600, APPROACH_STALL_MS));
        let closer = sample(&mut m, NEXT, None, 7000);
        assert_eq!((closer.best_d, closer.since), (51, 7000));
    }

    #[test]
    fn correction_failed_write_or_changed_target_cannot_credit_a_landing() {
        for case in [
            "clipped",
            "failed",
            "corrected",
            "target",
            "step",
            "unsent",
            "late",
        ] {
            let mut m = detour();
            if case != "unsent" {
                issue(
                    &mut m,
                    if case == "clipped" { START } else { LAND },
                    case != "failed",
                );
            }
            match case {
                "corrected" => m.town_waypoint(START, WP, &CastFeed::default(), 2100, false),
                "target" => {
                    m.town_waypoint(LAND, (101, 100), &CastFeed::default(), 2100, false)
                }
                "step" => m.at += 1,
                _ => {}
            }
            let now = if case == "late" {
                1500 + APPROACH_STALL_MS
            } else {
                4500
            };
            assert_eq!(sample(&mut m, LAND, Some(NEXT), now).since, 1500, "{case}");
        }
    }

    #[test]
    fn a_stale_route_or_dead_end_is_not_a_recovery() {
        let mut m = detour();
        issue(&mut m, LAND, true);
        let before = m.approach;
        let feed = route(START, NEXT);
        m.town_waypoint(LAND, WP, &feed, 2100, false);
        assert_eq!(m.approach, before);
        feed.ask_route([168, 134], [100, 100]);
        feed.set_route([100, 100], vec![[168, 134], [151, 129], [100, 100]]);
        m.town_waypoint(LAND, WP, &feed, 2200, false);
        assert_eq!(m.approach, before);
        assert!(feed.take_route_ask().is_some());
        feed.set_route([100, 100], vec![[168, 134]]);
        m.town_waypoint(LAND, WP, &feed, 2400, false);
        assert_eq!(m.approach, before);
    }

    #[test]
    fn blocked_and_cycling_runs_still_stall() {
        let mut blocked = detour();
        for now in (2100..=6600).step_by(300) {
            issue(&mut blocked, LAND, true);
            assert_eq!(sample(&mut blocked, DETOUR, Some(LAND), now).since, 1500);
        }
        assert!(
            blocked
                .approach
                .unwrap()
                .1
                .stalled(6600, APPROACH_STALL_MS)
        );

        let mut m = detour();
        for now in (2100..=7500).step_by(600) {
            issue(&mut m, LAND, true);
            assert_eq!(sample(&mut m, LAND, Some(NEXT), now).since, 2100);
            sample(&mut m, DETOUR, Some(LAND), now + 300);
        }
        assert!(
            m.approach
                .unwrap()
                .1
                .stalled(7500, APPROACH_STALL_MS)
        );
    }

    #[test]
    fn open_menu_discards_the_in_flight_leg_without_advancing_the_script() {
        let mut m = detour();
        issue(&mut m, LAND, true);
        let before = (m.at, m.step_ms, m.retry, m.approach);
        m.town_waypoint(LAND, WP, &route(LAND, NEXT), 4500, true);
        assert_eq!((m.at, m.step_ms, m.retry, m.approach), before);
        assert_eq!(sample(&mut m, LAND, Some(NEXT), 4800).since, 1500);
    }
}
