//! realm-live 1211: offline replay of a Blood Moor walk near the cottage (`d2r-client realm-replay`, a test driver).
//!
//! Open Blood Moor with seed 1555405369, place the hero beside the cottage at a fixed `0x96`
//! position, save `hut.png` (1920x1080), then replay one `fallen1`
//! through the real client pipeline: crafted legacy 1.14d bytes (`0xAC` assign, `0x67` walk across the cottage,
//! `0x6D` stop) go through `d2gs::decode_world`, `ClientWorld::apply`, `WorldFeed` and `world_feed::host_commands`
//! into the host, the same path `play` takes. Every frame is saved as `walk-<n>.png` with a fixed 1/30 s step.
//!
//! The walk is chosen from the plan collision (`walk_planner`): a start and a destination on either side of the
//! cottage whose straight line is blocked and that `monster_motion::route` routes. The stop arrives after the
//! routed length at the class speed (what a server walking that route sends). Run it once with
//! `D2R_MONSTER_ROUTE=0` (the straight line drawn before realm-live 1211) and once without.
//!
//!     d2r-client realm-replay --out <dir> [--seed 1555405369] [--at 4747,5655] [--frames 150]
//!
//! Output: `<out>/hut.png`, `<out>/walk-<n>.png`, `<out>/replay.json`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use d2r_render::locomotion::{HeroMotion, Locomotion as L};
use d2r_render::world_frame::{LocalHero, PlayerCast, WorldFrameHost, WorldKind, WorldOpenOptions};
use d2r_render::world_host::client::WorldScene;

use crate::frame_bench::{present_into, save, Grab};

const DT: f32 = 1. / 30.;
const MONSTER: u32 = 0x64;

struct Args {
    root: PathBuf,
    out: PathBuf,
    seed: u32,
    at: [f32; 2],
    frames: u32,
    class: String,
}

fn args(list: &[String]) -> Result<Args, String> {
    let mut a = Args {
        root: std::env::var_os("D2R_CLIENT_WORLD_ROOT").map_or_else(|| PathBuf::from("."), PathBuf::from),
        out: PathBuf::new(),
        seed: 1_555_405_369,
        at: [4747., 5655.],
        frames: 150,
        class: "fallen1".into(),
    };
    let mut it = list.iter();
    while let Some(k) = it.next() {
        let mut v = || it.next().cloned().ok_or(format!("{k} needs a value"));
        match k.as_str() {
            "--root" => a.root = v()?.into(),
            "--out" => a.out = v()?.into(),
            "--seed" => a.seed = v()?.trim().parse().map_err(|e| format!("--seed: {e}"))?,
            "--frames" => a.frames = v()?.trim().parse().map_err(|e| format!("--frames: {e}"))?,
            "--class" => a.class = v()?,
            "--at" => {
                let s = v()?;
                let (x, y) = s.split_once(',').ok_or("--at X,Y (act subtiles)")?;
                a.at = [x.trim().parse().map_err(|e| format!("--at: {e}"))?, y.trim().parse().map_err(|e| format!("--at: {e}"))?];
            }
            _ => return Err(format!("unknown option {k}")),
        }
    }
    if a.out.as_os_str().is_empty() {
        return Err("--out <dir> is required".into());
    }
    Ok(a)
}

pub fn run(list: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let code = match replay(list) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("realm-replay: {e}");
            1
        }
    };
    d2r_render::batch_exit::finish("REPLAY", code)
}

/// Act subtile centre to act HD.
fn hd(p: [f32; 2]) -> [f32; 2] {
    crate::world_feed::ground_hd(p)
}

