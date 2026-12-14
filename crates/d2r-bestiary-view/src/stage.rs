//! cinema: the Bestiary backdrop stage child of the client (`d2r-client bestiary-stage <viewer child arguments>`).
//!
//! The page's Stone floor and its live Chaos Sanctuary (`bestiary_chaos`) draw in the parent on the open world's
//! device. The viewer's stage ladder (the camp stand-in, `D2R_BESTIARY_STAGE=camp` with the legacy page, and the
//! cached Chaos ladder) is rendered by a child process (`bestiary_stage::spawn_child`): it
//! opens the stage level headless, places its camera per ladder level (`Child`), waits until the windows on
//! screen are drawn, and writes the display colour and the scene depth to the stage cache, which the page's render
//! view reads. The client parent spawns its own executable with the verb [`VERB`] in front of the viewer's child
//! arguments (`host`). This module is the child: the viewer's `headless` stage child branch (map-viewer
//! main.rs, `Child::from_env` .. `after_frame`) on the engine world host (`WorldScene::stage_parts`),
//! with the same per-frame steps (world time, fly rig step, streaming classes and ramp, `Scene::frame`, the ready
//! test) and the viewer's scene hooks of a stage child (the flame filter and the stage floor specular).
//!
//! Not in the child (viewer-only, unused by a stage run): the script's key input, the play layer, the HUD, NR, the
//! frame dumps and the report. The child runs as fast as the GPU allows (the viewer paces it to the script's fps at
//! the idle process priority the parent gives it; the client parent gives the same priority).
use std::path::{Path, PathBuf};

use d2r_render::map_viewer::{self as v, FlyCamera, FlyInput, FlyParams};
use d2r_render::world_frame::WorldOpenOptions;
use d2r_render::world_host::client::WorldScene;
use d2r_render::world_host::gameplay_nr;
use d2r_render::world_host::rig::{self, Mode, Rig};

use crate::bestiary_stage::{self as stage, Child};

/// The client's stage child verb.
pub const VERB: &str = "bestiary-stage";

/// The viewer's `--margin-s` default (the streaming horizon margin).
const MARGIN_S: f32 = 3.;
/// The viewer's generated production lead default (s).
const GENERATED_LEAD_S: f32 = 4.;

/// Parent side, once per open world: the stage child runs this executable's [`VERB`], and the camp stage opens the
/// world's own `--seed` / `--level` (the client's arguments carry none).
pub fn host(seed: u32, level: &str) {
    stage::host_verb(VERB);
    stage::host_world(seed, level);
}

/// The viewer child arguments this verb reads (the others are the viewer's own switches for a stage run: no capture,
/// headless, hidden, no dumps, NR off).
struct ChildArgs {
    root: PathBuf,
    extent: [u32; 2],
    script: PathBuf,
    max_frames: u64,
    start_map: Option<String>,
    seed: Option<u32>,
    level: Option<String>,
    stop_file: Option<PathBuf>,
    fly_near: f32,
    no_vignette: bool,
    backend: String,
}

impl ChildArgs {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut a = ChildArgs {
            root: PathBuf::from("."),
            extent: stage::STAGE_EXTENT,
            script: PathBuf::new(),
            max_frames: 9000,
            start_map: None,
            seed: None,
            level: None,
            stop_file: None,
            fly_near: v::ORIGINAL_NEAR,
            no_vignette: false,
            backend: if cfg!(windows) { "dx12" } else { "vulkan" }.into(),
        };
        let mut i = 0;
        let value = |i: usize, flag: &str| args.get(i + 1).cloned().ok_or(format!("{flag} needs a value"));
        while i < args.len() {
            let flag = args[i].as_str();
            let mut took = 1;
            match flag {
                "--root" => a.root = PathBuf::from(value(i, flag)?),
                "--extent" => {
                    let x = value(i, flag)?;
                    let (w, h) = x.split_once('x').ok_or(format!("--extent {x}: WxH"))?;
                    a.extent = [w.parse().map_err(|_| format!("--extent {x}"))?, h.parse().map_err(|_| format!("--extent {x}"))?];
                }
                "--script" => a.script = PathBuf::from(value(i, flag)?),
                "--max-frames" => a.max_frames = value(i, flag)?.parse().map_err(|_| "--max-frames: a number")?,
                "--start-map" => a.start_map = Some(value(i, flag)?),
                "--seed" => {
                    let x = value(i, flag)?;
                    let n = x.strip_prefix("0x").map_or_else(|| x.parse(), |h| u32::from_str_radix(h, 16));
                    a.seed = Some(n.map_err(|_| format!("--seed {x}"))?);
                }
                "--level" => a.level = Some(value(i, flag)?),
                "--stop-file" => a.stop_file = Some(PathBuf::from(value(i, flag)?)),
                "--fly-near" => a.fly_near = value(i, flag)?.parse().map_err(|_| "--fly-near: a number")?,
                "--backend" => a.backend = value(i, flag)?,
                "--no-vignette" => {
                    a.no_vignette = true;
                    took = 0;
                }
                // The viewer's stage-run switches with a value (fixed by the parent: their stage meaning is the
                // child's own behaviour here).
                "--output" | "--mode" | "--window" | "--dump-every" | "--nr" => {}
                "--no-capture" => took = 0,
                o => return Err(format!("unknown stage child argument {o}")),
            }
            i += 1 + took;
        }
        if a.script.as_os_str().is_empty() {
            return Err("no --script".into());
        }
        Ok(a)
    }
}

