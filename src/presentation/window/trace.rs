//! The split of each redraw, appended to the window's present
//! trace line (`D2R_CLIENT_PRESENT_TRACE=1`, `d2r-client present: t_us= dt_us= mouse= area= world=`):
//! - `acquire_us`: draw start (after the world attach) -> swap image acquired;
//! - `world_us`: the engine world frame (`Gfx::world_frame`: unit feed, `WorldScene::frame`, its submit);
//! - `ui_us`: the UI logic and model build of the frame up to the UI encoder;
//! - `submit_us`: UI encode + `queue.submit`;
//! - `present_us`: `queue.present`;
//! - `draw_us`: the whole redraw.
//!
//! `D2R_CLIENT_EXIT_AFTER_WORLD_S=N` (measurement runs) ends the event
//! loop N seconds after the first presented frame with the world image, as a window close does.
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Clone, Copy)]
pub(super) enum Mark {
    Acquired,
    World,
    UiCustomStart,
    UiCustomEnd,
    UiOverlayDone,
    Ui,
    Submitted,
}

struct State {
    start: Instant,
    last: Option<Instant>,
    draw: Option<Instant>,
    marks: [Option<Instant>; 7],
    first_world: Option<Instant>,
}

fn state() -> Option<&'static Mutex<State>> {
    static S: OnceLock<Option<Mutex<State>>> = OnceLock::new();
    S.get_or_init(|| {
        let on = std::env::var_os("D2R_CLIENT_PRESENT_TRACE").is_some_and(|v| v != "0") || exit_after().is_some();
        on.then(|| Mutex::new(State { start: Instant::now(), last: None, draw: None, marks: [None; 7], first_world: None }))
    })
    .as_ref()
}

fn printing() -> bool {
    static P: OnceLock<bool> = OnceLock::new();
    *P.get_or_init(|| std::env::var_os("D2R_CLIENT_PRESENT_TRACE").is_some_and(|v| v != "0"))
}

fn exit_after() -> Option<f64> {
    static E: OnceLock<Option<f64>> = OnceLock::new();
    *E.get_or_init(|| std::env::var("D2R_CLIENT_EXIT_AFTER_WORLD_S").ok().and_then(|v| v.parse().ok()).filter(|s: &f64| *s > 0.))
}

/// Start of a redraw that will draw a frame.
pub(super) fn begin() {
    if let Some(s) = state() {
        let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
        s.draw = Some(Instant::now());
        s.marks = [None; 7];
    }
}

pub(super) fn mark(m: Mark) {
    if let Some(s) = state() {
        s.lock().unwrap_or_else(|e| e.into_inner()).marks[m as usize] = Some(Instant::now());
    }
}

/// After `queue.present`: records the first world frame and returns this redraw's split for the window's present
/// trace line (`PresentTrace`, empty when the trace is off).
pub(super) fn presented(world: bool) -> String {
    let Some(s) = state() else { return String::new() };
    let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if world && s.first_world.is_none() {
        s.first_world = Some(now);
        eprintln!("d2r-client present: first world frame at t_us={}", (now - s.start).as_micros());
    }
    s.last = Some(now);
    if !printing() {
        return String::new();
    }
    let us = |a: Option<Instant>, b: Option<Instant>| match (a, b) {
        (Some(a), Some(b)) if b >= a => (b - a).as_micros(),
        _ => 0,
    };
    let [acq, wor, ui_cs, ui_ce, ui_od, ui, sub] = s.marks;
    // A frame without a world frame (no host) has no World mark: its UI span starts at the acquire.
    let world_end = wor.or(acq);
    format!(
        " acquire_us={} world_us={} ui_us={} submit_us={} present_us={} draw_us={} ui_prep_us={} ui_custom_us={} ui_post_us={} ui_audio_us={}",
        us(s.draw, acq),
        us(acq, wor),
        us(world_end, ui),
        us(ui, sub),
        us(sub, Some(now)),
        us(s.draw, Some(now)),
        us(world_end, ui_cs),
        us(ui_cs, ui_ce),
        us(ui_ce, ui_od),
        us(ui_od, ui),
    )
}

/// `D2R_CLIENT_EXIT_AFTER_WORLD_S`: the measurement window after the first world frame has passed.
pub(super) fn exit_due() -> bool {
    let (Some(after), Some(s)) = (exit_after(), state()) else { return false };
    let s = s.lock().unwrap_or_else(|e| e.into_inner());
    let due = s.first_world.is_some_and(|t| t.elapsed().as_secs_f64() >= after);
    if due {
        eprintln!("d2r-client present: D2R_CLIENT_EXIT_AFTER_WORLD_S={after} reached; closing");
    }
    due
}

/// Process-relative clock of the start lines (the first call of any start line).
fn since_start_ms() -> f64 {
    static T: OnceLock<Instant> = OnceLock::new();
    T.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3
}

/// A window-thread start step (printed with the present trace on): `d2r-client start: <what> <ms> ms`.
pub(super) fn step(what: &str, t0: Instant) {
    if printing() {
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        eprintln!("d2r-client start: {what} {ms:.1} ms (start clock {:.1} ms)", since_start_ms());
    }
}

/// [`step`] only above 20 ms (per-frame call sites).
pub(super) fn step_if_slow(what: &str, t0: Instant) {
    if printing() && t0.elapsed().as_secs_f64() > 0.020 {
        step(what, t0);
    }
}

/// A redraw that ended before a present (the present trace's gaps).
pub(super) fn skipped(why: &str) {
    if printing() {
        eprintln!("d2r-client present: redraw skipped ({why}) (start clock {:.1} ms)", since_start_ms());
    }
}
