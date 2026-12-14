//! d2r-stage-server: the stand-in 1.14d game server of the offline effect stage (fx-stage), a dev tool.
//!
//! ```text
//! d2r-stage-server --scene SCENE.json [--out DIR] [--names FILE | --tables DIR] [--anchor X,Y] [--seed N]
//!                  [--port N] [--control-port N] [--accept-timeout SECONDS] [--lifeline]
//! d2r-stage-server --check SCENE.json [--names FILE | --tables DIR]
//! ```
//!
//! It listens on two loopback sockets, prints `STAGE-SERVER listening game <addr> control <addr>`, and serves one
//! client: `d2r-client stage` connects the control channel (`d2r_stage_scene::control`) and then its normal game
//! session, and the server writes the scene as the 1.14d server messages a game would send (`wire`, encoded with
//! d2-gs's server direction). The client exe never links that direction: this tool is its own Cargo workspace.
//!
//! Normally `d2r-client stage` spawns it (`--port 0 --lifeline`, the names file and the anchor it computed) and stops
//! it when the run ends. Run on its own, it needs the anchor (the scene's or `--anchor`) and, for scenes that use
//! table names or no `act`, the tables (`--tables` with the four excel TSV files, or `--names`).
//! Exit 0 when every frame was recorded, 1 on a failed run, 2 on bad arguments, 3 when the spawning client vanished.

mod link;
mod server;
mod wire;

use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use d2r_stage_scene::control::{listening_line, Down};
use d2r_stage_scene::scene::{Names, NoNames, Scene};
use d2r_stage_scene::tables::Tables;

const USAGE: &str = "usage: d2r-stage-server --scene SCENE.json [--out DIR] [--names FILE | --tables DIR] [--anchor X,Y] [--seed N] \
[--port N] [--control-port N] [--accept-timeout SECONDS] [--lifeline]\n       d2r-stage-server --check SCENE.json [--names FILE | --tables DIR]";

#[derive(Debug, Default, PartialEq)]
struct Args {
    scene: Option<PathBuf>,
    check: bool,
    out: Option<PathBuf>,
    names: Option<PathBuf>,
    tables: Option<PathBuf>,
    anchor: Option<[i32; 2]>,
    seed: Option<u32>,
    port: u16,
    control_port: u16,
    accept_timeout: u64,
    lifeline: bool,
}

/// A number in decimal or with a 0x prefix.
fn number(s: &str) -> Option<u64> {
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut a = Args { accept_timeout: 120, ..Args::default() };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |what: &str| it.next().cloned().ok_or_else(|| format!("{arg} needs {what}"));
        match arg.as_str() {
            "--scene" => a.scene = Some(PathBuf::from(value("a scene file")?)),
            "--check" => {
                a.check = true;
                a.scene = Some(PathBuf::from(value("a scene file")?));
            }
            "--out" => a.out = Some(PathBuf::from(value("a folder")?)),
            "--names" => a.names = Some(PathBuf::from(value("a names file")?)),
            "--tables" => a.tables = Some(PathBuf::from(value("a folder")?)),
            "--anchor" => {
                let v = value("X,Y")?;
                let p: Vec<i32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                a.anchor = Some(<[i32; 2]>::try_from(p).map_err(|_| format!("--anchor {v}: expected X,Y"))?);
            }
            "--seed" => {
                let v = value("a number")?;
                a.seed = Some(number(&v).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| format!("--seed {v}: not a 32-bit number"))?);
            }
            "--port" | "--control-port" => {
                let v = value("a port")?;
                let p = v.parse().map_err(|_| format!("{arg} {v}: not a port"))?;
                if arg == "--port" { a.port = p } else { a.control_port = p }
            }
            "--accept-timeout" => {
                let v = value("seconds")?;
                a.accept_timeout = v.parse().map_err(|_| format!("--accept-timeout {v}: not a number of seconds"))?;
            }
            "--lifeline" => a.lifeline = true,
            "--help" | "-h" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if a.scene.is_none() {
        return Err(USAGE.into());
    }
    if a.names.is_some() && a.tables.is_some() {
        return Err("give --names or --tables, not both".into());
    }
    Ok(a)
}

/// The scene with the overrides; the names it was resolved with are reported.
fn load_scene(a: &Args) -> Result<Scene, String> {
    let path = a.scene.as_deref().unwrap_or(Path::new(""));
    let names: Box<dyn Names> = match (&a.names, &a.tables) {
        (Some(f), _) => Box::new(Tables::from_json(&std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?).map_err(|e| format!("{}: {e}", f.display()))?),
        (_, Some(d)) => Box::new(Tables::read_dir(d)?),
        _ => Box::new(NoNames),
    };
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let no_tables = a.names.is_none() && a.tables.is_none();
    let mut scene = Scene::parse(&text, names.as_ref()).map_err(|e| {
        let hint = if no_tables && e.contains("no row named") { " (no --names or --tables given: only numeric ids resolve)" } else { "" };
        format!("{}: {e}{hint}", path.display())
    })?;
    if let Some(seed) = a.seed {
        scene.seed = seed;
    }
    if let Some(anchor) = a.anchor {
        scene.anchor = Some(anchor);
    }
    Ok(scene)
}

