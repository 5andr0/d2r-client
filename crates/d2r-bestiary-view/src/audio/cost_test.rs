//! cost (PF2 event flood, timing only): the sound tick's frame-thread cost against a crowd event stream.
//! One test, all cases in one launch: an empty scene, 64 walking Hell Bovines, 64 under attack (Teeth hits, deaths
//! and respawns through the unit registry, the real event path), and the same fight paced at 60 Hz while another
//! thread renders the mix in 10 ms blocks like the device callback. Writes `sound-cost.txt` to the temp
//! directory. Fails without an installed game. Timing only: the asserts check the harness, not a budget.

use super::cost::{pct_ms, summary, Totals};
use super::monster_tests::{serial, HISTORY, OUTCOMES};
use super::*;
use d2r_render::map_units::{with_units, UnitKind};
use std::sync::atomic::{AtomicBool, Ordering};

const PLAYER: [f32; 3] = [1000.0, 0.0, 1000.0];
const COWS: usize = 64;

struct Case {
    label: &'static str,
    totals: Totals,
    starts: usize,
    refused: usize,
    render: Option<(Vec<u64>, Vec<u64>)>,
}

/// Spawn `n` cows on rings around the player; returns their ids.
fn spawn(n: usize) -> Vec<u64> {
    with_units(|r| {
        let k = r.add_kind(UnitKind::hell_bovine());
        (0..n)
            .map(|i| {
                let a = i as f32 * 2.399; // golden angle: spread around the player
                let d = 6.0 + (i % 8) as f32 * 3.0;
                let id = r.spawn(k, [PLAYER[0] + d * a.cos(), 0.0, PLAYER[2] + d * a.sin()], a);
                if let Some(u) = r.unit_mut(id) {
                    u.hp = 3;
                    u.hp256 = 3 << 8;
                }
                id
            })
            .collect()
    })
}

/// One frame of the crowd: walkers move on their ring; with `fight`, two Teeth hits per 1/6 s on rotating cows, the
/// dead are replaced after 3 s (the live count stays at 64).
fn step(cows: &mut Vec<u64>, frame: usize, dt: f32, fight: bool, dead: &mut Vec<(usize, u64)>) {
    with_units(|r| {
        for (i, id) in cows.iter().enumerate() {
            if let Some(u) = r.unit_mut(*id) {
                if u.mode == d2r_render::map_units::UnitMode::Walk {
                    let a = (frame as f32 * dt * 0.3) + i as f32;
                    u.pos[0] += a.cos() * 2.0 * dt;
                    u.pos[2] += a.sin() * 2.0 * dt;
                }
            }
        }
        if fight && frame % 10 == 0 {
            for j in 0..2 {
                let i = (frame / 10 * 2 + j) * 7 % cows.len();
                let id = cows[i];
                if r.unit_mut(id).is_some_and(|u| u.hp > 0) {
                    let hit = r.damage(id, 1, "Teeth", Some("teeth"));
                    let _ = hit;
                    if r.unit_mut(id).is_some_and(|u| u.hp <= 0) {
                        dead.push((frame, id));
                    }
                }
            }
        }
        let k = 0usize;
        let due: Vec<(usize, u64)> = dead.iter().copied().filter(|(f, _)| frame >= f + (3.0 / dt) as usize).collect();
        dead.retain(|(f, _)| frame < f + (3.0 / dt) as usize);
        for (_, id) in due {
            r.remove(id);
            let a = id as f32 * 2.399;
            let nid = r.spawn(k, [PLAYER[0] + 9.0 * a.cos(), 0.0, PLAYER[2] + 9.0 * a.sin()], a);
            if let Some(u) = r.unit_mut(nid) {
                u.hp = 3;
                u.hp256 = 3 << 8;
            }
            if let Some(slot) = cows.iter_mut().find(|c| **c == id) {
                *slot = nid;
            }
        }
        r.advance(dt);
    });
}

type Render = Arc<Mutex<(Vec<u64>, Vec<u64>)>>;

