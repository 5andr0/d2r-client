//! fx-stage 1311: the scene description of the offline effect stage and its timeline.
//!
//! A scene is one JSON file (format in `tools/stage/README.md`). It names a level (levels.txt Id) and map seed, the
//! local hero, the units on stage (monsters, objects, other players) at subtile offsets from an anchor, a timeline of
//! actions, the recording length and the video labels. [`Scene::parse`] checks it completely before anything starts;
//! [`Scene::cues`] turns it into frame-stamped stage actions for the stand-in server (`d2r-stage-server`), which
//! writes them as 1.14d packets. The client (`d2r-client stage`) parses the same scene for its window and clock.
//!
//! Names of monsters, objects and skills resolve through a [`Names`] lookup (the installed monstats.txt, objects.txt
//! and skills.txt at run time); numbers are taken as they are.

use serde_json::Value;

/// The hero classes in charstats order (the 1.14d class byte).
pub const CLASSES: [&str; 7] = ["amazon", "sorceress", "necromancer", "paladin", "barbarian", "druid", "assassin"];

/// Monster modes by monmode row (public monmode.txt: DT=0 ... RN=15).
pub const MONSTER_MODES: [&str; 16] = ["DT", "NU", "WL", "GH", "A1", "A2", "BL", "SC", "S1", "S2", "S3", "S4", "DD", "KB", "SQ", "RN"];

/// Object modes by objmode row (public objmode.txt: NU=0, OP=1, ON=2, S1=3 ... S5=7).
pub const OBJECT_MODES: [&str; 8] = ["NU", "OP", "ON", "S1", "S2", "S3", "S4", "S5"];

/// The reserved unit name of the local hero in the timeline.
pub const HERO: &str = "hero";

/// The recording's window and frame size without a scene `resolution`.
pub const DEFAULT_RESOLUTION: [u32; 2] = [1920, 1080];

/// Frames the hero's right-hand confirmation (0x23) is sent before the hero's cast.
pub const SELECT_AHEAD_FRAMES: u32 = 8;
/// The shortest time between two hero casts (each needs its own right-hand confirmation first).
pub const HERO_CAST_GAP_MS: u32 = 400;

/// A recorded frame's file name. A `-ui` stem is dumped from the swap image after the UI pass (`frame_dump`).
pub fn frame_file(n: u32, ui: bool) -> String {
    if ui { format!("f{n:05}-ui.png") } else { format!("f{n:05}.png") }
}

/// [`frame_file`] as a printf pattern for `stage.json` (`stage.py encode`).
pub fn frame_file_pattern(ui: bool) -> &'static str {
    if ui { "f%05d-ui.png" } else { "f%05d.png" }
}

/// A scene `resolution`: `[width, height]` in pixels, 320x240 up to 7680x4320, even numbers (the video encoder's
/// 4:2:0 chroma needs them).
pub fn resolution_of(v: &Value) -> Result<[u32; 2], String> {
    let a = v.as_array().filter(|a| a.len() == 2).ok_or("resolution: expected [width, height]")?;
    let w = uint(&a[0], "resolution[0]", 7680)? as u32;
    let h = uint(&a[1], "resolution[1]", 4320)? as u32;
    if w < 320 || h < 240 || w % 2 == 1 || h % 2 == 1 {
        return err("resolution", format!("{w}x{h}: even sizes from 320x240 only"));
    }
    Ok([w, h])
}

/// Name lookups for the scene's tables. The run uses the installed tables; tests use fixed maps.
pub trait Names {
    fn monster(&self, name: &str) -> Option<u16>;
    fn object(&self, name: &str) -> Option<u16>;
    fn skill(&self, name: &str) -> Option<u16>;
    /// levels.txt `Act` (0..4) of a level Id.
    fn level_act(&self, level: u16) -> Option<u8>;
}

/// No tables: only numbers resolve, and a scene must name its act.
pub struct NoNames;

