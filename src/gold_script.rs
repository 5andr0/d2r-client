//! An unattended gold drop run for the GPU check of the four ground pile sizes
//! (`D2R_CLIENT_GOLD_SCRIPT`), off unless set. A test driver only, beside the cast script (`crate::cast_script`).
//!
//! `D2R_CLIENT_GOLD_SCRIPT=50,250,1000,6000` drops each listed amount through the window's own drop gold action
//! (`Action::DropGold`, 0x50 through the ui-commands guard). Between two drops the hero runs [`STEP`] subtiles east (0x03), so
//! the piles lie apart. `D2R_CLIENT_GOLD_SCRIPT_DUMP=<dir>` writes PNG frames of the presented world: `00-ready.png`
//! before the first drop, `<n>-<amount>.png` after each drop and `zz-<ms>.png` while the last pile settles. Then the run
//! sends Leave, and the window closes.
//! The run starts once the window reports the world resident and the avatar drawn (`CastFeed::ready`) for [`READY_HOLD_MS`].
//! The server places each pile and owns the gold balance; the driver decides nothing from either.
//!
//! `D2R_CLIENT_GOLD_SCRIPT_EARLY=1` (round 23, holds under 60 s): every amount drops as soon as the player is
//! placed, [`EARLY_GAP_MS`] apart and without runs (the server lays them out), before the world is ready. Once the
//! window reports it ready, frames `zz-<ms>.png` follow at [`EARLY_DUMPS_MS`], then Leave. The renderer's
//! `gold ground` lines name the pile entity of each amount when it is first placed.

use std::path::PathBuf;

use crate::casts::CastFeed;

pub const ENV: &str = "D2R_CLIENT_GOLD_SCRIPT";
pub const DUMP_ENV: &str = "D2R_CLIENT_GOLD_SCRIPT_DUMP";
const READY_HOLD_MS: u64 = 3000;
const READY_TIMEOUT_MS: u64 = 300_000;
/// From one drop to the run east, and from the run to the next drop.
const DROP_TO_RUN_MS: u64 = 1200;
const RUN_TO_DROP_MS: u64 = 1300;
/// Subtiles east between two piles.
const STEP: u16 = 3;
/// After the last drop: frames at these times, then Leave.
const SETTLE_DUMPS_MS: [u64; 3] = [800, 2000, 3500];
/// `D2R_CLIENT_GOLD_SCRIPT_SETTLE_MS=100,200,...` replaces
/// [`SETTLE_DUMPS_MS`] (frames after the last drop, ms, ascending).
pub const SETTLE_ENV: &str = "D2R_CLIENT_GOLD_SCRIPT_SETTLE_MS";
pub const EARLY_ENV: &str = "D2R_CLIENT_GOLD_SCRIPT_EARLY";
/// Early mode: between two drops.
const EARLY_GAP_MS: u64 = 400;
/// Early mode: frames after the world is ready, then Leave.
const EARLY_DUMPS_MS: [u64; 2] = [1000, 2500];
/// Early mode, round 25: `<after>:<dx>,<dy>`: after `after` drops, run by (dx, dy) subtiles from the first placed
/// position (client 0x03), wait until the server moves the player, then drop the rest there (a pile on bare ground
/// beside one in grass, same launch).
pub const EARLY_RUN_ENV: &str = "D2R_CLIENT_GOLD_SCRIPT_EARLY_RUN";
/// `D2R_CLIENT_GOLD_SCRIPT_RETURN=1`: after the settle frames the hero runs back to the first
/// drop over every pile, with Auto-Gold picking player gold (`crate::ground_pick::PICK_PLAYER_GOLD`), then
/// waits [`RETURN_HOLD_MS`] and leaves: the walk-over pickup of the realm-gold-pickup check.
pub const RETURN_ENV: &str = "D2R_CLIENT_GOLD_SCRIPT_RETURN";
const RETURN_HOLD_MS: u64 = 8000;
/// `D2R_CLIENT_GOLD_SCRIPT_EVERY_MS=<ms>`: also a frame `f-<ms since start>.png` every `ms`
/// from the start until Leave (the video of the drops and the return).
pub const EVERY_ENV: &str = "D2R_CLIENT_GOLD_SCRIPT_EVERY_MS";
/// `D2R_CLIENT_GOLD_SCRIPT_STEP=<subtiles>` replaces [`STEP`] (piles farther apart than the
/// Auto-Gold reach, so the return leg walks over them).
pub const STEP_ENV: &str = "D2R_CLIENT_GOLD_SCRIPT_STEP";
/// The return leg sends its run again this often while the hero is not back (a ground pickup's
/// interaction replaces the run on a 1.14d server).
const RETURN_RERUN_MS: u64 = 1000;
/// Early run: the longest wait for the server to move the player before the next drop.
const EARLY_RUN_WAIT_MS: u64 = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gold {
    Drop(u32),
    /// Run to a subtile (client 0x03).
    Run(u16, u16),
    /// Run back to the first drop with Auto-Gold picking player gold ([`RETURN_ENV`]).
    Return(u16, u16),
    Leave,
}

