//! Hold the loading screen until the ground is ready to avoid black terrain when the world first appears.
//!
//! Before: the loading screen ended on the first world frame the present gate admitted once the spawn gate was open.
//! After the first resident frame the present gate admits any frame with a floor under the focus, and residency counts
//! only catalogued windows as missing. The screen could therefore end while on-screen windows were still being
//! produced or bound: black ground in view until they arrived.
//!
//! Now each opened world (a join, an act change) is revealed on a complete frame: the hero's floor drawn (resident),
//! the avatar drawn, no on-screen window without its terrain, no on-screen window still to come into the catalogue,
//! and the Standard models (the window props: walls, buildings, torches) of every on-screen window bound, for
//! [`STREAK`] frames in a row. Grass and foliage are reported, not awaited. A world that never completes is revealed
//! [`LIMIT_S`] after the spawn gate opened, with a log line naming what was missing. Once revealed, the world stays
//! shown while the hero walks: streaming at the edge of the view is not a loading screen, as in the original game.
//! A waypoint travel inside one world keeps its own screen (`castspawn::travel`).
//!
//! Measurement, per world: the frames held with terrain missing in view (the former rule showed them), and for
//! [`AFTER_FRAMES`] frames after the reveal the frames shown with terrain missing in view. `D2R_REVEAL_DUMP=DIR`
//! writes the first held world frame (`-held`, world image only) and the first revealed frame with the UI (`-ui`).
//!
//! AUTHORED host policy. `D2R_REVEAL_COMPLETE=0`: the former reveal (the measurement lines stay).
//!
//! The reveal also logs the whole wait of the open, from the open's start (the server's level change:
//! a join, a waypoint, a warp, a town portal) to the revealed frame: `d2r-client reload: level L shown after N ms`
//! (log only). The recorder's `tools/recorder/reload_times.py` tabulates these lines.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use d2r_render::world_frame_host::ViewPending;

/// The off switch (module note).
pub(super) const ENV: &str = "D2R_REVEAL_COMPLETE";
/// The dump directory switch (module note).
pub(super) const DUMP_ENV: &str = "D2R_REVEAL_DUMP";
/// AUTHORED safety limit after the spawn gate opened.
pub(super) const LIMIT_S: f64 = 6.0;
/// AUTHORED: complete frames in a row before the reveal (the catalogue count is published by the producer thread
/// for the latest demand, so one frame can lag the camera).
pub(super) const STREAK: u32 = 2;
/// Frames measured after the reveal.
pub(super) const AFTER_FRAMES: u32 = 240;

fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var(ENV).map_or(true, |v| v.trim() != "0"))
}

fn dump_dir() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| std::env::var_os(DUMP_ENV).filter(|v| !v.is_empty()).map(PathBuf::from)).clone()
}

/// What one presented frame of the world showed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Sample {
    /// The host's residency (floor under the hero, no catalogued on-screen hole).
    pub(super) resident: bool,
    /// The hero's avatar is drawn.
    pub(super) avatar: bool,
    pub(super) view: ViewPending,
}

impl Sample {
    /// Terrain in view is complete (the measurement's "unbuilt area in view" is its negation).
    pub(super) fn terrain_complete(&self) -> bool {
        self.resident && self.view.terrain_complete()
    }

    /// The reveal condition (module note).
    pub(super) fn complete(&self) -> bool {
        self.terrain_complete() && self.avatar && self.view.parts[0] == 0
    }

    /// What keeps this frame from the reveal (empty: complete).
    pub(super) fn holds(&self) -> String {
        let v = self.view;
        let mut h = Vec::new();
        if !self.resident {
            h.push("not resident".to_owned());
        }
        if !self.avatar {
            h.push("avatar not drawn".to_owned());
        }
        if v.holes > 0 {
            h.push(format!("{} on-screen hole(s)", v.holes));
        }
        if v.awaited > 0 {
            h.push(format!("{} on-screen window(s) to come", v.awaited));
        }
        if v.parts[0] > 0 {
            h.push(format!("models pending in {} on-screen window(s)", v.parts[0]));
        }
        h.join(", ")
    }

    fn describe(&self) -> String {
        let v = self.view;
        format!(
            "resident {}, avatar {}, on-screen holes {}, on-screen windows to come {}, models pending {}, grass pending {}, foliage pending {}",
            self.resident, self.avatar, v.holes, v.awaited, v.parts[0], v.parts[1], v.parts[2]
        )
    }
}