impl Names for NoNames {
    fn monster(&self, _: &str) -> Option<u16> {
        None
    }
    fn object(&self, _: &str) -> Option<u16> {
        None
    }
    fn skill(&self, _: &str) -> Option<u16> {
        None
    }
    fn level_act(&self, _: u16) -> Option<u8> {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// monstats.txt row (`hcIdx`).
    Monster { class: u16 },
    /// objects.txt row; `interact` is the 0x51 interaction byte (a portal's destination level).
    Object { class: u16, interact: u8 },
    /// Another player in view.
    Player { class: u8, name: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    pub id: String,
    pub kind: Kind,
    /// Subtile offset from the scene anchor.
    pub at: [i32; 2],
    /// Monster mode (monmode row) or object mode (objmode row) at the spawn.
    pub mode: u8,
    /// Stage time of the spawn; 0 spawns it before the recording starts.
    pub spawn_ms: u32,
    /// Classic path direction (0..63) sent with DT / DD (the 0x69 mode data).
    pub dir: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// No target: the caster's own point (warcries, self buffs).
    Own,
    /// Another unit by its scene id (or the hero).
    Unit(String),
    /// A ground point, subtile offset from the anchor.
    Point([i32; 2]),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// A monster mode change (0x69): DT, DD, S1..S4, A1, GH, ...
    MonsterMode(u8),
    /// An object mode change (0x0E).
    ObjectMode(u8),
    /// A skill use: 0x4C on a unit, 0x4D at a point, by a monster or another player. The hero's is the window's own
    /// right-hand cast (the server confirms the skill and the hand ahead, see [`Cue::Select`]).
    Skill { skill: u16, level: u8, target: Target },
    /// A walk or run to a point (subtile offset from the anchor): 0x67 for a monster, 0x0F for another player, the
    /// movement lane's own request for the hero.
    Move { to: [i32; 2], run: bool },
    /// An instant move to a point (0x15 reassign) of a monster, a player or the hero.
    Teleport([i32; 2]),
    /// A states.txt state on (0xA8, no stats) or off (0xA9) on a monster, a player or the hero.
    State { state: u8, on: bool },
    /// The pointer rests on an object (`true`: its label, highlight and tooltip as under the mouse) or leaves it.
    Hover(bool),
    /// A portal's owner record (0x82) naming the hero as its owner.
    PortalOwner,
    /// The unit leaves the view (0x0A).
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub at_ms: u32,
    pub unit: String,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub from_ms: u32,
    pub to_ms: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hero {
    pub class: u8,
    pub name: String,
    pub at: [i32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub name: String,
    pub title: String,
    pub level: u16,
    pub act: u8,
    pub seed: u32,
    pub difficulty: u8,
    /// Absolute subtile of the anchor; None uses the level centre, with a placed room fallback for Act I mazes.
    pub anchor: Option<[i32; 2]>,
    pub fps: u32,
    /// Window and frame size in pixels.
    pub resolution: [u32; 2],
    pub duration_ms: u32,
    /// Wall time after the world is ready and the first units are sent, before frame 0 (kind loads, settling).
    pub preroll_ms: u32,
    /// Frames a timeline step is sent ahead of its frame (the window draws server state one or two frames late).
    pub lead_frames: u32,
    pub hud: bool,
    /// Frames taken after the UI pass (`frame_dump` `-ui` dumps): object labels, hover titles and the game
    /// panels are in them. Off: the world image alone.
    pub ui: bool,
    pub hero: Hero,
    pub units: Vec<Unit>,
    pub timeline: Vec<Step>,
    pub labels: Vec<Label>,
}

/// One stage action at a frame, in scene order within the frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Cue {
    Spawn(usize),
    /// The hero's right hand confirmed on a skill (0x23), [`SELECT_AHEAD_FRAMES`] before the hero casts it.
    Select(u16),
    Act { unit: Option<usize>, action: Action },
}

fn err<T>(at: &str, what: impl std::fmt::Display) -> Result<T, String> {
    Err(format!("{at}: {what}"))
}

fn uint(v: &Value, at: &str, max: u64) -> Result<u64, String> {
    match v.as_u64() {
        Some(n) if n <= max => Ok(n),
        Some(n) => err(at, format!("{n} is above {max}")),
        None => err(at, format!("expected a whole number, got {v}")),
    }
}

fn int_pair(v: &Value, at: &str) -> Result<[i32; 2], String> {
    let a = v.as_array().filter(|a| a.len() == 2).ok_or_else(|| format!("{at}: expected [x, y]"))?;
    let one = |i: usize| a[i].as_i64().and_then(|n| i32::try_from(n).ok()).ok_or_else(|| format!("{at}[{i}]: expected an integer"));
    Ok([one(0)?, one(1)?])
}

fn text<'a>(v: &'a Value, at: &str) -> Result<&'a str, String> {
    v.as_str().ok_or_else(|| format!("{at}: expected a string"))
}

/// A table id: a number, or a name the lookup resolves.
fn table_id(v: &Value, at: &str, lookup: impl Fn(&str) -> Option<u16>) -> Result<u16, String> {
    if let Some(n) = v.as_u64() {
        return u16::try_from(n).map_err(|_| format!("{at}: {n} is not a table row"));
    }
    let name = text(v, at)?;
    lookup(name).ok_or_else(|| format!("{at}: no row named {name:?} in the installed table"))
}

fn mode_of(v: &Value, at: &str, modes: &[&str]) -> Result<u8, String> {
    if let Some(n) = v.as_u64() {
        return u8::try_from(n).ok().filter(|n| usize::from(*n) < modes.len()).ok_or_else(|| format!("{at}: mode {n} is not one of {modes:?}"));
    }
    let name = text(v, at)?;
    modes.iter().position(|m| m.eq_ignore_ascii_case(name)).map(|i| i as u8).ok_or_else(|| format!("{at}: mode {name:?} is not one of {modes:?}"))
}

fn class_of(v: &Value, at: &str) -> Result<u8, String> {
    if let Some(n) = v.as_u64() {
        return u8::try_from(n).ok().filter(|n| usize::from(*n) < CLASSES.len()).ok_or_else(|| format!("{at}: class {n} is not 0..6"));
    }
    let name = text(v, at)?;
    CLASSES.iter().position(|c| c.eq_ignore_ascii_case(name)).map(|i| i as u8).ok_or_else(|| format!("{at}: class {name:?} is not one of {CLASSES:?}"))
}

/// Only these keys are allowed in an object of the scene (a misspelt key is an error, not a silent default).
fn keys(v: &Value, at: &str, allowed: &[&str]) -> Result<(), String> {
    let o = v.as_object().ok_or_else(|| format!("{at}: expected an object"))?;
    match o.keys().find(|k| !k.starts_with('#') && !allowed.contains(&k.as_str())) {
        Some(k) => err(at, format!("unknown key {k:?} (allowed: {allowed:?}; keys starting with # are comments)")),
        None => Ok(()),
    }
}

/// A 1.14d character name: 2..15 ASCII letters (one dash or underscore inside).
fn player_name(v: &Value, at: &str) -> Result<String, String> {
    let name = text(v, at)?;
    let ok = (2..=15).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-' || b == b'_');
    if !ok {
        return err(at, format!("{name:?} is not a character name (2-15 letters)"));
    }
    Ok(name.to_string())
}

fn frame_at(ms: u32, fps: u32) -> u32 {
    ((u64::from(ms) * u64::from(fps) + 500) / 1000) as u32
}

impl Scene {
    pub fn parse(source: &str, names: &dyn Names) -> Result<Scene, String> {
        let root: Value = serde_json::from_str(source).map_err(|e| format!("scene JSON: {e}"))?;
        keys(&root, "scene", &[
            "stage", "name", "title", "level", "act", "seed", "difficulty", "anchor", "fps", "resolution", "duration_ms",
            "preroll_ms", "lead_frames", "hud", "ui", "hero", "units", "timeline", "labels",
        ])?;
        let get = |k: &str| root.get(k).filter(|v| !v.is_null());
        match get("stage").map(|v| uint(v, "stage", u64::from(u32::MAX))) {
            Some(Ok(1)) => {}
            Some(Ok(n)) => return err("stage", format!("format {n} is not supported (1)")),
            Some(Err(e)) => return Err(e),
            None => return err("stage", "missing (the format version, 1)"),
        }
        let name = text(get("name").ok_or("name: missing")?, "name")?.to_string();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return err("name", format!("{name:?}: letters, digits, - and _ only (it names the output files)"));
        }
        let title = get("title").map(|v| text(v, "title").map(str::to_string)).transpose()?.unwrap_or_else(|| name.clone());
        let level = u16::try_from(uint(get("level").ok_or("level: missing")?, "level", 136)?).unwrap_or(0);
        if level == 0 {
            return err("level", "0 is not a level");
        }
        let act = match get("act") {
            Some(v) => uint(v, "act", 4)? as u8,
            None => names.level_act(level).ok_or_else(|| format!("act: missing, and level {level} has no installed levels.txt row"))?,
        };
        let seed = get("seed").map(|v| uint(v, "seed", u64::from(u32::MAX))).transpose()?.map_or(0x1311_0001, |n| n as u32);
        let difficulty = get("difficulty").map(|v| uint(v, "difficulty", 2)).transpose()?.unwrap_or(0) as u8;
        let anchor = get("anchor").map(|v| int_pair(v, "anchor")).transpose()?;
        let fps = get("fps").map(|v| uint(v, "fps", 60)).transpose()?.unwrap_or(30) as u32;
        if fps < 10 {
            return err("fps", format!("{fps} is below 10"));
        }
        let resolution = get("resolution").map(resolution_of).transpose()?.unwrap_or(DEFAULT_RESOLUTION);
        let duration_ms = uint(get("duration_ms").ok_or("duration_ms: missing")?, "duration_ms", 60_000)? as u32;
        if duration_ms < 500 {
            return err("duration_ms", "below 500 ms");
        }
        let preroll_ms = get("preroll_ms").map(|v| uint(v, "preroll_ms", 60_000)).transpose()?.unwrap_or(4000) as u32;
        let lead_frames = get("lead_frames").map(|v| uint(v, "lead_frames", 10)).transpose()?.unwrap_or(2) as u32;
        let hud = match get("hud") {
            Some(v) => v.as_bool().ok_or("hud: expected true or false")?,
            None => false,
        };
        let ui = match get("ui") {
            Some(v) => v.as_bool().ok_or("ui: expected true or false")?,
            None => false,
        };

