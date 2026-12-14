//! fx-stage 1311: the stand-in 1.14d game server of a stage run. It accepts the client's own game connection on a
//! loopback socket, answers the game logon, enters the scene level with the hero, waits until the client reports the
//! world ready (control channel, `crate::link`), sends the first units, lets the kinds load (the preroll), then arms
//! the recording and sends every timeline step at its frame. At the end it waits for the frame files, writes
//! `stage.json`, sends the verdict and asks the client to close its window (the normal teardown of the close button).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use d2r_stage_scene::control::{Down, HeroAim, HeroStep};
use d2r_stage_scene::scene::{Action, Cue, Kind, Scene, Target, HERO};

use crate::link::{accept_until, Link};
use crate::wire;

/// The hero's unit id; other players are 2.., monsters and objects 0x100 + their scene index, warm-up units 0x8000..
const HERO_ID: u32 = 1;
const WARM_ID: u32 = 0x8000;
/// Subtile offset of the warm-up copies of late monster kinds from the anchor (outside the 1920x1080 view).
const WARM_AT: [i32; 2] = [48, 48];
const READY_TIMEOUT: Duration = Duration::from_secs(300);

pub type Verdict = Result<String, String>;

struct Stage<'a> {
    scene: &'a Scene,
    link: &'a Link,
    anchor: [i32; 2],
    stream: TcpStream,
    closed: Arc<AtomicBool>,
    notes: Vec<String>,
    /// Where each unit was last sent (scene index; the walk and teleport origins).
    at: Vec<[u16; 2]>,
    /// The hero's last requested point (its spawn, a walk's end, a teleport).
    hero_at: [u16; 2],
}

impl Stage<'_> {
    fn subtile(&self, offset: [i32; 2]) -> [u16; 2] {
        let p = |i: usize| (self.anchor[i] + offset[i]).clamp(0, i32::from(u16::MAX)) as u16;
        [p(0), p(1)]
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) || self.link.gone() {
            return Err("the client closed the game connection".into());
        }
        self.stream.write_all(bytes).map_err(|e| format!("write to the client: {e}"))
    }

    /// The wire unit (type, id, last sent subtile) of a scene unit or the hero.
    fn unit(&self, index: Option<usize>) -> (u8, u32, [u16; 2]) {
        match index {
            None => (wire::PLAYER, HERO_ID, self.hero_at),
            Some(i) => {
                let u = &self.scene.units[i];
                let at = self.at[i];
                match u.kind {
                    Kind::Player { .. } => (wire::PLAYER, 2 + i as u32, at),
                    Kind::Monster { .. } => (wire::MONSTER, 0x100 + i as u32, at),
                    Kind::Object { .. } => (wire::OBJECT, 0x100 + i as u32, at),
                }
            }
        }
    }

    fn spawn(&mut self, i: usize) -> Result<(), String> {
        let (_, id, at) = self.unit(Some(i));
        let u = &self.scene.units[i];
        let bytes = match &u.kind {
            Kind::Monster { class } => wire::monster(id, *class, at, u.mode),
            Kind::Object { class, interact } => wire::object(id, *class, at, u.mode, *interact),
            Kind::Player { class, name } => wire::player(id, *class, name, at),
        };
        self.send(&bytes)?;
        // aura-turn 1212: another player's stats follow its 0x59 (as a 1.14d server sends them), so the client knows
        // the unit and keeps its states (0xA8 / 0xA9 steps).
        if let Kind::Player { .. } = u.kind {
            self.send(&wire::player_stat(id, 12, 30))?;
        }
        // A monster spawned in a mode its 0xAC bitstream cannot carry (the writer sends it as NEUTRAL) takes it at once.
        if let Kind::Monster { .. } = u.kind
            && !matches!(u.mode, 0 | 1 | 8 | 9 | 12)
        {
            match wire::monster_mode(id, at, u.mode, u.dir) {
                Some(b) => self.send(&b)?,
                None => self.notes.push(format!("{}: spawn mode {} has no 0x69 action; spawned NEUTRAL", u.id, u.mode)),
            }
        }
        Ok(())
    }

    /// A hero step for the client's play loop (the window's own action; no game frame is sent).
    fn hero(&mut self, step: HeroStep) {
        println!("STAGE server: hero step {step:?}");
        if let Err(e) = self.link.send(&Down::Hero(step)) {
            self.notes.push(format!("hero step {step:?} lost: {e}"));
        }
    }

    fn act(&mut self, unit: Option<usize>, action: &Action) -> Result<(), String> {
        let (unit_type, id, at) = self.unit(unit);
        let name = unit.map_or(HERO, |i| self.scene.units[i].id.as_str()).to_string();
        // The hero's casts and walks are the window's own input: the client presents the local hero's casts from its
        // input (casts), never from the server's echo (GPU result, fx-stage run2), so no echo is sent.
        match (unit, action) {
            (None, Action::Skill { skill, target, .. }) => {
                let aim = match target {
                    Target::Own => HeroAim::Point(at),
                    Target::Point(p) => HeroAim::Point(self.subtile(*p)),
                    Target::Unit(t) => {
                        let index = (t != HERO).then(|| self.scene.units.iter().position(|u| &u.id == t)).flatten();
                        let (unit_type, id, _) = self.unit(index);
                        HeroAim::Unit { unit_type, id }
                    }
                };
                self.hero(HeroStep::Cast { skill: *skill, aim });
                return Ok(());
            }
            (Some(_), Action::Hover(on)) => {
                self.hero(HeroStep::Hover(on.then_some((unit_type, id))));
                return Ok(());
            }
            (None, Action::Move { to, run }) => {
                let to = self.subtile(*to);
                self.hero_at = to;
                self.hero(HeroStep::Move { to, run: *run });
                return Ok(());
            }
            _ => {}
        }
        let bytes = match action {
            Action::MonsterMode(mode) => {
                let dir = unit.map_or(8, |i| self.scene.units[i].dir);
                match wire::monster_mode(id, at, *mode, dir) {
                    Some(b) => b,
                    None => {
                        self.notes.push(format!("{name}: mode {mode} has no 0x69 action in the 1.14d table; not sent"));
                        return Ok(());
                    }
                }
            }
            Action::ObjectMode(mode) => wire::object_mode(id, *mode),
            Action::Skill { skill, level, target } => match target {
                Target::Own => wire::skill_at(unit_type, id, *skill, *level, at),
                Target::Point(p) => wire::skill_at(unit_type, id, *skill, *level, self.subtile(*p)),
                Target::Unit(t) => {
                    let index = (t != HERO).then(|| self.scene.units.iter().position(|u| &u.id == t)).flatten();
                    let (target_type, target_id, _) = self.unit(index);
                    wire::skill_on_unit(unit_type, id, *skill, *level, target_type, target_id)
                }
            },
            // No linked portal on the stage (u32::MAX, as the client reads an unlinked one).
            Action::PortalOwner => wire::portal_owner(HERO_ID, &self.scene.hero.name, id, u32::MAX),
            Action::Remove => wire::remove(unit_type, id),
            Action::Move { to, run } => {
                let to = self.subtile(*to);
                if let Some(i) = unit {
                    self.at[i] = to;
                }
                match unit_type {
                    wire::MONSTER => wire::monster_move(id, at, to, *run),
                    _ => wire::player_move(id, at, to, *run),
                }
            }
            Action::Teleport(to) => {
                let to = self.subtile(*to);
                match unit {
                    Some(i) => self.at[i] = to,
                    None => self.hero_at = to,
                }
                wire::reassign(unit_type, id, to)
            }
            Action::State { state, on } => wire::state(unit_type, id, *state, *on),
            Action::Hover(_) => return Ok(()), // the play loop's (above)
        };
        self.send(&bytes)
    }
}