/// A start and a destination across the obstacle nearest to `at`: both free, the straight line blocked, the route
/// found. Returns (from, to, routed length in subtiles, corner count).
fn pick_walk(planner: &d2r_game::click_path::WalkPlanner, at: [f32; 2], size_x: Option<i32>) -> Option<([f32; 2], [f32; 2], f32, usize)> {
    use d2r_game::path::{self, mask, UnitSize};
    let grid = &*planner.grid;
    let size = UnitSize::from_size_x(size_x.unwrap_or(2));
    let cell = |p: [f32; 2]| [(p[0].floor() as i64 - planner.origin[0]) as i32, (p[1].floor() as i64 - planner.origin[1]) as i32];
    let inside = |c: [i32; 2]| c[0] >= 0 && c[1] >= 0 && (c[0] as u32) < grid.width && (c[1] as u32) < grid.height;
    // Centroid of the blocked cells within 30 subtiles of `at`.
    let (mut sx, mut sy, mut n) = (0f32, 0f32, 0f32);
    for dy in -30..=30 {
        for dx in -30..=30 {
            let p = [at[0] + dx as f32, at[1] + dy as f32];
            let c = cell(p);
            if inside(c) && path::blocked(grid, c, UnitSize::from_size_x(1), mask::MONSTER_PATH) {
                sx += p[0];
                sy += p[1];
                n += 1.;
            }
        }
    }
    if n == 0. {
        return None;
    }
    let centre = [(sx / n).floor() + 0.5, (sy / n).floor() + 0.5];
    println!("REPLAY {n} blocked cells within 30 of {at:?}, centroid {centre:?}");
    let mut best: Option<([f32; 2], [f32; 2], f32, usize)> = None;
    for r in [8f32, 10., 12., 14., 16.] {
        for k in 0..16 {
            let ang = k as f32 * std::f32::consts::TAU / 16.;
            let d = [ang.cos() * r, ang.sin() * r];
            let from = [(centre[0] - d[0]).floor() + 0.5, (centre[1] - d[1]).floor() + 0.5];
            let to = [(centre[0] + d[0]).floor() + 0.5, (centre[1] + d[1]).floor() + 0.5];
            let (cf, ct) = (cell(from), cell(to));
            if !inside(cf) || !inside(ct) || path::blocked(grid, cf, size, mask::MONSTER_PATH) || path::blocked(grid, ct, size, mask::MONSTER_PATH) {
                continue;
            }
            if path::ray_trace(grid, cf, ct, size, mask::MONSTER_PATH).0 {
                continue;
            }
            let Some((first, corners)) = crate::monster_motion::route(planner, from, to, size_x) else { continue };
            let mut len = ((first[0] - from[0]).powi(2) + (first[1] - from[1]).powi(2)).sqrt();
            let mut prev = first;
            for p in corners.as_slice() {
                len += ((p[0] - prev[0]).powi(2) + (p[1] - prev[1]).powi(2)).sqrt();
                prev = *p;
            }
            // The most detour per straight distance shows the cottage best; ties keep the shorter radius.
            let straight = 2. * r;
            if best.as_ref().is_none_or(|b| len / straight > b.2 / ((b.1[0] - b.0[0]).hypot(b.1[1] - b.0[1])).max(1.) + 0.05) {
                best = Some((from, to, len, corners.as_slice().len()));
            }
        }
        if best.is_some() {
            break;
        }
    }
    best
}

fn le16(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}

fn bytes_assign(class: u16, at: [u16; 2]) -> Vec<u8> {
    let mut b = vec![0xAC];
    b.extend(MONSTER.to_le_bytes());
    b.extend(le16(class));
    b.extend(le16(at[0]));
    b.extend(le16(at[1]));
    b.extend([0x80, 0x0E, 0x01]); // life 128, length 14, bits: mode NU, nothing else
    b
}

/// `0x67` walk with action 1 (WL, untargeted), the destination, steps, hit 0, path type 13, base velocity
/// percent 75 and max distance 16. The replay uses path type 13 from the legacy server egress analysis.
/// The path type for this monster walk remains unknown.
fn bytes_walk(to: [u16; 2], steps: u8) -> Vec<u8> {
    let mut b = vec![0x67];
    b.extend(MONSTER.to_le_bytes());
    b.push(1);
    b.extend(le16(to[0]));
    b.extend(le16(to[1]));
    b.extend([steps, 0, 13]);
    b.extend(75i16.to_le_bytes());
    b.push(16);
    b
}

fn bytes_stop(at: [u16; 2]) -> Vec<u8> {
    let mut b = vec![0x6D];
    b.extend(MONSTER.to_le_bytes());
    b.extend(le16(at[0]));
    b.extend(le16(at[1]));
    b.push(128);
    b
}