        let hero_v = get("hero").ok_or("hero: missing")?;
        keys(hero_v, "hero", &["class", "name", "at"])?;
        let hero = Hero {
            class: class_of(hero_v.get("class").ok_or("hero.class: missing")?, "hero.class")?,
            name: hero_v.get("name").map(|v| player_name(v, "hero.name")).transpose()?.unwrap_or_else(|| "Stage".into()),
            at: hero_v.get("at").map(|v| int_pair(v, "hero.at")).transpose()?.unwrap_or([0, 0]),
        };

        let mut units = Vec::new();
        for (i, u) in get("units").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default().iter().enumerate() {
            let at = format!("units[{i}]");
            keys(u, &at, &["id", "monster", "object", "player", "name", "at", "mode", "spawn_ms", "dir", "interact"])?;
            let id = text(u.get("id").ok_or_else(|| format!("{at}.id: missing"))?, &format!("{at}.id"))?.to_string();
            if id == HERO || id.is_empty() {
                return err(&format!("{at}.id"), format!("{id:?} is reserved or empty"));
            }
            if units.iter().any(|o: &Unit| o.id == id) {
                return err(&format!("{at}.id"), format!("{id:?} is used twice"));
            }
            let kinds = ["monster", "object", "player"].iter().filter(|k| u.get(**k).is_some()).count();
            if kinds != 1 {
                return err(&at, "give exactly one of monster, object or player");
            }
            let (kind, modes): (Kind, &[&str]) = if let Some(v) = u.get("monster") {
                (Kind::Monster { class: table_id(v, &format!("{at}.monster"), |n| names.monster(n))? }, &MONSTER_MODES)
            } else if let Some(v) = u.get("object") {
                let interact = u.get("interact").map(|v| uint(v, &format!("{at}.interact"), 255)).transpose()?.unwrap_or(0) as u8;
                (Kind::Object { class: table_id(v, &format!("{at}.object"), |n| names.object(n))?, interact }, &OBJECT_MODES)
            } else {
                let v = u.get("player").unwrap_or(&Value::Null);
                let name = u.get("name").map(|v| player_name(v, &format!("{at}.name"))).transpose()?.unwrap_or_else(|| format!("Ally{}", (b'a' + i as u8 % 26) as char));
                if name.eq_ignore_ascii_case(&hero.name) {
                    return err(&format!("{at}.name"), "the hero's name");
                }
                (Kind::Player { class: class_of(v, &format!("{at}.player"))?, name }, &[])
            };
            let default_mode = match kind {
                Kind::Monster { .. } => 1,
                _ => 0,
            };
            let mode = match u.get("mode") {
                Some(_) if modes.is_empty() => return err(&format!("{at}.mode"), "a player has no spawn mode"),
                Some(v) => mode_of(v, &format!("{at}.mode"), modes)?,
                None => default_mode,
            };
            units.push(Unit {
                id,
                kind,
                at: int_pair(u.get("at").ok_or_else(|| format!("{at}.at: missing"))?, &format!("{at}.at"))?,
                mode,
                spawn_ms: u.get("spawn_ms").map(|v| uint(v, &format!("{at}.spawn_ms"), 60_000)).transpose()?.unwrap_or(0) as u32,
                dir: u.get("dir").map(|v| uint(v, &format!("{at}.dir"), 63)).transpose()?.unwrap_or(8) as u8,
            });
        }

