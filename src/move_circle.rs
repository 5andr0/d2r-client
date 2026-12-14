//! An unattended held-LMB circle run (`D2R_CLIENT_MOVE_CIRCLE=<dump dir>`), off unless set. A test
//! driver only, beside the run-key run (`crate::move_script`).
//!
//! To check for drift, simulate a player running in circles by
//! holding the left button and sweeping the cursor around the hero. The driver does the same through the window's
//! own action (`Action::Move`) and the window's held rule (`move_input`: a changed target subtile, at most every
//! [`RESEND_MS`] while moving): every session tick the cursor's ground point is the drawn hero plus [`AHEAD`]
//! subtiles along a heading that turns at one turn per [`TURN_MS`] (HOST POLICY: a test driver).
//!
//! | phase | from (ms after the start) | held cursor |
//! |---|---|---|
//! | circle | 0 | the turning heading, run |
//! | east | [`EAST_MS`] | east, run |
//! | reversal | [`WEST_MS`] | west, run: a 180-degree turn while held |
//! | release | [`RELEASE_MS`] | none: the hero ends at the last target |
//! | leave | [`LEAVE_MS`] | 0x69 |
//!
//! Every tick logs one `move circle:` line with the drawn (predicted) hero and the confirmed server point, so the
//! drawn path's per-frame steps and its sideways moves can be measured from the log. Frames are dumped every
//! [`DUMP_EVERY_MS`] inside [`DUMP_WINDOWS`] as `c-<ms>.png` (`ms` after the start) for the motion strips.

use std::path::PathBuf;

use d2_gs::d2gs::Position;

use crate::casts::CastFeed;

pub const ENV: &str = "D2R_CLIENT_MOVE_CIRCLE";
const READY_HOLD_MS: u64 = 1500;
const READY_TIMEOUT_MS: u64 = 40_000;
/// The window's held resend interval (`presentation::window::move_input::RESEND_MS`, 7 classic frames).
pub const RESEND_MS: u64 = 7 * 40;
/// How far ahead of the drawn hero the held cursor points (subtiles).
pub const AHEAD: f32 = 6.;
/// One full turn of the held cursor (ms): a run of about 14 subtiles/s draws a circle of about 9 subtiles radius.
pub const TURN_MS: f32 = 4000.;
pub const EAST_MS: u64 = 8000;
pub const WEST_MS: u64 = 9500;
pub const RELEASE_MS: u64 = 11_000;
pub const LEAVE_MS: u64 = 13_500;
pub const DUMP_EVERY_MS: u64 = 66;
/// [from, to) ms after the start: a circle stretch, the reversal, the release.
pub const DUMP_WINDOWS: [(u64, u64); 3] = [(2000, 4000), (9300, 10_300), (11_000, 12_000)];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Circle {
    /// Hold the button at `target` (send the window's Move).
    Hold { target: Position, run: bool },
    Leave,
}

#[derive(Debug, Default)]
pub struct CircleScript {
    dump: Option<PathBuf>,
    first: Option<u64>,
    ready_since: Option<u64>,
    start: Option<u64>,
    /// The last held write: when, where, run.
    last: Option<(u64, Position, bool)>,
    next_dump: u64,
    done: bool,
}

impl CircleScript {
    pub fn from_env() -> Option<Self> {
        let v = std::env::var(ENV).ok()?;
        let v = v.trim();
        let dump = (!v.is_empty() && v != "1").then(|| PathBuf::from(v));
        if let Some(d) = &dump {
            if let Err(e) = std::fs::create_dir_all(d) {
                eprintln!("move circle: dump dir {}: {e}", d.display());
            }
        }
        eprintln!("move circle: held circle run armed, dumps {}", dump.as_ref().map_or("off".into(), |d| d.display().to_string()));
        Some(Self { dump, ..Self::default() })
    }

    /// The phase name and the held heading (unit vector) `ms` after the start; None once released.
    pub fn heading(ms: u64) -> (&'static str, Option<[f32; 2]>) {
        if ms < EAST_MS {
            let a = std::f32::consts::TAU * ms as f32 / TURN_MS;
            ("circle", Some([a.cos(), a.sin()]))
        } else if ms < WEST_MS {
            ("east", Some([1., 0.]))
        } else if ms < RELEASE_MS {
            ("reversal", Some([-1., 0.]))
        } else {
            ("release", None)
        }
    }