/// One stage run on the accepted control link: the client's game connection on `listener`, the scene, its
/// absolute anchor subtile and the run folder (frames, `stage.json`).
pub fn serve(listener: &TcpListener, link: &Link, scene: &Scene, anchor: [i32; 2], out: &Path, accept_deadline: Instant) -> Verdict {
    let mut stream = accept_until(listener, accept_deadline, "the client's game connection")?;
    stream.set_nodelay(true).ok();
    let hero = |o: [i32; 2]| -> [u16; 2] { [(anchor[0] + o[0]).max(0) as u16, (anchor[1] + o[1]).max(0) as u16] };
    // The whole bootstrap up front (as the client test stand-ins do), then the client's 0x68 logon and its 0x6B.
    let mut boot = wire::greeting();
    boot.extend(wire::flags_and_ready(scene.difficulty));
    boot.extend(wire::load_successful());
    stream.write_all(&boot).map_err(|e| format!("bootstrap: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(20))).ok();
    let mut join = [0u8; 38];
    stream.read_exact(&mut join).map_err(|e| format!("the client's logon: {e}"))?;
    if (join[0], join[37]) != (0x68, 0x6B) {
        return Err(format!("unexpected logon bytes {:02x?}", &join[..]));
    }
    stream.set_read_timeout(None).ok();
    let entry = wire::enter_world(scene, HERO_ID, hero(scene.hero.at));
    stream.write_all(&entry).map_err(|e| format!("world entry: {e}"))?;
    println!("STAGE server: the client entered act {} level {} (hero {} at {:?})", scene.act + 1, scene.level, scene.hero.name, hero(scene.hero.at));

    // The client's commands are read and dropped (the stage confirms nothing); the end of the stream is the client's.
    let closed = Arc::new(AtomicBool::new(false));
    {
        let mut reader = stream.try_clone().map_err(|e| format!("socket: {e}"))?;
        let closed = closed.clone();
        std::thread::Builder::new()
            .name("stage-drain".into())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                while matches!(reader.read(&mut buf), Ok(n) if n > 0) {}
                closed.store(true, Ordering::Release);
            })
            .map_err(|e| format!("drain thread: {e}"))?;
    }
    let mut stage = Stage { scene, link, anchor, stream, closed, notes: Vec::new(), at: Vec::new(), hero_at: hero(scene.hero.at) };
    stage.at = scene.units.iter().map(|u| stage.subtile(u.at)).collect();

    let started = Instant::now();
    while !link.ready() {
        if stage.closed.load(Ordering::Acquire) {
            return Err("the client closed the game connection before its world was ready".into());
        }
        if link.gone() {
            return Err("the client ended the control channel before its world was ready".into());
        }
        if started.elapsed() > READY_TIMEOUT {
            return Err(format!("the world was not ready after {} s", READY_TIMEOUT.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("STAGE server: world ready after {:.1} s", started.elapsed().as_secs_f32());

    for i in scene.initial_units() {
        stage.spawn(i)?;
    }
    // Warm-up copies of the kinds spawned later, out of view, so their first frame is drawn (the on-demand kind load).
    let warm = scene.late_monster_classes();
    for (j, class) in warm.iter().enumerate() {
        let at = stage.subtile([WARM_AT[0] + 3 * j as i32, WARM_AT[1]]);
        stage.send(&wire::monster(WARM_ID + j as u32, *class, at, 1))?;
    }
    std::thread::sleep(Duration::from_millis(u64::from(scene.preroll_ms)));
    for j in 0..warm.len() {
        stage.send(&wire::remove(wire::MONSTER, WARM_ID + j as u32))?;
    }
    if !warm.is_empty() {
        std::thread::sleep(Duration::from_millis(300));
    }

    let cues = scene.cues();
    let total = scene.frames();
    link.arm(total)?;
    let recording = Instant::now();
    println!("STAGE server: recording {total} frames, {} cues", cues.len());
    let mut next = 0;
    loop {
        let frame = link.frame();
        while next < cues.len() && cues[next].0 <= frame {
            match &cues[next].1 {
                Cue::Spawn(i) => stage.spawn(*i)?,
                Cue::Select(skill) => stage.send(&wire::right_hand(HERO_ID, *skill))?,
                Cue::Act { unit, action } => stage.act(*unit, action)?,
            }
            if frame > cues[next].0 {
                stage.notes.push(format!("cue {next} sent at frame {frame}, due at {}", cues[next].0));
            }
            next += 1;
        }
        if frame >= total {
            break;
        }
        if stage.closed.load(Ordering::Acquire) || link.gone() {
            return Err(format!("the client left at frame {frame} of {total}"));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    link.send(&Down::Disarm)?;
    let wall = recording.elapsed().as_secs_f32();

    // The PNG writers run on their own threads: wait for every frame file.
    let frames_dir = out.join("frames");
    let count = || std::fs::read_dir(&frames_dir).map(|d| d.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "png")).count()).unwrap_or(0);
    let waited = Instant::now();
    while count() < total as usize && waited.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(500)); // the last writer finishes its file
    let written = count() as u32;
    if written < total {
        stage.notes.push(format!("only {written} of {total} frame files were written"));
    }
    stage.notes.push(format!("recorded {total} frames in {wall:.1} s wall time (fixed frame time 1/{} s)", scene.fps));
    let index = scene.index_json(anchor, written, &stage.notes);
    let index_path = out.join("stage.json");
    std::fs::write(&index_path, serde_json::to_string_pretty(&index).unwrap_or_default()).map_err(|e| format!("{}: {e}", index_path.display()))?;
    println!("STAGE server: {written} frames, {}", index_path.display());

    let verdict = if written < total { Err(format!("{written} of {total} frames written ({})", out.display())) } else { Ok(format!("{written} frames in {}", out.display())) };
    link.send(&match &verdict {
        Ok(v) => Down::Done(v.clone()),
        Err(e) => Down::Fail(e.clone()),
    })
    .ok();
    // The window's close: the normal teardown; repeated until the client leaves.
    close_until_gone(link, &stage.closed);
    verdict
}

/// Asks the client to close its window, every 2 s and at most 15 times, until its game connection ends or it says
/// goodbye.
pub fn close_until_gone(link: &Link, closed: &AtomicBool) {
    for _ in 0..15 {
        if link.send(&Down::Close).is_err() {
            return;
        }
        let t = Instant::now();
        while !closed.load(Ordering::Acquire) && !link.gone() && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if closed.load(Ordering::Acquire) || link.gone() {
            return;
        }
    }
}