#[derive(Debug)]
pub struct GoldScript {
    amounts: Vec<u32>,
    dump: Option<PathBuf>,
    first: Option<u64>,
    ready_since: Option<u64>,
    /// The index of the next drop and when the current step began.
    at: usize,
    step_ms: u64,
    started: bool,
    /// The last drop was sent and the run east is still due.
    ran: bool,
    settle: usize,
    done: bool,
    /// Early mode (module note) and when the world was first ready in it.
    early: bool,
    ready_at: Option<u64>,
    /// Early run (after n drops, subtile offset), the first placed position, and when the run was sent.
    early_run: Option<(usize, i32, i32)>,
    origin: Option<(u16, u16)>,
    ran_at: Option<u64>,
    /// Frames after the last drop (ms; [`SETTLE_ENV`] or [`SETTLE_DUMPS_MS`]).
    settle_ms: Vec<u64>,
    /// The return leg ([`RETURN_ENV`]): on, the first drop's position, when it was sent.
    return_to_start: bool,
    first_drop: Option<(u16, u16)>,
    returned: Option<u64>,
    /// The periodic frames ([`EVERY_ENV`]): interval, start and the last frame time.
    every: Option<u64>,
    started_at: u64,
    last_every: Option<u64>,
    /// The pile spacing ([`STEP_ENV`]) and the last return run sent.
    step: u16,
    rerun: u64,
}

/// The confirmed gold on hand, logged on change while the gold script runs (the HUD /
/// inventory gold before and after each drop and pickup).
pub fn note_hud_gold(now_ms: u64, gold: Option<u32>) {
    use std::sync::{Mutex, OnceLock};
    static ON: OnceLock<bool> = OnceLock::new();
    static LAST: Mutex<Option<Option<u32>>> = Mutex::new(None);
    if !*ON.get_or_init(|| std::env::var_os(ENV).is_some()) {
        return;
    }
    let Ok(mut last) = LAST.lock() else { return };
    if *last != Some(gold) {
        eprintln!("gold script: hud gold {:?} -> {gold:?} at {now_ms} ms", last.flatten());
        *last = Some(gold);
    }
}

/// `<after>:<dx>,<dy>` of [`EARLY_RUN_ENV`].
fn parse_early_run(v: &str) -> Option<(usize, i32, i32)> {
    let (after, d) = v.trim().split_once(':')?;
    let (dx, dy) = d.split_once(',')?;
    Some((after.trim().parse().ok()?, dx.trim().parse().ok()?, dy.trim().parse().ok()?))
}