fn run(a: &mut Audio, label: &'static str, cows: usize, fight: bool, frames: usize, render: &Render) -> Case {
    with_units(|r| *r = d2r_render::map_units::UnitRegistry::new());
    a.unit_cursor = 0;
    HISTORY.lock().unwrap().clear();
    let mut ids = spawn(cows);
    let mut dead = Vec::new();
    let dt = 1.0f32 / 60.0;
    let paced = |t0: std::time::Instant, k: usize| {
        let due = t0 + std::time::Duration::from_secs_f64(k as f64 / 60.0);
        if let Some(w) = due.checked_duration_since(std::time::Instant::now()) {
            std::thread::sleep(w);
        }
    };
    // Warm-up: 3 s (first-use loads of the variants, monster table reads) are not measured.
    let t0 = std::time::Instant::now();
    for f in 0..180 {
        step(&mut ids, f, dt, fight, &mut dead);
        a.tick(PLAYER, dt);
        paced(t0, f + 1);
    }
    let outcomes0 = OUTCOMES.lock().unwrap().len();
    let before = a.cost.all.clone();
    *render.lock().unwrap() = Default::default();
    let t0 = std::time::Instant::now();
    for f in 180..(180 + frames) {
        step(&mut ids, f, dt, fight, &mut dead);
        a.tick(PLAYER, dt);
        paced(t0, f - 179);
    }
    let rs = std::mem::take(&mut *render.lock().unwrap());
    let after = a.cost.all.clone();
    let mut totals = Totals {
        ticks: after.ticks - before.ticks,
        tick_ns: after.tick_ns[before.tick_ns.len()..].to_vec(),
        tick_cycles: after.tick_cycles[before.tick_cycles.len()..].to_vec(),
        lock_wait_tick_ns: after.lock_wait_tick_ns[before.lock_wait_tick_ns.len()..].to_vec(),
        lock_waits: after.lock_waits - before.lock_waits,
        lock_wait_ns: after.lock_wait_ns - before.lock_wait_ns,
        ..Default::default()
    };
    totals.lock_wait_tick_max_ns = totals.lock_wait_tick_ns.iter().copied().max().unwrap_or(0);
    for k in 0..totals.ns.len() {
        totals.ns[k] = after.ns[k] - before.ns[k];
        totals.calls[k] = after.calls[k] - before.calls[k];
        totals.max_ns[k] = after.max_ns[k]; // run maximum (includes the warm-up's; the report says so)
    }
    let o = OUTCOMES.lock().unwrap();
    let new = &o[outcomes0..];
    let case = Case { label, totals, starts: new.iter().filter(|x| x.2.is_some()).count(), refused: new.iter().filter(|x| x.2.is_none()).count(), render: Some(rs) };
    drop(o);
    with_units(|r| *r = d2r_render::map_units::UnitRegistry::new());
    // Let the voices end before the next case.
    let t0 = std::time::Instant::now();
    for k in 0..240 {
        a.tick(PLAYER, dt);
        paced(t0, k + 1);
    }
    case
}

/// Thread cycles per ms of this host (a 100 ms spin).
fn cycles_per_ms() -> f64 {
    let (t, c) = (std::time::Instant::now(), super::cost::thread_cycles());
    let mut x = 0u64;
    while t.elapsed().as_millis() < 100 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
    }
    std::hint::black_box(x);
    (super::cost::thread_cycles() - c) as f64 / t.elapsed().as_secs_f64() / 1e3
}