/// The same folder (both exist when the client hands its run folder over).
fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn run(a: &Args) -> Result<String, String> {
    let scene = load_scene(a)?;
    if a.check {
        return Ok(format!("{}: level {} act {} seed {:#x}, {} units, {} cues, {} frames at {} fps", scene.name, scene.level, scene.act, scene.seed, scene.units.len(), scene.cues().len(), scene.frames(), scene.fps));
    }
    let anchor = scene.anchor.ok_or("the scene has no anchor: give --anchor X,Y (d2r-client stage computes it from the level generator)")?;
    let game = TcpListener::bind(("127.0.0.1", a.port)).map_err(|e| format!("game port {}: {e}", a.port))?;
    let control = TcpListener::bind(("127.0.0.1", a.control_port)).map_err(|e| format!("control port {}: {e}", a.control_port))?;
    let (game_addr, control_addr) = (game.local_addr().map_err(|e| e.to_string())?, control.local_addr().map_err(|e| e.to_string())?);
    println!("STAGE server: scene {} level {} act {} seed {:#x} anchor {anchor:?}", scene.name, scene.level, scene.act, scene.seed);
    println!("{}", listening_line(game_addr, control_addr));
    std::io::stdout().flush().ok();
    if a.lifeline {
        lifeline();
    }
    let deadline = Instant::now() + Duration::from_secs(a.accept_timeout);
    let link = link::Link::accept(&control, deadline)?;
    let out = match &a.out {
        Some(o) if !same_dir(o, &link.out) => {
            let e = format!("the client records into {} but this server was given --out {}", link.out.display(), o.display());
            link.send(&Down::Fail(e.clone())).ok();
            server::close_until_gone(&link, &AtomicBool::new(false));
            return Err(e);
        }
        Some(o) => o.clone(),
        None => link.out.clone(),
    };
    link.send(&Down::Scene { fps: scene.fps, frames: scene.frames(), ui: scene.ui, name: scene.name.clone() })?;
    let verdict = server::serve(&game, &link, &scene, anchor, &out, Instant::now() + Duration::from_secs(a.accept_timeout));
    if let Err(e) = &verdict {
        eprintln!("STAGE server: {e}");
        // A failed stage closes the window too, so a capped runner does not wait for its cap.
        link.send(&Down::Fail(e.clone())).ok();
        server::close_until_gone(&link, &AtomicBool::new(false));
    }
    verdict
}

/// `--lifeline`: the spawning client holds this process's stdin. When it closes (the client is gone, also after a
/// crash) and the run has not ended by itself within a grace time, the server exits.
fn lifeline() {
    std::thread::Builder::new()
        .name("stage-lifeline".into())
        .spawn(|| {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            std::thread::sleep(Duration::from_secs(5));
            eprintln!("STAGE server: the client closed this server's stdin; exiting");
            std::process::exit(3);
        })
        .ok();
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a = match parse_args(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    match run(&a) {
        Ok(v) => {
            println!("STAGE-SERVER done: {v}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("STAGE-SERVER failed: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Result<Args, String> {
        parse_args(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn arguments_parse_with_their_defaults() {
        let a = args("--scene s.json --anchor 5120,-3 --seed 0x13110001 --port 7000 --lifeline").unwrap();
        assert_eq!((a.anchor, a.seed, a.port, a.control_port, a.accept_timeout, a.lifeline, a.check), (Some([5120, -3]), Some(0x1311_0001), 7000, 0, 120, true, false));
        assert_eq!(args("--check s.json --tables t").unwrap().tables, Some(PathBuf::from("t")));
        assert!(args("--seed 1").unwrap_err().contains("usage"), "a scene is required");
        assert!(args("--scene s --anchor 1").unwrap_err().contains("expected X,Y"));
        assert!(args("--scene s --seed 0x1FFFFFFFF").unwrap_err().contains("32-bit"));
        assert!(args("--scene s --names a --tables b").unwrap_err().contains("not both"));
        assert!(args("--scene s --fps 3").unwrap_err().contains("unknown argument --fps"));
    }

    /// The shipped numbers-only scenes check without tables when their anchor is given; names need tables.
    #[test]
    fn a_scene_loads_with_overrides_and_without_tables() {
        let dir = std::env::temp_dir().join(format!("d2r-stage-server-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let scene = dir.join("s.json");
        std::fs::write(&scene, r#"{"stage": 1, "name": "s", "level": 2, "act": 0, "duration_ms": 1000, "hero": {"class": 4},
            "units": [{"id": "z", "monster": 7, "at": [1, 0]}], "timeline": [{"at_ms": 100, "unit": "z", "mode": "DT"}]}"#).unwrap();
        let a = args(&format!("--check {} --seed 7 --anchor 10,20", scene.display())).unwrap();
        let s = load_scene(&a).unwrap();
        assert_eq!((s.seed, s.anchor), (7, Some([10, 20])));
        assert!(run(&a).unwrap().contains("s: level 2 act 0 seed 0x7, 1 units, 1 cues, 30 frames at 30 fps"));
        std::fs::write(&scene, r#"{"stage": 1, "name": "s", "level": 2, "act": 0, "duration_ms": 1000, "hero": {"class": 4},
            "units": [{"id": "z", "monster": "zombie1", "at": [1, 0]}]}"#).unwrap();
        assert!(load_scene(&a).unwrap_err().contains("no row named \"zombie1\""));
        let no_anchor = args(&format!("--scene {}", scene.display())).unwrap();
        std::fs::write(&scene, r#"{"stage": 1, "name": "s", "level": 2, "act": 0, "duration_ms": 1000, "hero": {"class": 4}}"#).unwrap();
        assert!(run(&no_anchor).unwrap_err().contains("no anchor"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