/// The ground items the renderer drew this frame (supplier key, screen rectangle),
/// logged while the gold run is on, once per change at an 8 px grid; tells a pile drawn but hidden from one not
/// drawn (round 25 gold frame).
pub fn note_drawn_ground(items: &[(u64, [f32; 4])]) {
    use std::sync::{Mutex, OnceLock};
    static ON: OnceLock<bool> = OnceLock::new();
    static LAST: Mutex<String> = Mutex::new(String::new());
    if !*ON.get_or_init(|| std::env::var_os(ENV).is_some()) {
        return;
    }
    let line = items
        .iter()
        .map(|(k, r)| format!("{k:x} [{}, {}, {}, {}]", r[0] as i32 / 8 * 8, r[1] as i32 / 8 * 8, r[2] as i32 / 8 * 8, r[3] as i32 / 8 * 8))
        .collect::<Vec<_>>()
        .join(" ");
    let Ok(mut last) = LAST.lock() else { return };
    if *last != line {
        eprintln!("gold script: drawn ground {}: {line}", items.len());
        *last = line;
    }
}

impl GoldScript {
    pub fn from_env() -> Option<Self> {
        let list = std::env::var(ENV).ok()?;
        let amounts: Vec<u32> = list.split(',').filter_map(|s| s.trim().parse().ok()).filter(|a| *a > 0).collect();
        if amounts.is_empty() {
            eprintln!("gold script: {ENV}={list:?} names no amount");
            return None;
        }
        let dump = std::env::var_os(DUMP_ENV).map(PathBuf::from);
        if let Some(d) = &dump {
            if let Err(e) = std::fs::create_dir_all(d) {
                eprintln!("gold script: dump dir {}: {e}", d.display());
            }
        }
        let early = std::env::var(EARLY_ENV).is_ok_and(|v| v.trim() == "1");
        let early_run = std::env::var(EARLY_RUN_ENV).ok().and_then(|v| parse_early_run(&v));
        eprintln!("gold script: amounts {amounts:?}, early {early}, early run {early_run:?}, dumps {}", dump.as_ref().map_or("off".into(), |d| d.display().to_string()));
        let settle_ms: Vec<u64> = std::env::var(SETTLE_ENV).ok().map(|v| v.split(',').filter_map(|s| s.trim().parse().ok()).collect()).filter(|v: &Vec<u64>| !v.is_empty()).unwrap_or_else(|| SETTLE_DUMPS_MS.to_vec());
        let return_to_start = std::env::var(RETURN_ENV).is_ok_and(|v| v.trim() == "1");
        let every = std::env::var(EVERY_ENV).ok().and_then(|v| v.trim().parse().ok()).filter(|ms: &u64| *ms > 0);
        eprintln!("gold script: return leg {return_to_start}, frames every {every:?} ms");
        let step = std::env::var(STEP_ENV).ok().and_then(|v| v.trim().parse().ok()).filter(|s: &u16| *s > 0).unwrap_or(STEP);
        Some(Self { early, early_run, settle_ms, return_to_start, every, step, ..Self::new(amounts, dump) })
    }

    fn new(amounts: Vec<u32>, dump: Option<PathBuf>) -> Self {
        Self { amounts, dump, first: None, ready_since: None, at: 0, step_ms: 0, started: false, ran: true, settle: 0, done: false, early: false, ready_at: None, early_run: None, origin: None, ran_at: None, settle_ms: SETTLE_DUMPS_MS.to_vec(), return_to_start: false, first_drop: None, returned: None, every: None, started_at: 0, last_every: None, step: STEP, rerun: 0 }
    }

    fn frame(&self, feed: &CastFeed, name: String) {
        if let Some(d) = &self.dump {
            feed.dump(d.join(name));
        }
    }