/// The child's entry: exit 0 when every level (or the orbit session) completed, 3 when it did not (the viewer's
/// stage exit codes), 2 when it could not start.
pub fn child_main(args: &[String]) -> i32 {
    match run(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("d2r-client {VERB}: {e}");
            2
        }
    }
}

/// The viewer's scene hooks of a stage child: the flame filter and the stage floor
/// specular; the rest as without a host (no actor programs, no monsters, no sounds, a start wait joins its thread).
fn install_hooks() {
    use d2r_render::world_host::scene_hooks::{install, SceneHooks, StageSpecular};
    install(SceneHooks {
        wait_tick: |_| std::thread::sleep(std::time::Duration::from_millis(2)),
        extend_catalogue_actors: |_, _| {},
        filter_particle_draws: |s, draws| stage::flames_off(s, draws),
        avatars_loaded: |_, _| {},
        stage_specular: |key, f| {
            stage::reflection_anchor()
                .and_then(|feet| crate::bestiary_stone::floor_specular_light(key()?, f, feet, None))
                .map(|light| Box::new(move |b: &mut [u8]| crate::bestiary_stone::preserve_specular_light(b, light)) as StageSpecular)
        },
        load_cows: |_| None,
        ngx_owner_on: || false,
        sr_failed: |_, _| {},
        frame_hang: || std::process::exit(3),
        orb_seed: || None,
        item_fx_frame: |_, _| {},
    });
}

fn start_pose(script: &Path) -> Result<FlyCamera, String> {
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(script).map_err(|e| format!("{}: {e}", script.display()))?)
        .map_err(|e| format!("{}: {e}", script.display()))?;
    let s = &raw["start"];
    let eye = s["eye"].as_array().filter(|e| e.len() == 3).ok_or("script: no start eye")?;
    let eye: [f32; 3] = std::array::from_fn(|i| eye[i].as_f64().unwrap_or(0.) as f32);
    Ok(FlyCamera { eye, yaw_deg: s["yaw_deg"].as_f64().unwrap_or(0.) as f32, pitch_deg: s["pitch_deg"].as_f64().unwrap_or(0.) as f32 })
}