/// How the world was revealed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum How {
    Complete,
    TimedOut,
    Former,
}

/// The reveal state of one opened world (`WorldView`).
#[derive(Debug, Default)]
pub(super) struct Reveal {
    /// When the open of this world began (`None`: not known, no reload line).
    opened: Option<Instant>,
    /// The first frame with the spawn gate open.
    since: Option<Instant>,
    streak: u32,
    /// Frames held with terrain missing in view.
    held: u32,
    first_held: Option<Sample>,
    revealed: Option<How>,
    after: u32,
    after_incomplete: u32,
    after_worst: Sample,
    /// The last logged hold and the hold lines of this world.
    last_hold: Option<String>,
    hold_lines: u32,
}

/// Hold lines per world at most.
pub(super) const HOLD_LINES: u32 = 32;

impl Reveal {
    /// The reveal state of a world whose open began at `opened`.
    pub(super) fn opened_at(opened: Instant) -> Self {
        Self { opened: Some(opened), ..Self::default() }
    }

    pub(super) fn revealed(&self) -> bool {
        self.revealed.is_some()
    }

    pub(super) fn how(&self) -> Option<How> {
        self.revealed
    }

    /// One presented frame of the world (`level` for the log). `gate_open`: the spawn gate no longer holds the
    /// loading screen (the former reveal rule). Returns whether this frame may be shown.
    pub(super) fn frame(&mut self, level: &str, gate_open: bool, s: Sample, now: Instant) -> bool {
        self.step(level, gate_open, s, now, on(), dump_dir().as_deref())
    }

    pub(super) fn step(&mut self, level: &str, gate_open: bool, s: Sample, now: Instant, enforce: bool, dump: Option<&std::path::Path>) -> bool {
        if self.revealed.is_some() {
            self.measure_after(level, s);
            return true;
        }
        if !gate_open {
            (self.since, self.streak) = (None, 0);
            return false;
        }
        let since = *self.since.get_or_insert(now);
        self.streak = if s.complete() { self.streak + 1 } else { 0 };
        let waited = now.saturating_duration_since(since);
        if let Some(line) = self.hold_line(level, &s, waited) {
            println!("{line}");
        }
        let how = if !enforce {
            Some(How::Former)
        } else if self.streak >= STREAK {
            Some(How::Complete)
        } else if waited >= Duration::from_secs_f64(LIMIT_S) {
            Some(How::TimedOut)
        } else {
            None
        };
        if let Some(how) = how {
            self.revealed = Some(how);
            d2r_render::frame_trace::mark(format!("reveal level {level}")); // Trace mark (timing only)
            let first = self.first_held.map_or(String::new(), |f| format!("; first held frame: {}", f.describe()));
            match how {
                How::Complete => println!(
                    "d2r-client reveal: level {level} revealed on a complete frame {:.0} ms after the spawn gate opened; {} frame(s) held with terrain missing in view{first}",
                    waited.as_secs_f64() * 1e3, self.held
                ),
                How::TimedOut => println!(
                    "d2r-client reveal: level {level} revealed after the {LIMIT_S:.0} s limit although the view is not complete ({}); {} frame(s) held with terrain missing in view{first}",
                    s.describe(), self.held
                ),
                How::Former => println!(
                    "d2r-client reveal: level {level} revealed by the former rule ({ENV}=0) on a frame with {}", s.describe()
                ),
            }
            if let Some(line) = reload_line(level, self.opened, now, how) {
                println!("{line}");
            }
            let n = REVEALS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if let Some(dir) = dump {
                super::frame_dump::ask(vec![dir.join(format!("reveal-{n:02}-{level}-shown-ui.png"))]);
            }
            return true;
        }
        if !s.terrain_complete() {
            self.held += 1;
            if self.first_held.is_none() {
                self.first_held = Some(s);
                if let Some(dir) = dump {
                    let n = REVEALS.load(std::sync::atomic::Ordering::Relaxed) + 1;
                    super::frame_dump::ask(vec![dir.join(format!("reveal-{n:02}-{level}-held.png"))]);
                }
            }
        }
        false
    }