        let mut timeline = Vec::new();
        for (i, s) in get("timeline").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default().iter().enumerate() {
            let at = format!("timeline[{i}]");
            keys(s, &at, &[
                "at_ms", "unit", "mode", "object_mode", "skill", "level", "target", "point", "portal_owner", "remove", "walk", "run", "teleport",
                "state", "on", "hover",
            ])?;
            let at_ms = uint(s.get("at_ms").ok_or_else(|| format!("{at}.at_ms: missing"))?, &format!("{at}.at_ms"), 60_000)? as u32;
            let unit = text(s.get("unit").ok_or_else(|| format!("{at}.unit: missing"))?, &format!("{at}.unit"))?.to_string();
            let target_unit = if unit == HERO { None } else {
                Some(units.iter().find(|u| u.id == unit).ok_or_else(|| format!("{at}.unit: no unit {unit:?}"))?)
            };
            const VERBS: [&str; 10] = ["mode", "object_mode", "skill", "portal_owner", "remove", "walk", "run", "teleport", "state", "hover"];
            if VERBS.iter().filter(|k| s.get(**k).is_some()).count() != 1 {
                return err(&at, format!("give exactly one of {}", VERBS.join(", ")));
            }
            let kind = target_unit.map(|u| &u.kind);
            let action = if let Some(v) = s.get("mode") {
                if !matches!(kind, Some(Kind::Monster { .. })) {
                    return err(&format!("{at}.mode"), format!("{unit:?} is not a monster (objects take object_mode)"));
                }
                Action::MonsterMode(mode_of(v, &format!("{at}.mode"), &MONSTER_MODES)?)
            } else if let Some(v) = s.get("object_mode") {
                if !matches!(kind, Some(Kind::Object { .. })) {
                    return err(&format!("{at}.object_mode"), format!("{unit:?} is not an object"));
                }
                Action::ObjectMode(mode_of(v, &format!("{at}.object_mode"), &OBJECT_MODES)?)
            } else if let Some(v) = s.get("skill") {
                if matches!(kind, Some(Kind::Object { .. })) {
                    return err(&format!("{at}.skill"), format!("{unit:?} is an object"));
                }
                let skill = table_id(v, &format!("{at}.skill"), |n| names.skill(n))?;
                let level = s.get("level").map(|v| uint(v, &format!("{at}.level"), 99)).transpose()?.unwrap_or(1) as u8;
                let target = match (s.get("target"), s.get("point")) {
                    (Some(_), Some(_)) => return err(&at, "give target or point, not both"),
                    (Some(t), None) => {
                        let t = text(t, &format!("{at}.target"))?;
                        if t != HERO && !units.iter().any(|u| u.id == t) {
                            return err(&format!("{at}.target"), format!("no unit {t:?}"));
                        }
                        Target::Unit(t.to_string())
                    }
                    (None, Some(p)) => Target::Point(int_pair(p, &format!("{at}.point"))?),
                    (None, None) => Target::Own,
                };
                Action::Skill { skill, level, target }
            } else if s.get("portal_owner").is_some() {
                if !matches!(kind, Some(Kind::Object { .. })) {
                    return err(&format!("{at}.portal_owner"), format!("{unit:?} is not an object"));
                }
                Action::PortalOwner
            } else if let Some((v, run)) = s.get("walk").map(|v| (v, false)).or_else(|| s.get("run").map(|v| (v, true))) {
                let verb = if run { "run" } else { "walk" };
                if matches!(kind, Some(Kind::Object { .. })) {
                    return err(&format!("{at}.{verb}"), format!("{unit:?} is an object"));
                }
                Action::Move { to: int_pair(v, &format!("{at}.{verb}"))?, run }
            } else if let Some(v) = s.get("teleport") {
                if matches!(kind, Some(Kind::Object { .. })) {
                    return err(&format!("{at}.teleport"), format!("{unit:?} is an object"));
                }
                Action::Teleport(int_pair(v, &format!("{at}.teleport"))?)
            } else if let Some(v) = s.get("state") {
                if matches!(kind, Some(Kind::Object { .. })) {
                    return err(&format!("{at}.state"), format!("{unit:?} is an object"));
                }
                let on = s.get("on").map(|v| v.as_bool().ok_or_else(|| format!("{at}.on: expected true or false"))).transpose()?.unwrap_or(true);
                Action::State { state: uint(v, &format!("{at}.state"), 255)? as u8, on }
            } else if let Some(v) = s.get("hover") {
                if !matches!(kind, Some(Kind::Object { .. })) {
                    return err(&format!("{at}.hover"), format!("{unit:?} is not an object"));
                }
                Action::Hover(v.as_bool().ok_or_else(|| format!("{at}.hover: expected true or false"))?)
            } else {
                if target_unit.is_none() {
                    return err(&format!("{at}.remove"), "the hero cannot leave");
                }
                Action::Remove
            };
            if !matches!(action, Action::Skill { .. }) && (s.get("level").is_some() || s.get("target").is_some() || s.get("point").is_some()) {
                return err(&at, "level, target and point belong to a skill step");
            }
            if !matches!(action, Action::State { .. }) && s.get("on").is_some() {
                return err(&at, "on belongs to a state step");
            }
            if let Some(u) = target_unit
                && at_ms < u.spawn_ms
            {
                return err(&format!("{at}.at_ms"), format!("{at_ms} ms is before {:?} spawns ({} ms)", u.id, u.spawn_ms));
            }
            timeline.push(Step { at_ms, unit, action });
        }
        let mut hero_casts: Vec<_> = timeline.iter().filter_map(|s| match &s.action {
            Action::Skill { skill, .. } if s.unit == HERO => Some((s.at_ms, *skill)),
            _ => None,
        }).collect();
        hero_casts.sort_unstable();
        for pair in hero_casts.windows(2) {
            let [(first, current), (next, incoming)] = [pair[0], pair[1]];
            if next - first < HERO_CAST_GAP_MS {
                return err("timeline", format!("hero casts at {first} and {next} ms: keep {HERO_CAST_GAP_MS} ms between them (each needs its hand confirmed first)"));
            }
            // Select precedes Act even within one frame. At low fps a legal
            // millisecond gap can still switch the hand before the first cast.
            if current != incoming && frame_at(next, fps).saturating_sub(SELECT_AHEAD_FRAMES) <= frame_at(first, fps) {
                return err("timeline", format!("hero casts at {first} and {next} ms: changing skills requires more than {SELECT_AHEAD_FRAMES} frames between casts at {fps} fps"));
            }
        }