fn replay(list: &[String]) -> Result<(), String> {
    let a = args(list)?;
    std::fs::create_dir_all(&a.out).map_err(|e| format!("{}: {e}", a.out.display()))?;
    if d2r_assets::gamefiles::init_from_env().map_err(|e| e.to_string())?.is_none() {
        d2r_assets::gamefiles::init(&d2r_assets::app_paths::cache_root()).map_err(|e| e.to_string())?;
    }
    let route_on = crate::monster_motion::route_on();
    let t0 = Instant::now();
    let grab = Rc::new(RefCell::new(Grab::default()));
    let mut present = present_into(grab.clone());
    let mut host = WorldScene::open_with_avatar(
        WorldOpenOptions { root: a.root.clone(), extent: [1920, 1080], backend: "dx12".into(), seed: a.seed, level: "1".into(), difficulty: "0".into() },
        Some(1),
    )?;
    let hero = hd([a.at[0] + 0.5, a.at[1] + 0.5]);
    let place = |host: &mut WorldScene, focus: [f32; 2]| {
        host.set_focus(focus);
        host.set_local_hero(Some(LocalHero { player: 1, class: 1, ground_hd: hero }));
        host.set_local_motion(Some(HeroMotion { mode: L::Neutral, rate: 1. }));
    };
    place(&mut host, hero);
    host.set_fixed_dt(Some(0.));
    let deadline = Instant::now() + Duration::from_secs(300);
    while !host.resident() {
        host.frame(&mut present)?;
        if Instant::now() > deadline {
            return Err("the world did not become resident in 300 s".into());
        }
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        host.frame(&mut present)?;
        match host.player_cast(PlayerCast { skill: u32::MAX, target_xz: hero }) {
            Ok(()) => break,
            Err(e) if (e.contains("loading") || e.contains("no player avatar")) && Instant::now() < deadline => {}
            Err(e) => return Err(format!("the avatar did not get ready: {e}")),
        }
    }
    let device = host.device().clone();
    for _ in 0..30 {
        place(&mut host, hero);
        host.frame(&mut present)?;
    }
    grab.borrow_mut().want = true;
    host.frame(&mut present)?;
    save(&grab, &device, &a.out.join("hut.png"))?;
    println!("REPLAY hut.png: seed {} hero act subtile {:?} (act HD {hero:?}) {:.1} s", a.seed, a.at, t0.elapsed().as_secs_f32());

    // The walk across the cottage.
    // The host loads the plan collision lazily (`walk_grid`); `walk_route` loads it (the cursor's
    // `click_end` only reads a grid that is already loaded): ask one route first.
    let at16 = [a.at[0] as u16, a.at[1] as u16];
    let _ = host.walk_route(at16, at16);
    let planner = host.walk_planner().ok_or("no plan collision (walk_planner)")?;
    println!("REPLAY planner {planner:?}");
    let files = d2r_assets::gamefiles::active().ok_or("no installed game files")?;
    let catalog = d2r_assets::monster_catalog::MonsterCatalog::load(files, d2r_assets::monster_catalog::DEFAULT_LANGUAGE);
    let entry = catalog.by_id(&a.class).ok_or(format!("{}: no monstats row", a.class))?;
    let token = entry.hd_token.clone().ok_or(format!("{}: no HD token", a.class))?;
    let class_id = entry.class.0 as u16;
    let install = host.install_monsters(&[WorldKind { monstats: a.class.clone(), hd_token: token }], 8)?;
    println!("REPLAY install {:?} withheld {:?}", install.loaded, install.withheld);

    let mut world = crate::world::ClientWorld::new("replay");
    let mut feed = crate::world_feed::WorldFeed::new();
    feed.set_planner(Some(planner.clone()));
    let mut now_ms = 0u64;
    let send = |world: &mut crate::world::ClientWorld, feed: &mut crate::world_feed::WorldFeed, bytes: &[u8], now_ms: u64| -> Result<(), String> {
        let (event, used) = d2_gs::d2gs::decode_world(bytes).map_err(|e| e.to_string())?.ok_or("short packet")?;
        if used != bytes.len() {
            return Err(format!("packet {:02x}: decoded {used} of {} bytes", bytes[0], bytes.len()));
        }
        world.apply(&event);
        feed.on_applied_event_at(&event, world, now_ms);
        Ok(())
    };
    // The class size and speed as the registry resolves them.
    let probe = bytes_assign(class_id, [a.at[0] as u16, a.at[1] as u16]);
    send(&mut world, &mut feed, &probe, now_ms)?;
    let (size_x, velocity) = world
        .monsters
        .get(d2_gs::monsters::ServerUnitId(MONSTER))
        .map(|u| (u.class.size_x, u.class.velocity))
        .ok_or("the probe assign was not registered")?;
    world = crate::world::ClientWorld::new("replay");
    feed = crate::world_feed::WorldFeed::new();
    feed.set_planner(Some(planner.clone()));
    let (from, to, routed, corners) = pick_walk(&planner, a.at, size_x).ok_or("no blocked straight walk across an obstacle near --at")?;
    let speed = crate::monster_motion::subtiles_per_second(velocity.unwrap_or(5), 75);
    let straight = (to[0] - from[0]).hypot(to[1] - from[1]);
    let walk_at = 20u32;
    let stop_at = walk_at + (routed / speed / DT).ceil() as u32;
    println!(
        "REPLAY route {} {:?}: walk {from:?} -> {to:?}, straight {straight:.1}, routed {routed:.1} subtiles ({corners} corners), size_x {size_x:?}, velocity {velocity:?} -> {speed:.2} subtiles/s, walk frame {walk_at}, stop frame {stop_at}",
        if route_on { "on" } else { "off" },
        a.class
    );
    let sub = |p: [f32; 2]| [p[0].floor() as u16, p[1].floor() as u16];
    let focus = hd([(from[0] + to[0]) / 2., (from[1] + to[1]) / 2.]);

    host.set_fixed_dt(Some(DT));
    send(&mut world, &mut feed, &bytes_assign(class_id, sub(from)), now_ms)?;
    let mut drawn_seen = 0usize;
    for i in 0..a.frames.max(stop_at + 30) {
        now_ms = (f64::from(i) * f64::from(DT) * 1000.).round() as u64;
        if i == walk_at {
            send(&mut world, &mut feed, &bytes_walk(sub(to), (routed.ceil() as u32).min(200) as u8), now_ms)?;
        }
        if i == stop_at {
            send(&mut world, &mut feed, &bytes_stop(sub(to)), now_ms)?;
        }
        feed.sync(&world.monsters, now_ms);
        let commands = feed.take_commands();
        if !commands.is_empty() {
            for c in &commands {
                if let crate::world_feed::UnitCommand::Spawn(u) | crate::world_feed::UnitCommand::Update(u) = c {
                    println!("REPLAY frame {i} t {now_ms} ms: mode {} subtile {:?} path {:?}", u.mode, u.subtile, u.path.map(|p| (p.from, p.to, p.corners.as_slice().len())));
                }
            }
            host.feed_units(crate::world_feed::host_commands(commands));
        }
        place(&mut host, focus);
        grab.borrow_mut().want = true;
        host.frame(&mut present)?;
        save(&grab, &device, &a.out.join(format!("walk-{i:04}.png")))?;
        drawn_seen = drawn_seen.max(host.unit_stage().drawn);
    }
    let summary = serde_json::json!({
        "seed": a.seed, "hero_subtile": a.at, "class": a.class, "route": route_on,
        "from": from, "to": to, "straight": straight, "routed": routed, "corners": corners,
        "speed_subtiles_per_s": speed, "walk_frame": walk_at, "stop_frame": stop_at, "dt": DT, "drawn": drawn_seen,
        "planner_origin": planner.origin, "seconds": t0.elapsed().as_secs_f32(),
    });
    std::fs::write(a.out.join("replay.json"), serde_json::to_vec_pretty(&summary).unwrap()).map_err(|e| e.to_string())?;
    println!("REPLAY done {}", summary);
    host.set_fixed_dt(None);
    std::mem::forget(host);
    Ok(())
}