fn run(args: &[String]) -> Result<i32, String> {
    let a = ChildArgs::parse(args)?;
    let start = start_pose(&a.script)?;
    if a.no_vignette {
        d2r_render::map_display::set_no_vignette();
    }
    install_hooks();
    let Some(mut child) = Child::from_env() else {
        return Err("not a stage child run (no stage request in the environment)".into());
    };
    let (mut seed, mut level) = (a.seed, a.level.clone());
    if let Some(m) = &a.start_map {
        crate::rof::flag(m)?;
    }
    crate::rof::fill_level(&mut seed, &mut level)?;
    let open = WorldOpenOptions {
        root: a.root.clone(),
        extent: a.extent,
        backend: a.backend.clone(),
        seed: seed.ok_or("the stage child needs --seed or --start-map")?,
        level: level.ok_or("the stage child needs --level or --start-map")?,
        difficulty: "0".into(),
    };
    println!("d2r-client {VERB}: level {} seed {:#010x} extent {:?}", open.level, open.seed, open.extent);
    // The stop file can come while the world opens (the parent closed its menu or exited during the open, which
    // takes tens of seconds); the loop only reads it per frame. New in the client (the viewer child finishes its open
    // first): the process ends at once with "not complete", so a governed GPU hold is not held by an open nobody wants.
    let opening = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    if let Some(stop) = a.stop_file.clone() {
        let opening = opening.clone();
        let _ = std::thread::Builder::new().name("Bestiary stage child stop watch".into()).spawn(move || {
            while opening.load(std::sync::atomic::Ordering::Acquire) {
                if stop.exists() {
                    println!("d2r-client {VERB}: stop requested during the world open");
                    std::process::exit(3);
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
    }
    let world = WorldScene::open(open);
    opening.store(false, std::sync::atomic::Ordering::Release);
    let mut world = world?;
    let result = stage_loop(&mut world, &mut child, &a, start);
    if let Err(e) = world.close() {
        eprintln!("d2r-client {VERB}: close: {e}");
    }
    result
}

fn stage_loop(world: &mut WorldScene, child: &mut Child, a: &ChildArgs, start: FlyCamera) -> Result<i32, String> {
    let (scene, src, rig) = world.stage_parts().ok_or("the world has no source")?;
    // The viewer's headless rig (no --play): free fly from the script's start pose.
    *rig = Rig {
        cam: start,
        mode: Mode::Fly,
        params: FlyParams::default(),
        view_distance: v::VIEW_DISTANCE,
        prev_eye: start.eye,
        velocity: [0., 0.],
        generated_lead: Some(GENERATED_LEAD_S),
        fly_min_distance: 0.,
        chase: None,
        chase_yaw: 0.,
        fly_near: a.fly_near,
        flyfeel: Default::default(),
        foot_distance: v::ORIGINAL_MODE1_DISTANCE,
        yaw_rate: 0.,
        prev_yaw: start.yaw_deg,
    };
    // Its authored cameras already sit above the floor, with a shortened near plane.
    rig.params.margin = 0.;
    let p11 = rig.frame(0.).projection[5];
    child.prime_plan_camera(&a.root, &mut rig.cam, &mut rig.prev_eye, p11).map_err(|e| e.to_string())?;
    let catalogue = src.catalogue_bounds();
    // The viewer's first_frame_shown for a stage child: streaming starts on the capture camera.
    let restored = std::mem::replace(&mut src.first_frame, false);
    if let Some(g) = src.generated.as_ref()
        && let Ok(mut p) = g.priming.lock()
    {
        *p = None;
    }
    if restored {
        src.start_ramp(0);
    }
    let dt = 1. / 60.; // the parent's script fps
    let (mut n, mut frame, mut complete) = (0u64, 0u64, false);
    let mut noop = |_: &wgpu::Device, _: &wgpu::Queue, _: &mut wgpu::CommandEncoder, _: &wgpu::Texture, _: gameplay_nr::SceneInputs<'_>| {};
    while n < a.max_frames {
        if a.stop_file.as_ref().is_some_and(|f| f.exists()) {
            println!("d2r-client {VERB}: stop requested at frame {n}");
            break;
        }
        let orbiting = child.orbiting();
        if orbiting {
            let p11 = rig.frame(0.).projection[5];
            if !child.before_orbit_frame(scene, &mut rig.cam, &mut rig.prev_eye, p11, n).map_err(|e| e.to_string())? {
                if child.orbit_disconnected() {
                    complete = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(3));
                continue;
            }
            scene.pause_clock(); // Share the stage clock across an orbit's two key-light endpoints.
        }
        frame += 1;
        scene.step_world_time(if n == 0 || orbiting { 0. } else { f64::from(dt) });
        let floor = |x: f32, z: f32| src.floor.sample(x, z);
        rig.step_with_play_focus(&FlyInput::default(), dt, &floor, false);
        let focus = rig.focus();
        src.anchor = Some([focus[0], focus[2]]);
        src.anchor_focus = None;
        let classes = rig.classes(src, rig::horizon(src, Some(&*scene), MARGIN_S));
        rig::ramp(src, scene, rig, &classes, frame);
        let f = rig.frame(if orbiting { 0. } else { n as f32 * dt });
        let fp = rig.footprint();
        scene.set_bestiary_key_off(child.needs_key_off());
        let st = scene
            .frame(src, &classes, &f, rig.focus(), &|b| v::hit(b, &fp) && v::window_in_frustum(b, &f.view, &f.projection), frame, false, gameplay_nr::Mode::Legacy, &mut noop)
            .map_err(|e| e.to_string())?;
        let ready = st.onscreen_missing == 0
            && (orbiting || src.generated.is_none() || src.uncovered(&catalogue, fp) == 0.)
            && (!orbiting || st.onscreen_parts_missing[0] == 0)
            && (!child.needs_lava() || scene.bestiary_stage_lava_drawn());
        if child.after_frame(scene, &mut rig.cam, &mut rig.prev_eye, &f, n, ready, &mut || scene.read_display()).map_err(|e| e.to_string())? {
            complete = true;
            break;
        }
        n += 1;
    }
    println!("d2r-client {VERB}: {} after {n} frames", if complete { "complete" } else { "NOT complete" });
    Ok(if complete { 0 } else { 3 })
}