    /// A line when what holds the reveal changes (at most [`HOLD_LINES`] per world).
    fn hold_line(&mut self, level: &str, s: &Sample, waited: Duration) -> Option<String> {
        let holds = s.holds();
        if self.last_hold.as_deref() == Some(holds.as_str()) || self.hold_lines >= HOLD_LINES {
            return None;
        }
        self.hold_lines += 1;
        let line = if holds.is_empty() {
            format!("d2r-client reveal: level {level} +{:.0} ms after the spawn gate opened: complete frame", waited.as_secs_f64() * 1e3)
        } else {
            format!("d2r-client reveal: level {level} +{:.0} ms after the spawn gate opened: held by {holds}", waited.as_secs_f64() * 1e3)
        };
        self.last_hold = Some(holds);
        Some(line)
    }

    fn measure_after(&mut self, level: &str, s: Sample) {
        if self.after >= AFTER_FRAMES {
            return;
        }
        self.after += 1;
        if !s.terrain_complete() {
            self.after_incomplete += 1;
            let w = &mut self.after_worst;
            w.view.holes = w.view.holes.max(s.view.holes);
            w.view.awaited = w.view.awaited.max(s.view.awaited);
            for (a, b) in w.view.parts.iter_mut().zip(s.view.parts) {
                *a = (*a).max(b);
            }
        }
        if self.after == AFTER_FRAMES {
            println!(
                "d2r-client reveal: level {level} after the reveal ({:?}): {} of {AFTER_FRAMES} frames shown with terrain missing in view (most on-screen holes {}, most windows to come {})",
                self.revealed.unwrap_or(How::Former), self.after_incomplete, self.after_worst.view.holes, self.after_worst.view.awaited
            );
        }
    }
}

/// The reload line of a revealed world (module note), `None` without the open's start.
fn reload_line(level: &str, opened: Option<Instant>, now: Instant, how: How) -> Option<String> {
    let ms = now.saturating_duration_since(opened?).as_secs_f64() * 1e3;
    Some(format!("d2r-client reload: level {level} shown after {ms:.0} ms from the open's start ({how:?} reveal)"))
}