#[test]
fn cost_crowd_tick_cost() {
    let _serial = serial();
    d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("no installed game: {}", e.0));
    let mut a = Audio::open(Kind::Pull).unwrap_or_else(|e| panic!("open: {e}"));
    a.sink = Sink::Thread; // the tick only pumps streams; the mix runs where the device callback would
    a.cost.on = true;
    let cpm = cycles_per_ms();
    // Device stand-in for every case: renders 10 ms blocks every 10 ms under the mixer lock; records its lock wait
    // and mix hold.
    let mixer = a.mixer.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let render: Render = Arc::new(Mutex::new(Default::default()));
    let (s2, r2) = (stop.clone(), render.clone());
    let thread = std::thread::spawn(move || {
        let block = (CAPTURE_RATE / 100) as usize;
        let mut out = vec![0.0f32; block * 2];
        let start = std::time::Instant::now();
        let mut n = 0u32;
        while !s2.load(Ordering::Relaxed) {
            let t = std::time::Instant::now();
            if let Ok(mut m) = mixer.lock() {
                let got = std::time::Instant::now();
                m.render_device(&mut out, 2);
                let hold = got.elapsed().as_nanos() as u64;
                drop(m);
                let mut r = r2.lock().unwrap();
                r.0.push(got.duration_since(t).as_nanos() as u64);
                r.1.push(hold);
            }
            n += 1;
            let due = start + std::time::Duration::from_millis(10 * n as u64);
            if let Some(w) = due.checked_duration_since(std::time::Instant::now()) {
                std::thread::sleep(w);
            }
        }
    });
    let mut cases = Vec::new();
    cases.push(run(&mut a, "empty scene", 0, false, 300, &render));
    // Priming (not reported): the first-use loads of the crowd's variants happen here, not in the A/B below.
    run(&mut a, "priming", COWS, true, 900, &render);
    for clone in [false, true, false] {
        a.timeline_clone_test = clone;
        let again = clone == false && cases.len() > 3;
        let tag = |s: &'static str, n: &'static str, r: &'static str| if clone { n } else if again { r } else { s };
        cases.push(run(&mut a, tag("64 walking", "64 walking, OLD timeline clone", "64 walking (repeat)"), COWS, false, 600, &render));
        cases.push(run(&mut a, tag("64 under Teeth attack", "64 under Teeth attack, OLD timeline clone", "64 under Teeth attack (repeat)"), COWS, true, 600, &render));
    }
    a.timeline_clone_test = false;
    stop.store(true, Ordering::Relaxed);
    thread.join().unwrap();

    let mut text = format!("cost crowd tick cost (CPU test, 60 Hz paced, mix on a device-like thread; frame-thread time of Audio::tick; step max = run maximum incl. warm-up; host cycles/ms {cpm:.0})\n");
    for c in &cases {
        let cpu: Vec<u64> = c.totals.tick_cycles.iter().map(|x| (*x as f64 / cpm * 1e6) as u64).collect();
        text += &format!(
            "- {}: {}; mixer wait per tick p99 {:.3} ms; tick CPU p50 {:.3} p99 {:.3} max {:.3} ms; starts {} ({:.1}/s), refused by the cap {} ({:.1}/s)\n",
            c.label,
            summary(&c.totals),
            pct_ms(&c.totals.lock_wait_tick_ns, 99.0),
            pct_ms(&cpu, 50.0),
            pct_ms(&cpu, 99.0),
            pct_ms(&cpu, 100.0),
            c.starts,
            c.starts as f64 / (c.totals.ticks as f64 / 60.0),
            c.refused,
            c.refused as f64 / (c.totals.ticks as f64 / 60.0)
        );
        if let Some((w, h)) = &c.render {
            text += &format!(
                "  device-like render, {} blocks of 10 ms: lock wait p50 {:.3} p99 {:.3} max {:.3} ms; mix hold p50 {:.3} p99 {:.3} max {:.3} ms\n",
                h.len(),
                pct_ms(w, 50.0),
                pct_ms(w, 99.0),
                pct_ms(w, 100.0),
                pct_ms(h, 50.0),
                pct_ms(h, 99.0),
                pct_ms(h, 100.0)
            );
        }
    }
    eprintln!("{text}");
    let path = std::env::temp_dir().join("sound-cost.txt");
    std::fs::write(&path, &text).unwrap();
    eprintln!("written {}", path.display());
    for c in &cases {
        assert!(c.totals.ticks >= 300, "{}: {} ticks", c.label, c.totals.ticks);
    }
    assert!(cases[1].starts > 0, "the walking crowd started footstep voices");
    assert!(cases[2].starts > 0, "the fight started voices");
}
