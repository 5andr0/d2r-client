//! PF2 (timing only, no behaviour change): the wall time of each step of the sound tick on the frame thread.
//! One `906 sound cost` line per wall second: tick p50 / p99 / max and the per-step mean / max of that
//! window. Off: `D2R_AUDIO_COST=0`. The tests read the cumulative totals.

use std::time::Instant;

thread_local! {
    /// (waits, ns) of the mixer lock on this thread since the last take (`lock`).
    static MIXER_WAIT: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// The mixer lock, timing the wait when another thread (the device callback's mix) holds it. A free lock costs one
/// `try_lock`.
pub(super) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::LockResult<std::sync::MutexGuard<'_, T>> {
    match m.try_lock() {
        Ok(g) => Ok(g),
        Err(std::sync::TryLockError::Poisoned(p)) => Err(p),
        Err(std::sync::TryLockError::WouldBlock) => {
            let t = Instant::now();
            let g = m.lock();
            let d = t.elapsed().as_nanos() as u64;
            MIXER_WAIT.with(|c| {
                let (n, ns) = c.get();
                c.set((n + 1, ns + d));
            });
            g
        }
    }
}

fn take_mixer_wait() -> (u64, u64) {
    MIXER_WAIT.with(|c| c.replace((0, 0)))
}

/// The timed steps of `Audio::tick` and `Audio::gameplay_tick`, in call order.
pub(super) const STEPS: [&str; 30] = [
    "options",       // live + gains + the pause hold
    "cinematic",     // sync_cinematic_audio + bestiary frame / skill
    "loads",         // poll_loads + preload
    "monsters",      // unit events: walk / attack / hit / death cues
    "ui",            // ui menu sounds
    "pressure",      // impact pressure step
    "missile_ends",  // castapi missile ends
    "due",           // pending starts / impacts / stops that are due
    "intro",         // diablo_intro_tick
    "ambience",      // level ambience
    "emitters",      // emitters
    "object_loops",
    "travel_pos",    // travel_positions
    "monster_travel",
    "shatter",       // shatter
    "music",         // music_tick
    "bestiary",      // bestiary_tick
    "cinematic_mix", // cinematic_audio_tick
    "place",         // place_update (3D gains of placed voices)
    "steam_check",   // steam_check
    "pump",          // pump (stream feed; the mix itself when the sink pulls)
    "paused_discard",// discard_gameplay_cues
    "mon_events",    // monsters(): registry events (spawn / attack / hit / death ...), nested in "monsters"
    "mon_states",    // monsters(): freeze / poison state edges, nested
    "mon_timeline",  // monsters(): each unit's HD timeline cues (footsteps, weapon, voice), nested
    "mon_neutral",   // monsters(): the neutral voice rule, nested
    "sync_load",     // a file read + decode on the frame thread (capture / offline sinks; the device sink loads off it), nested
    "start_ok",      // one start that got a voice (or a reserved loading voice), nested
    "start_refused", // one start refused by the voice cap, nested
    "start_other",   // one start that made no voice for another reason (silent row, solo, paused), nested
];

pub(super) const S_OPTIONS: usize = 0;
pub(super) const S_CINEMATIC: usize = 1;
pub(super) const S_LOADS: usize = 2;
pub(super) const S_MONSTERS: usize = 3;
pub(super) const S_UI: usize = 4;
pub(super) const S_PRESSURE: usize = 5;
pub(super) const S_MISSILE_ENDS: usize = 6;
pub(super) const S_DUE: usize = 7;
pub(super) const S_INTRO: usize = 8;
pub(super) const S_AMBIENCE: usize = 9;
pub(super) const S_EMITTERS: usize = 10;
pub(super) const S_OBJECT_LOOPS: usize = 11;
pub(super) const S_TRAVEL_POS: usize = 12;
pub(super) const S_MONSTER_TRAVEL: usize = 13;
pub(super) const S_SHATTER: usize = 14;
pub(super) const S_MUSIC: usize = 15;
pub(super) const S_BESTIARY: usize = 16;
pub(super) const S_CINEMATIC_MIX: usize = 17;
pub(super) const S_PLACE: usize = 18;
pub(super) const S_STEAM_CHECK: usize = 19;
pub(super) const S_PUMP: usize = 20;
pub(super) const S_PAUSED: usize = 21;
pub(super) const S_MON_EVENTS: usize = 22;
pub(super) const S_MON_STATES: usize = 23;
pub(super) const S_MON_TIMELINE: usize = 24;
pub(super) const S_MON_NEUTRAL: usize = 25;
pub(super) const S_SYNC_LOAD: usize = 26;
pub(super) const S_START_OK: usize = 27;
pub(super) const S_START_REFUSED: usize = 28;
pub(super) const S_START_OTHER: usize = 29;