    pub fn tick(&mut self, now: u64, feed: &CastFeed, position: Option<(u16, u16)>) -> Option<Gold> {
        if self.done {
            return None;
        }
        let first = *self.first.get_or_insert(now);
        if self.early {
            return self.tick_early(now, first, feed, position);
        }
        if !self.started {
            if feed.ready() && position.is_some() {
                let since = *self.ready_since.get_or_insert(now);
                if now >= since + READY_HOLD_MS {
                    eprintln!("gold script: world ready, starting at {now} ms (position {position:?})");
                    self.frame(feed, "00-ready.png".into());
                    self.started = true;
                    self.step_ms = now;
                    self.started_at = now;
                }
            } else {
                self.ready_since = None;
                if now >= first + READY_TIMEOUT_MS {
                    eprintln!("gold script: the world was not ready in {} s; leaving", READY_TIMEOUT_MS / 1000);
                    self.done = true;
                    return Some(Gold::Leave);
                }
            }
            return None;
        }
        if let Some(every) = self.every {
            if self.last_every.is_none_or(|t| now >= t + every) {
                self.last_every = Some(now);
                self.frame(feed, format!("f-{:06}.png", now - self.started_at));
            }
        }
        if self.at >= self.amounts.len() {
            if let Some(sent) = self.returned {
                if now < sent + RETURN_HOLD_MS {
                    let target = self.first_drop?;
                    if position.is_some_and(|p| p != target) && now >= self.rerun + RETURN_RERUN_MS {
                        self.rerun = now;
                        return Some(Gold::Return(target.0, target.1));
                    }
                    return None;
                }
                eprintln!("gold script: return leg done, leaving");
                self.done = true;
                return Some(Gold::Leave);
            }
            let Some(&due) = self.settle_ms.get(self.settle) else {
                if self.return_to_start {
                    if let Some((x, y)) = self.first_drop {
                        self.returned = Some(now);
                        self.rerun = now;
                        return Some(Gold::Return(x, y));
                    }
                }
                eprintln!("gold script: done, leaving");
                self.done = true;
                return Some(Gold::Leave);
            };
            if now >= self.step_ms + due {
                self.frame(feed, format!("zz-{due:05}.png"));
                self.settle += 1;
            }
            return None;
        }
        if !self.ran {
            if now < self.step_ms + DROP_TO_RUN_MS {
                return None;
            }
            self.ran = true;
            self.step_ms = now;
            let amount = self.amounts[self.at - 1];
            self.frame(feed, format!("{}-{amount}.png", self.at));
            let (x, y) = position?;
            return Some(Gold::Run(x.saturating_add(self.step), y));
        }
        if self.at > 0 && now < self.step_ms + RUN_TO_DROP_MS {
            return None;
        }
        let amount = self.amounts[self.at];
        if self.at == 0 {
            self.first_drop = position;
        }
        self.at += 1;
        self.step_ms = now;
        // The last pile gets no run: its frames come from the settle dumps.
        self.ran = self.at >= self.amounts.len();
        Some(Gold::Drop(amount))
    }