    /// One session tick: `focus` is the drawn (predicted) hero, `server` the confirmed point.
    pub fn tick(&mut self, now: u64, feed: &CastFeed, focus: Option<[f32; 2]>, server: Option<(u16, u16)>, moving: bool) -> Option<Circle> {
        if self.done {
            return None;
        }
        let first = *self.first.get_or_insert(now);
        let Some(start) = self.start else {
            if feed.ready() && server.is_some() && focus.is_some() {
                let since = *self.ready_since.get_or_insert(now);
                if now >= since + READY_HOLD_MS {
                    eprintln!("move circle: world ready, starting at {now} ms (server {server:?}, drawn {focus:?})");
                    self.start = Some(now);
                    self.next_dump = 0;
                }
            } else {
                self.ready_since = None;
                if now >= first + READY_TIMEOUT_MS {
                    self.done = true;
                    eprintln!("move circle: the world was not ready in {} s; leaving", READY_TIMEOUT_MS / 1000);
                    return Some(Circle::Leave);
                }
            }
            return None;
        };
        let ms = now - start;
        let (phase, heading) = Self::heading(ms);
        eprintln!("move circle: {ms} {phase} drawn {:?} server {server:?} moving {moving}", focus.map(|f| [(f[0] * 100.).round() / 100., (f[1] * 100.).round() / 100.]));
        if let Some(dir) = &self.dump {
            while self.next_dump <= ms {
                let at = self.next_dump;
                self.next_dump += DUMP_EVERY_MS;
                if DUMP_WINDOWS.iter().any(|&(a, b)| at >= a && at < b) && ms - at < DUMP_EVERY_MS {
                    feed.dump(dir.join(format!("c-{ms:05}.png")));
                }
            }
        }
        if ms >= LEAVE_MS {
            self.done = true;
            return Some(Circle::Leave);
        }
        let (Some(h), Some(f)) = (heading, focus) else { return None };
        let target = Position { x: (f[0] + h[0] * AHEAD).round() as u16, y: (f[1] + h[1] * AHEAD).round() as u16 };
        let run = true;
        let due = match self.last {
            None => true,
            Some((at, p, r)) => (r != run || p != target) && (!moving || now.saturating_sub(at) >= RESEND_MS),
        };
        if !due {
            return None;
        }
        self.last = Some((now, target, run));
        Some(Circle::Hold { target, run })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circle_holds_a_turning_cursor_then_reverses_releases_and_leaves() {
        let feed = CastFeed::default();
        feed.set_ready(true);
        let mut s = CircleScript { dump: Some(PathBuf::from("d")), ..Default::default() };
        let server = Some((100, 100));
        assert_eq!(s.tick(0, &feed, Some([100., 100.]), server, false), None);
        assert_eq!(s.tick(1500, &feed, Some([100., 100.]), server, false), None, "the ready hold ends");
        let start = 1500;
        let mut holds = Vec::new();
        let mut t = start;
        let mut left = false;
        while t < start + 20_000 && !left {
            t += 20;
            match s.tick(t, &feed, Some([100., 100.]), server, true) {
                Some(Circle::Hold { target, run }) => holds.push((t - start, target, run)),
                Some(Circle::Leave) => left = true,
                None => {}
            }
        }
        assert!(left && t - start >= LEAVE_MS && t - start < LEAVE_MS + 40, "{t}");
        // while moving, a held write at most every RESEND_MS
        assert!(holds.windows(2).all(|w| w[1].0 - w[0].0 >= RESEND_MS), "{holds:?}");
        assert!(holds.iter().all(|h| h.0 < RELEASE_MS), "nothing written after the release");
        // the circle points around the hero; the reversal points west
        assert!(holds.iter().any(|h| h.0 < EAST_MS && h.1.y < 100) && holds.iter().any(|h| h.0 < EAST_MS && h.1.y > 100));
        assert!(holds.iter().filter(|h| h.0 >= WEST_MS).all(|h| h.1 == Position { x: 94, y: 100 }));
        // dumps: every DUMP_EVERY_MS inside the windows
        let dumps = feed.take_dumps();
        let expected: usize = DUMP_WINDOWS.iter().map(|(a, b)| (b - a).div_ceil(DUMP_EVERY_MS) as usize).sum();
        assert!(dumps.len().abs_diff(expected) <= 4, "{} vs {expected}", dumps.len());
    }
}