const N: usize = STEPS.len();

/// The env switch (default on).
pub(super) fn cost_switch(v: Option<&str>) -> bool {
    !matches!(v, Some("0"))
}

#[derive(Default, Clone)]
pub(super) struct Totals {
    pub ticks: u64,
    pub ns: [u64; N],
    pub max_ns: [u64; N],
    pub tick_ns: Vec<u64>,
    /// Thread CPU cycles per tick (Windows `QueryThreadCycleTime`; empty elsewhere): far fewer cycles than the
    /// wall time means the thread waited (lock, page fault, descheduled by the host).
    pub tick_cycles: Vec<u64>,
    /// Calls per step (the nested start steps: mean cost per call).
    pub calls: [u64; N],
    /// Mixer lock waits on the frame thread: (waits, total ns, worst tick ns); per tick for the tests.
    pub lock_waits: u64,
    pub lock_wait_ns: u64,
    pub lock_wait_tick_max_ns: u64,
    pub lock_wait_tick_ns: Vec<u64>,
}

pub(super) struct Cost {
    pub on: bool,
    window: Totals,
    window_start: Option<Instant>,
    voices: u64,
    /// Every tick since the start (tests and the report).
    pub all: Totals,
    /// Nested step time (a step timed inside another) not yet taken out of the enclosing step.
    nested: u64,
    nested_mark: u64,
    cycles0: u64,
}

#[cfg(windows)]
pub(super) fn thread_cycles() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
    }
    let mut c = 0u64;
    // SAFETY: the pseudo handle of the calling thread and a valid out pointer.
    if unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) } != 0 { c } else { 0 }
}
#[cfg(not(windows))]
pub(super) fn thread_cycles() -> u64 {
    0
}

impl Cost {
    pub fn new(on: bool) -> Self {
        Cost { on, window: Totals::default(), window_start: None, voices: 0, all: Totals::default(), nested: 0, nested_mark: 0, cycles0: 0 }
    }

    fn record(&mut self, k: usize, d: u64) {
        for t in [&mut self.window, &mut self.all] {
            t.ns[k] += d;
            t.max_ns[k] = t.max_ns[k].max(d);
            t.calls[k] += 1;
        }
    }

    /// A tick begins (the top-level marks are contiguous from here).
    pub fn begin_tick(&mut self) {
        self.nested_mark = self.nested;
        if self.on {
            self.cycles0 = thread_cycles();
        }
    }

    /// Add the time since `t0` to the top-level step `k`, less the nested steps timed inside it; returns the new mark.
    #[inline]
    pub fn add(&mut self, k: usize, t0: Instant) -> Instant {
        let now = Instant::now();
        if self.on {
            let inner = self.nested - self.nested_mark;
            self.nested_mark = self.nested;
            let d = (now.duration_since(t0).as_nanos() as u64).saturating_sub(inner);
            self.record(k, d);
        }
        now
    }

    /// The start of a nested step: (time, nested total).
    #[inline]
    pub fn begin(&self) -> (Instant, u64) {
        (Instant::now(), self.nested)
    }

    /// A nested step that began at `b` ends: its own time (less steps nested inside it) goes to `k` and is taken
    /// out of the enclosing step.
    #[inline]
    pub fn add_nested(&mut self, k: usize, b: (Instant, u64)) {
        if !self.on {
            return;
        }
        let inner = self.nested - b.1;
        let d = (b.0.elapsed().as_nanos() as u64).saturating_sub(inner);
        self.record(k, d);
        self.nested += d;
    }