        let mut labels = Vec::new();
        for (i, l) in get("labels").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default().iter().enumerate() {
            let at = format!("labels[{i}]");
            keys(l, &at, &["from_ms", "to_ms", "text"])?;
            let from_ms = l.get("from_ms").map(|v| uint(v, &format!("{at}.from_ms"), 60_000)).transpose()?.unwrap_or(0) as u32;
            let to_ms = l.get("to_ms").map(|v| uint(v, &format!("{at}.to_ms"), 60_000)).transpose()?.unwrap_or(u64::from(duration_ms)) as u32;
            if to_ms <= from_ms {
                return err(&at, "to_ms is not after from_ms");
            }
            labels.push(Label { from_ms, to_ms, text: text(l.get("text").ok_or_else(|| format!("{at}.text: missing"))?, &format!("{at}.text"))?.to_string() });
        }
        Ok(Scene { name, title, level, act, seed, difficulty, anchor, fps, resolution, duration_ms, preroll_ms, lead_frames, hud, ui, hero, units, timeline, labels })
    }

    /// Frames of the recording (frame 0 at stage time 0).
    pub fn frames(&self) -> u32 {
        self.duration_ms * self.fps / 1000
    }

    /// The frame of stage time `ms`.
    pub fn frame_of(&self, ms: u32) -> u32 {
        frame_at(ms, self.fps)
    }

    /// The units spawned before the recording (spawn_ms 0), in scene order.
    pub fn initial_units(&self) -> Vec<usize> {
        (0..self.units.len()).filter(|&i| self.units[i].spawn_ms == 0).collect()
    }

    /// Every later spawn and every timeline step at its send frame, sorted by frame; within a frame hand
    /// confirmations come first, then spawns, then steps in timeline order. Server messages go out the lead before
    /// their frame (at least 0). The hero's own casts and walks are the window's input, drawn the frame they are
    /// pressed: they go at their frame, and a hero cast's [`Cue::Select`] [`SELECT_AHEAD_FRAMES`] before it.
    pub fn cues(&self) -> Vec<(u32, Cue)> {
        let mut out: Vec<(u32, u8, usize, Cue)> = Vec::new();
        let send = |ms: u32| self.frame_of(ms).saturating_sub(self.lead_frames);
        for (i, u) in self.units.iter().enumerate().filter(|(_, u)| u.spawn_ms > 0) {
            out.push((send(u.spawn_ms), 1, i, Cue::Spawn(i)));
        }
        for (i, s) in self.timeline.iter().enumerate() {
            let unit = self.units.iter().position(|u| u.id == s.unit);
            let local = (unit.is_none() && matches!(s.action, Action::Skill { .. } | Action::Move { .. })) || matches!(s.action, Action::Hover(_));
            if let (None, Action::Skill { skill, .. }) = (unit, &s.action) {
                out.push((self.frame_of(s.at_ms).saturating_sub(SELECT_AHEAD_FRAMES), 0, i, Cue::Select(*skill)));
            }
            let frame = if local { self.frame_of(s.at_ms) } else { send(s.at_ms) };
            out.push((frame, 2, i, Cue::Act { unit, action: s.action.clone() }));
        }
        out.sort_by_key(|(f, order, i, _)| (*f, *order, *i));
        out.into_iter().map(|(f, _, _, c)| (f, c)).collect()
    }