    fn tick_early(&mut self, now: u64, first: u64, feed: &CastFeed, position: Option<(u16, u16)>) -> Option<Gold> {
        if self.at < self.amounts.len() {
            // A join reports (0, 0) before the server places the player (gold3: the 50 drop went out at 158 ms and
            // never reached the ground).
            let placed = position.filter(|&p| p != (0, 0))?;
            let origin = *self.origin.get_or_insert(placed);
            if self.at > 0 && now < self.step_ms + EARLY_GAP_MS {
                return None;
            }
            if let Some((after, dx, dy)) = self.early_run.filter(|r| r.0 == self.at) {
                match self.ran_at {
                    None => {
                        let to = ((i32::from(origin.0) + dx).clamp(0, 0xffff) as u16, (i32::from(origin.1) + dy).clamp(0, 0xffff) as u16);
                        eprintln!("gold script: early run after {after} drops from {origin:?} to {to:?} at {now} ms");
                        self.ran_at = Some(now);
                        return Some(Gold::Run(to.0, to.1));
                    }
                    Some(t) if placed == origin && now < t + EARLY_RUN_WAIT_MS => return None,
                    Some(t) if now < t + EARLY_GAP_MS * 3 => return None,
                    Some(_) => {
                        eprintln!("gold script: early run arrived at {placed:?} ({now} ms)");
                        self.early_run = None;
                    }
                }
            }
            let amount = self.amounts[self.at];
            eprintln!("gold script: early drop {amount} at {now} ms (position {position:?}, world ready {})", feed.ready());
            self.at += 1;
            self.step_ms = now;
            return Some(Gold::Drop(amount));
        }
        let Some(ready_at) = self.ready_at.or_else(|| feed.ready().then_some(now)) else {
            if now >= first + READY_TIMEOUT_MS {
                eprintln!("gold script: the world was not ready in {} s; leaving", READY_TIMEOUT_MS / 1000);
                self.done = true;
                return Some(Gold::Leave);
            }
            return None;
        };
        if self.ready_at.is_none() {
            eprintln!("gold script: world ready at {now} ms");
            self.ready_at = Some(ready_at);
        }
        let Some(&due) = EARLY_DUMPS_MS.get(self.settle) else {
            eprintln!("gold script: done, leaving");
            self.done = true;
            return Some(Gold::Leave);
        };
        if now >= ready_at + due {
            self.frame(feed, format!("zz-{due:05}.png"));
            self.settle += 1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_gold_script_drops_runs_dumps_and_leaves() {
        let feed = CastFeed::default();
        let mut s = GoldScript::new(vec![50, 250], Some(PathBuf::from("d")));
        let at = Some((100, 200));
        assert_eq!(s.tick(0, &feed, at), None, "the world is not ready");
        feed.set_ready(true);
        assert_eq!(s.tick(10, &feed, at), None);
        assert_eq!(s.tick(3010, &feed, at), None, "the ready hold ends: the start frame");
        assert_eq!(feed.take_dumps(), vec![PathBuf::from("d").join("00-ready.png")]);
        assert_eq!(s.tick(3020, &feed, at), Some(Gold::Drop(50)));
        assert_eq!(s.tick(3100, &feed, at), None);
        assert_eq!(s.tick(4300, &feed, at), Some(Gold::Run(103, 200)));
        assert_eq!(feed.take_dumps(), vec![PathBuf::from("d").join("1-50.png")]);
        assert_eq!(s.tick(5000, &feed, at), None);
        assert_eq!(s.tick(5700, &feed, at), Some(Gold::Drop(250)));
        assert!(feed.take_dumps().is_empty(), "the last pile's frames are the settle dumps");
        let mut t = 5700;
        let mut leave = None;
        while leave.is_none() && t < 20_000 {
            t += 100;
            leave = s.tick(t, &feed, at);
        }
        assert_eq!(leave, Some(Gold::Leave));
        assert_eq!(feed.take_dumps().len(), SETTLE_DUMPS_MS.len());
        assert_eq!(s.tick(t + 100, &feed, at), None, "done");
    }

    /// The return leg runs back to the first drop after the settle frames, holds, then leaves; the
    /// periodic frames cover the whole run.
    #[test]
    fn realm_live_gold_script_returns_over_the_piles() {
        let feed = CastFeed::default();
        let mut s = GoldScript { return_to_start: true, every: Some(500), ..GoldScript::new(vec![50, 250], Some(PathBuf::from("d"))) };
        feed.set_ready(true);
        assert_eq!(s.tick(0, &feed, Some((100, 200))), None);
        assert_eq!(s.tick(3000, &feed, Some((100, 200))), None);
        assert_eq!(s.tick(3010, &feed, Some((100, 200))), Some(Gold::Drop(50)));
        assert_eq!(s.tick(4300, &feed, Some((100, 200))), Some(Gold::Run(103, 200)));
        assert_eq!(s.tick(5700, &feed, Some((103, 200))), Some(Gold::Drop(250)));
        let mut t = 5700;
        let mut step = None;
        while step.is_none() && t < 20_000 {
            t += 100;
            step = s.tick(t, &feed, Some((103, 200)));
        }
        assert_eq!(step, Some(Gold::Return(100, 200)), "back to the first drop");
        let returned = t;
        assert_eq!(s.tick(returned + 500, &feed, Some((103, 200))), None, "one run per second");
        assert_eq!(
            s.tick(returned + RETURN_RERUN_MS, &feed, Some((102, 200))),
            Some(Gold::Return(100, 200)),
            "a pickup replaced the run: run again"
        );
        t = returned + RETURN_RERUN_MS;
        while step != Some(Gold::Leave) && t < 40_000 {
            t += 100;
            step = s.tick(t, &feed, Some((100, 200)));
        }
        assert_eq!(step, Some(Gold::Leave));
        assert!(t >= returned + RETURN_HOLD_MS, "holds for the pickups");
        let dumps = feed.take_dumps();
        let periodic = dumps.iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("f-"))).count();
        assert!(periodic as u64 >= (t - 5700) / 500, "a frame every 500 ms: {periodic} of {dumps:?}");
        assert!(dumps.contains(&PathBuf::from("d").join("f-000010.png")), "the first frame with the first drop");
    }