    /// The tick that began at `t0` ended; returns the window line once a wall second has passed.
    pub fn tick_done(&mut self, t0: Instant, voices: usize, frame: u64) -> Option<String> {
        if !self.on {
            return None;
        }
        let now = Instant::now();
        let d = now.duration_since(t0).as_nanos() as u64;
        let (waits, wait_ns) = take_mixer_wait();
        for t in [&mut self.window, &mut self.all] {
            t.lock_waits += waits;
            t.lock_wait_ns += wait_ns;
            t.lock_wait_tick_max_ns = t.lock_wait_tick_max_ns.max(wait_ns);
        }
        if cfg!(test) {
            self.all.lock_wait_tick_ns.push(wait_ns);
        }
        self.window.ticks += 1;
        self.window.tick_ns.push(d);
        self.all.ticks += 1;
        if cfg!(test) {
            // the run's distribution for the tests only (no growth in the viewer)
            self.all.tick_ns.push(d);
            self.all.tick_cycles.push(thread_cycles().saturating_sub(self.cycles0));
        }
        self.voices += voices as u64;
        let start = *self.window_start.get_or_insert(t0);
        let span = now.duration_since(start).as_secs_f64();
        if span < 1.0 {
            return None;
        }
        let w = std::mem::take(&mut self.window);
        let voices = self.voices as f64 / w.ticks.max(1) as f64;
        self.voices = 0;
        self.window_start = Some(now);
        Some(format!("906 sound cost frame {frame} window {span:.2} s: {} (voices {voices:.1}; timing only, D2R_AUDIO_COST=0 off)", summary(&w)))
    }
}

/// p-th percentile (0..=100) of `v` in ms.
pub(super) fn pct_ms(v: &[u64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_unstable();
    let i = ((p / 100.0) * (s.len() - 1) as f64).round() as usize;
    s[i.min(s.len() - 1)] as f64 / 1e6
}

/// "N ticks, tick p50 / p99 / max ms; per tick mean / max us: step a/b, ..." (steps with a mean >= 1 us, largest first).
pub(super) fn summary(t: &Totals) -> String {
    let n = t.ticks.max(1) as f64;
    let mut steps: Vec<(usize, f64)> = (0..N).map(|k| (k, t.ns[k] as f64 / n / 1e3)).filter(|(_, m)| *m >= 1.0).collect();
    steps.sort_by(|a, b| b.1.total_cmp(&a.1));
    let list: Vec<String> = steps.iter().map(|(k, m)| format!("{} {m:.0}/{:.0}", STEPS[*k], t.max_ns[*k] as f64 / 1e3)).collect();
    let per_call: Vec<String> = [S_START_OK, S_START_REFUSED, S_START_OTHER, S_SYNC_LOAD]
        .iter()
        .filter(|k| t.calls[**k] > 0)
        .map(|k| format!("{} {} x {:.0} us", STEPS[*k], t.calls[*k], t.ns[*k] as f64 / t.calls[*k] as f64 / 1e3))
        .collect();
    format!(
        "{} ticks, tick p50 {:.3} p99 {:.3} max {:.3} ms; per tick mean/max us: {}; per call: {}; mixer lock waits {} ({:.1} per tick), {:.0} us per tick mean, worst tick {:.3} ms",
        t.ticks,
        pct_ms(&t.tick_ns, 50.0),
        pct_ms(&t.tick_ns, 99.0),
        pct_ms(&t.tick_ns, 100.0),
        if list.is_empty() { "all under 1".to_owned() } else { list.join(", ") },
        if per_call.is_empty() { "none".to_owned() } else { per_call.join(", ") },
        t.lock_waits,
        t.lock_waits as f64 / n,
        t.lock_wait_ns as f64 / n / 1e3,
        t.lock_wait_tick_max_ns as f64 / 1e6
    )
}