/// The reveals of the process, for the dump names (a level can open more than once in a session).
static REVEALS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(resident: bool, holes: usize, awaited: usize, models: usize) -> Sample {
        Sample { resident, avatar: true, view: ViewPending { holes, awaited, parts: [models, 3, 4] } }
    }

    #[test]
    fn the_reveal_waits_for_a_complete_view_and_then_stays() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut r = Reveal::default();
        // The spawn gate holds: nothing shows, the limit does not run.
        assert!(!r.step("109", false, sample(true, 0, 0, 0), at(0), true, None));
        // Resident but on-screen windows still to come into the catalogue (the Act V join): held.
        assert!(!r.step("109", true, sample(true, 0, 5, 0), at(10), true, None));
        assert!(!r.step("109", true, sample(true, 2, 0, 0), at(26), true, None));
        // Terrain complete but the props of a window pending: held, not counted as missing terrain.
        assert!(!r.step("109", true, sample(true, 0, 0, 1), at(42), true, None));
        // Grass and foliage are not awaited; two complete frames reveal.
        assert!(!r.step("109", true, sample(true, 0, 0, 0), at(58), true, None));
        assert!(r.step("109", true, sample(true, 0, 0, 0), at(74), true, None));
        assert_eq!((r.how(), r.held), (Some(How::Complete), 2));
        // Revealed: later frames with streaming holes still show (walking), and are counted.
        assert!(r.step("109", true, sample(false, 1, 0, 0), at(90), true, None));
        assert!(r.step("109", false, sample(true, 0, 0, 0), at(106), true, None));
        assert_eq!((r.after, r.after_incomplete), (2, 1));
    }

    #[test]
    fn an_incomplete_streak_restarts_and_the_avatar_is_awaited() {
        let t0 = Instant::now();
        let mut r = Reveal::default();
        assert!(!r.step("1", true, sample(true, 0, 0, 0), t0, true, None));
        assert!(!r.step("1", true, sample(true, 0, 1, 0), t0, true, None));
        assert!(!r.step("1", true, sample(true, 0, 0, 0), t0, true, None));
        let no_avatar = Sample { avatar: false, ..sample(true, 0, 0, 0) };
        assert!(!r.step("1", true, no_avatar, t0, true, None));
        assert!(!r.step("1", true, sample(true, 0, 0, 0), t0, true, None));
        assert!(r.step("1", true, sample(true, 0, 0, 0), t0, true, None));
        // A closing spawn gate before the reveal restarts the wait.
        let mut g = Reveal::default();
        assert!(!g.step("1", true, sample(true, 0, 0, 0), t0, true, None));
        assert!(!g.step("1", false, sample(true, 0, 0, 0), t0, true, None));
        assert!(!g.step("1", true, sample(true, 0, 0, 0), t0, true, None));
        assert!(g.step("1", true, sample(true, 0, 0, 0), t0, true, None));
    }

    #[test]
    fn the_hold_lines_name_what_holds_the_reveal() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut r = Reveal::default();
        assert_eq!(
            r.hold_line("74", &sample(true, 0, 0, 3), Duration::ZERO).as_deref(),
            Some("d2r-client reveal: level 74 +0 ms after the spawn gate opened: held by models pending in 3 on-screen window(s)")
        );
        assert_eq!(r.hold_line("74", &sample(true, 0, 0, 3), Duration::from_millis(16)), None, "printed on a change only");
        let no_avatar = Sample { avatar: false, ..sample(false, 1, 2, 0) };
        assert_eq!(no_avatar.holds(), "not resident, avatar not drawn, 1 on-screen hole(s), 2 on-screen window(s) to come");
        assert!(r.hold_line("74", &sample(true, 0, 0, 0), Duration::from_millis(2000)).unwrap().ends_with("+2000 ms after the spawn gate opened: complete frame"));
        // At most HOLD_LINES per world.
        let mut capped = Reveal::default();
        let lines = (0..HOLD_LINES as usize + 8).filter_map(|n| capped.hold_line("74", &sample(true, 0, 0, n + 1), Duration::ZERO)).count();
        assert_eq!(lines, HOLD_LINES as usize);
        // step logs through the hold and still reveals as before.
        let mut s = Reveal::default();
        assert!(!s.step("74", true, sample(true, 0, 0, 1), at(0), true, None));
        assert!(!s.step("74", true, sample(true, 0, 0, 0), at(16), true, None));
        assert!(s.step("74", true, sample(true, 0, 0, 0), at(32), true, None));
        assert_eq!(s.hold_lines, 2);
    }

    #[test]
    fn the_reload_line_counts_from_the_open_start() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert_eq!(
            reload_line("129", Some(t0), at(2140), How::Complete).as_deref(),
            Some("d2r-client reload: level 129 shown after 2140 ms from the open's start (Complete reveal)")
        );
        assert_eq!(reload_line("129", None, at(2140), How::Complete), None);
        // The open's start is kept through the frames before the reveal.
        let mut r = Reveal::opened_at(t0);
        assert!(!r.step("129", true, sample(true, 0, 0, 0), at(1900), true, None));
        assert!(r.step("129", true, sample(true, 0, 0, 0), at(1916), true, None));
        assert_eq!(r.opened, Some(t0));
        assert_eq!(Reveal::default().opened, None);
    }

    #[test]
    fn arcane_models_alone_can_time_out_but_completion_wins_at_the_deadline() {
        let start = Instant::now();
        let limit = start + Duration::from_secs_f64(LIMIT_S);
        let pending = sample(true, 0, 0, 1);
        let ready = sample(true, 0, 0, 0);
        for (last, expected) in [(pending, How::TimedOut), (ready, How::Complete)] {
            let mut r = Reveal::default();
            assert!(!r.step("74", true, pending, start, true, None));
            assert!(!r.step("74", true, pending, start + Duration::from_secs(2), true, None));
            assert!(!r.step("74", true, ready, limit - Duration::from_millis(1), true, None));
            assert!(r.step("74", true, last, limit, true, None));
            assert_eq!(r.how(), Some(expected));
            assert_eq!(r.held, 0);
            assert!(r.first_held.is_none());
        }
    }

    #[test]
    fn a_stuck_view_is_revealed_at_the_limit_and_the_switch_restores_the_former_rule() {
        let t0 = Instant::now();
        let mut r = Reveal::default();
        assert!(!r.step("75", true, sample(true, 1, 0, 0), t0, true, None));
        assert!(!r.step("75", true, sample(true, 1, 0, 0), t0 + Duration::from_secs_f64(LIMIT_S - 0.1), true, None));
        assert!(r.step("75", true, sample(true, 1, 0, 0), t0 + Duration::from_secs_f64(LIMIT_S), true, None));
        assert_eq!(r.how(), Some(How::TimedOut));
        let mut former = Reveal::default();
        assert!(!former.step("75", false, sample(false, 9, 9, 9), t0, false, None));
        assert!(former.step("75", true, sample(false, 9, 9, 9), t0, false, None));
        assert_eq!(former.how(), Some(How::Former));
    }
}