    /// A wider pile spacing (`D2R_CLIENT_GOLD_SCRIPT_STEP`) puts the piles beyond the
    /// Auto-Gold reach.
    #[test]
    fn realm_live_gold_script_spaces_the_piles() {
        let feed = CastFeed::default();
        let mut s = GoldScript { step: 8, ..GoldScript::new(vec![50, 250], None) };
        feed.set_ready(true);
        assert_eq!(s.tick(0, &feed, Some((100, 200))), None);
        assert_eq!(s.tick(3000, &feed, Some((100, 200))), None);
        assert_eq!(s.tick(3010, &feed, Some((100, 200))), Some(Gold::Drop(50)));
        assert_eq!(s.tick(4300, &feed, Some((100, 200))), Some(Gold::Run(108, 200)));
    }

    #[test]
    fn wire_gold_script_early_run_between_drops() {
        assert_eq!(parse_early_run("1:-7,-5"), Some((1, -7, -5)));
        assert_eq!(parse_early_run("x"), None);
        let feed = CastFeed::default();
        let mut s = GoldScript { early: true, early_run: Some((1, -7, -5)), ..GoldScript::new(vec![50, 1000], None) };
        let start = Some((100, 200));
        assert_eq!(s.tick(0, &feed, start), Some(Gold::Drop(50)));
        assert_eq!(s.tick(500, &feed, start), Some(Gold::Run(93, 195)), "the run follows the first drop");
        assert_eq!(s.tick(900, &feed, start), None, "waits for the server to move the player");
        let moved = Some((94, 196));
        assert_eq!(s.tick(1000, &feed, moved), None, "settles after the run");
        assert_eq!(s.tick(1800, &feed, moved), Some(Gold::Drop(1000)), "the second pile at the new place");
    }

    #[test]
    fn wire_gold_script_early_drops_before_ready() {
        let feed = CastFeed::default();
        let mut s = GoldScript { early: true, ..GoldScript::new(vec![50, 250], Some(PathBuf::from("d"))) };
        assert_eq!(s.tick(0, &feed, None), None, "no player position yet");
        assert_eq!(s.tick(5, &feed, Some((0, 0))), None, "not placed yet");
        assert_eq!(s.tick(10, &feed, Some((1, 2))), Some(Gold::Drop(50)), "dropped before the world is ready");
        assert_eq!(s.tick(300, &feed, Some((1, 2))), None);
        assert_eq!(s.tick(410, &feed, Some((1, 2))), Some(Gold::Drop(250)));
        assert_eq!(s.tick(5000, &feed, Some((1, 2))), None, "waits for the world");
        feed.set_ready(true);
        assert_eq!(s.tick(6000, &feed, Some((1, 2))), None);
        assert_eq!(s.tick(7000, &feed, Some((1, 2))), None);
        assert_eq!(feed.take_dumps(), vec![PathBuf::from("d").join("zz-01000.png")]);
        assert_eq!(s.tick(8500, &feed, Some((1, 2))), None);
        assert_eq!(s.tick(8600, &feed, Some((1, 2))), Some(Gold::Leave));
        assert_eq!(feed.take_dumps(), vec![PathBuf::from("d").join("zz-02500.png")]);
    }
}