    /// The hero's skills for the skill list (0x94): each skill the hero casts, at its highest scene level.
    pub fn hero_skills(&self) -> Vec<(u16, u8)> {
        let mut out: Vec<(u16, u8)> = Vec::new();
        for s in self.timeline.iter().filter(|s| s.unit == HERO) {
            if let Action::Skill { skill, level, .. } = s.action {
                match out.iter_mut().find(|e| e.0 == skill) {
                    Some(e) => e.1 = e.1.max(level),
                    None => out.push((skill, level)),
                }
            }
        }
        out
    }

    /// Distinct monster classes spawned after the recording starts: their kinds are warmed during the preroll.
    pub fn late_monster_classes(&self) -> Vec<u16> {
        let mut out = Vec::new();
        for u in self.units.iter().filter(|u| u.spawn_ms > 0) {
            if let Kind::Monster { class } = u.kind
                && !out.contains(&class)
            {
                out.push(class);
            }
        }
        out
    }

    /// The index the encoder reads (`tools/stage/stage.py encode`): scene facts, frames and labels.
    pub fn index_json(&self, anchor: [i32; 2], frames_written: u32, notes: &[String]) -> Value {
        serde_json::json!({
            "stage": 1,
            "name": self.name,
            "title": self.title,
            "level": self.level,
            "act": self.act,
            "seed": self.seed,
            "difficulty": self.difficulty,
            "anchor": anchor,
            "fps": self.fps,
            "resolution": self.resolution,
            "duration_ms": self.duration_ms,
            "frames": frames_written,
            "frame_pattern": format!("frames/{}", frame_file_pattern(self.ui)),
            "labels": self.labels.iter().map(|l| serde_json::json!({"from_ms": l.from_ms, "to_ms": l.to_ms, "text": l.text})).collect::<Vec<_>>(),
            "timeline": self.timeline.iter().map(|s| serde_json::json!({"at_ms": s.at_ms, "frame": self.frame_of(s.at_ms), "unit": s.unit, "action": format!("{:?}", s.action)})).collect::<Vec<_>>(),
            "notes": notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed;
    impl Names for Fixed {
        fn monster(&self, n: &str) -> Option<u16> {
            (n == "nihlathakboss").then_some(526)
        }
        fn object(&self, n: &str) -> Option<u16> {
            (n == "TownPortal").then_some(59)
        }
        fn skill(&self, n: &str) -> Option<u16> {
            (n == "Battle Orders").then_some(149)
        }
        fn level_act(&self, l: u16) -> Option<u8> {
            (l == 111).then_some(4)
        }
    }

    const SCENE: &str = r##"{
        "stage": 1, "name": "nihl-death", "title": "Nihlathak death", "level": 111, "duration_ms": 3000,
        "# note": "a comment key",
        "hero": {"class": "barbarian", "at": [-6, 0]},
        "units": [
            {"id": "nihl", "monster": "nihlathakboss", "at": [4, 0]},
            {"id": "tp", "object": "TownPortal", "at": [0, -4], "mode": "OP", "spawn_ms": 1000, "interact": 1},
            {"id": "ally", "player": "sorceress", "name": "Ally", "at": [-2, 3]}
        ],
        "timeline": [
            {"at_ms": 500, "unit": "nihl", "mode": "DT"},
            {"at_ms": 1500, "unit": "tp", "object_mode": "ON"},
            {"at_ms": 1000, "unit": "tp", "portal_owner": true},
            {"at_ms": 400, "unit": "hero", "skill": "Battle Orders", "level": 20},
            {"at_ms": 700, "unit": "ally", "skill": 42, "point": [3, 1]},
            {"at_ms": 900, "unit": "ally", "skill": 74, "target": "nihl"},
            {"at_ms": 2500, "unit": "nihl", "remove": true}
        ],
        "labels": [{"text": "Nihlathak death"}, {"from_ms": 500, "to_ms": 900, "text": "DT"}]
    }"##;

    #[test]
    fn parses_a_complete_scene() {
        let s = Scene::parse(SCENE, &Fixed).unwrap();
        assert_eq!((s.level, s.act, s.fps, s.frames(), s.lead_frames, s.hud), (111, 4, 30, 90, 2, false));
        assert_eq!(s.resolution, DEFAULT_RESOLUTION);
        assert_eq!(s.hero_skills(), vec![(149, 20)]);
        assert_eq!(s.hero, Hero { class: 4, name: "Stage".into(), at: [-6, 0] });
        assert_eq!(s.units[0].kind, Kind::Monster { class: 526 });
        assert_eq!((s.units[0].mode, s.units[0].dir), (1, 8), "monsters spawn in NU, facing direction 8");
        assert_eq!(s.units[1].kind, Kind::Object { class: 59, interact: 1 });
        assert_eq!(s.units[1].mode, 1, "OP");
        assert_eq!(s.units[2].kind, Kind::Player { class: 1, name: "Ally".into() });
        assert_eq!(s.timeline[0].action, Action::MonsterMode(0));
        assert_eq!(s.timeline[1].action, Action::ObjectMode(2));
        assert_eq!(s.timeline[3].action, Action::Skill { skill: 149, level: 20, target: Target::Own });
        assert_eq!(s.timeline[4].action, Action::Skill { skill: 42, level: 1, target: Target::Point([3, 1]) });
        assert_eq!(s.timeline[5].action, Action::Skill { skill: 74, level: 1, target: Target::Unit("nihl".into()) });
        assert_eq!(s.labels[0], Label { from_ms: 0, to_ms: 3000, text: "Nihlathak death".into() });
        assert_eq!(s.initial_units(), vec![0, 2]);
    }

    #[test]
    fn cues_are_sorted_by_send_frame_with_the_lead() {
        let s = Scene::parse(SCENE, &Fixed).unwrap();
        let cues = s.cues();
        let frames: Vec<u32> = cues.iter().map(|c| c.0).collect();
        // The hero's cast at 400 ms = frame 12 is the window's own press, at its frame, with its hand confirmed 8
        // frames ahead (4). Server steps: 500 ms -> 15 -> 13; 700 -> 21 -> 19; 900 -> 27 -> 25; spawn 1000 -> 30 -> 28
        // before the 1000 ms step at 28; 1500 -> 45 -> 43; 2500 -> 75 -> 73.
        assert_eq!(frames, vec![4, 12, 13, 19, 25, 28, 28, 43, 73]);
        assert_eq!(cues[0].1, Cue::Select(149));
        assert_eq!(cues[1].1, Cue::Act { unit: None, action: Action::Skill { skill: 149, level: 20, target: Target::Own } }, "the hero has no unit index");
        assert_eq!(cues[5].1, Cue::Spawn(1), "a spawn comes before the steps of its frame");
        assert_eq!(cues[6].1, Cue::Act { unit: Some(1), action: Action::PortalOwner });
        assert_eq!(s.frame_of(0), 0);
        assert_eq!(s.frame_of(1000), 30);
    }

    #[test]
    fn changing_hero_skills_cannot_preempt_the_previous_cast() {
        let parse = |fps: u32, next: u32, skill: u16| {
            let mut scene: Value = serde_json::from_str(SCENE).unwrap();
            scene["fps"] = fps.into();
            scene["timeline"] = serde_json::json!([
                {"at_ms": next, "unit": "hero", "skill": skill},
                {"at_ms": 1000, "unit": "hero", "skill": 43}
            ]);
            Scene::parse(&scene.to_string(), &Fixed)
        };
        // Earlier hand change, exact tie, then the first safe rounded frame.
        for (fps, next) in [(10, 1400), (20, 1400), (10, 1849)] {
            assert!(parse(fps, next, 58).unwrap_err().contains("changing skills"));
        }
        assert!(parse(10, 1850, 58).is_ok());
        assert!(parse(10, 1400, 43).is_ok());
        assert!(parse(30, 1400, 58).is_ok());
    }

    #[test]
    fn rejects_mistakes_with_their_place() {
        let bad = |from: &str, to: &str| Scene::parse(&SCENE.replace(from, to), &Fixed).unwrap_err();
        assert!(bad(r#""stage": 1"#, r#""stage": 2"#).contains("format 2"));
        assert!(bad(r#""duration_ms": 3000"#, r#""duraton_ms": 3000"#).contains("unknown key \"duraton_ms\""));
        assert!(bad(r#""mode": "DT""#, r#""mode": "XX""#).contains("timeline[0].mode"));
        assert!(bad(r#""unit": "nihl", "mode": "DT""#, r#""unit": "tp", "mode": "DT""#).contains("is not a monster"));
        assert!(bad(r#""target": "nihl""#, r#""target": "ghost""#).contains("no unit \"ghost\""));
        assert!(bad(r#""monster": "nihlathakboss""#, r#""monster": "nobody""#).contains("no row named \"nobody\""));
        assert!(bad(r#""class": "barbarian""#, r#""class": "monk""#).contains("hero.class"));
        assert!(bad(r#"{"at_ms": 1500, "unit": "tp""#, r#"{"at_ms": 900, "unit": "tp""#).contains("before \"tp\" spawns"));
        assert!(bad(r#""id": "ally""#, r#""id": "hero""#).contains("reserved"));
        assert!(bad(r#""name": "Ally""#, r#""name": "Stage""#).contains("the hero's name"));
        assert!(bad(r#""remove": true"#, r#""remove": true, "level": 3"#).contains("belong to a skill step"));
        assert!(bad(r#""level": 111"#, r#""level": 112"#).contains("act: missing"), "no act and no installed row");
        assert!(bad(r#""name": "nihl-death""#, r#""name": "nihl death""#).contains("letters, digits"));
        assert!(bad(r#""remove": true"#, r#""remove": true, "on": false"#).contains("on belongs to a state step"));
        assert!(bad(r#""unit": "nihl", "mode": "DT""#, r#""unit": "nihl", "hover": true"#).contains("is not an object"));
        assert!(bad(r#""unit": "tp", "portal_owner": true"#, r#""unit": "tp", "walk": [1, 1]"#).contains("is an object"));
        assert!(bad(r#""remove": true"#, r#""remove": true, "teleport": [1, 1]"#).contains("give exactly one of"));
        assert!(bad(r#""duration_ms": 3000"#, r#""duration_ms": 3000, "resolution": [1279, 720]"#).contains("even sizes"));
        assert!(bad(r#""duration_ms": 3000"#, r#""duration_ms": 3000, "resolution": [1280]"#).contains("[width, height]"));
        assert!(bad(r#"{"at_ms": 700, "unit": "ally""#, r#"{"at_ms": 700, "unit": "hero""#).contains("hero casts at 400 and 700 ms"));
    }

    #[test]
    fn ui_frames_take_the_ui_dump_name() {
        assert_eq!(frame_file(7, false), "f00007.png");
        assert_eq!(frame_file(7, true), "f00007-ui.png");
        assert_eq!(frame_file_pattern(true).replace("%05d", "00007"), frame_file(7, true));
        let src = r#"{"stage": 1, "name": "u", "level": 2, "act": 0, "duration_ms": 1000, "ui": true,
            "hero": {"class": "sorceress", "at": [0, 0]}, "units": [], "timeline": []}"#;
        let s = Scene::parse(src, &NoNames).unwrap();
        assert!(s.ui && !s.hud);
        assert_eq!(s.index_json([0, 0], 30, &[])["frame_pattern"], "frames/f%05d-ui.png");
        assert!(Scene::parse(&src.replace(r#""ui": true"#, r#""ui": 1"#), &NoNames).unwrap_err().contains("ui: expected"));
    }

    #[test]
    fn walks_teleports_states_and_the_resolution_parse() {
        let s = Scene::parse(
            r#"{"stage": 1, "name": "m", "level": 2, "act": 0, "duration_ms": 2000, "resolution": [1280, 720], "hero": {"class": 3},
            "units": [{"id": "z", "monster": 7, "at": [0, 0]}, {"id": "p", "player": 4, "at": [1, 1]}, {"id": "w", "object": 130, "at": [2, 2]}],
            "timeline": [
                {"at_ms": 100, "unit": "z", "walk": [3, 0]}, {"at_ms": 200, "unit": "p", "run": [-3, 2]},
                {"at_ms": 300, "unit": "hero", "run": [2, 2]}, {"at_ms": 400, "unit": "z", "teleport": [9, 9]},
                {"at_ms": 500, "unit": "hero", "state": 32}, {"at_ms": 600, "unit": "p", "state": 32, "on": false},
                {"at_ms": 700, "unit": "w", "hover": true}
            ]}"#,
            &NoNames,
        )
        .unwrap();
        assert_eq!(s.resolution, [1280, 720]);
        let actions: Vec<&Action> = s.timeline.iter().map(|t| &t.action).collect();
        assert_eq!(actions, [
            &Action::Move { to: [3, 0], run: false },
            &Action::Move { to: [-3, 2], run: true },
            &Action::Move { to: [2, 2], run: true },
            &Action::Teleport([9, 9]),
            &Action::State { state: 32, on: true },
            &Action::State { state: 32, on: false },
            &Action::Hover(true),
        ]);
        // The hero's walk and the hover are the window's own input at their frame (300 ms = 9, 700 ms = 21); server
        // steps keep the lead of 2.
        let frames: Vec<u32> = s.cues().iter().map(|c| c.0).collect();
        assert_eq!(frames, vec![1, 4, 9, 10, 13, 16, 21]);
        assert!(s.hero_skills().is_empty());
    }

    #[test]
    fn late_spawned_monster_kinds_are_listed_once() {
        let s = Scene::parse(r#"{"stage": 1, "name": "a", "level": 120, "act": 4, "duration_ms": 1000, "hero": {"class": 4},
            "units": [{"id": "a", "monster": 540, "at": [0, 0], "spawn_ms": 100}, {"id": "b", "monster": 540, "at": [1, 0], "spawn_ms": 200},
                      {"id": "c", "monster": 541, "at": [2, 0], "spawn_ms": 200}, {"id": "d", "monster": 7, "at": [2, 0]}]}"#, &NoNames).unwrap();
        assert_eq!(s.late_monster_classes(), vec![540, 541]);
        assert_eq!(s.seed, 0x1311_0001);
    }

    /// Any table name resolves (to 0): the shipped scenes' names are checked against the installed tables when they run.
    struct AnyNames;
    impl Names for AnyNames {
        fn monster(&self, _: &str) -> Option<u16> {
            Some(0)
        }
        fn object(&self, _: &str) -> Option<u16> {
            Some(0)
        }
        fn skill(&self, _: &str) -> Option<u16> {
            Some(0)
        }
        fn level_act(&self, _: u16) -> Option<u8> {
            None
        }
    }

    /// Every scene in `tools/stage/scenes` parses (table names are taken as found; the run resolves them against
    /// the installed tables). The shipped scenes name their act.
    #[test]
    fn shipped_scenes_parse() {
        // The runtime value first: host-test runs the VPS-built test in this checkout (the compiled-in path is the build host's).
        // This crate is d2r-client/tools/d2r-stage-server/scene; the scenes are d2r-client/tools/stage/scenes.
        let root = std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")), std::path::PathBuf::from);
        let dir = root.join("../../stage/scenes");
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "json") {
                let s = Scene::parse(&std::fs::read_to_string(&p).unwrap(), &AnyNames).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
                // Two renamed fixtures keep their original scene names for recording directories and videos.
                let stem = match s.name.as_str() {
                    "sn2-blizzard-monster-sounds" => "blizzard-monster-sounds",
                    "ca1-camera-4k" => "camera-4k",
                    name => name,
                };
                assert_eq!(format!("{stem}.json"), p.file_name().unwrap().to_string_lossy(), "unexpected filename for scene {}", s.name);
                n += 1;
            }
        }
        assert!(n >= 12, "the approval scenes are shipped ({n} found)");
    }
}
