//! Tier 2 WebAssembly Maphack Showcase Mod (`mods/maphack/client.wasm`).
//!
//! Pure clean-room Core WebAssembly mod with zero external crate dependencies.
//! Compile directly to `client.wasm`:
//!
//! ```text
//! rustc --edition 2024 --target wasm32-unknown-unknown --crate-type cdylib \
//!     -C opt-level=s -C panic=abort mods/maphack/src/lib.rs -o mods/maphack/client.wasm
//! ```
//!
//! Behaviors implemented entirely inside WebAssembly via the generic client automap host API:
//! 1. Requests full automap reveal (`reveal_map: true`) while enabled; cleanly clears when disabled.
//! 2. Draws color-coded crosses for every living monster by rarity (`normal`, `minion`, `champion`,
//!    `unique`, `super_unique`, `boss`) plus labeled markers for SuperUniques and Bosses.
//! 3. Draws directional arrows, destination markers, and walkable A* pathing polylines (queried
//!    synchronously through `d2r_host::dispatch_hook("mod:automap.find_path", ...)`) toward quest
//!    goals, level exits, and waypoints.

#![allow(dead_code)]

use core::fmt::Write as _;

const PHASE_AFTER: i32 = 2;
const LOG_INFO: i32 = 2;
const CB_AUTOMAP_OVERLAY: u32 = 1;

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "d2r_host")]
unsafe extern "C" {
    fn register_hook(
        name_ptr: i32,
        name_len: i32,
        phase: i32,
        priority: i32,
        callback_id: u32,
    ) -> i64;
    fn log(level: i32, ptr: i32, len: i32);
    fn dispatch_hook(
        name_ptr: i32,
        name_len: i32,
        payload_ptr: i32,
        payload_len: i32,
        out_ptr: i32,
        out_cap: i32,
    ) -> i32;
}

#[cfg(not(target_arch = "wasm32"))]
unsafe fn register_hook(_: i32, _: i32, _: i32, _: i32, _: u32) -> i64 {
    0
}
#[cfg(not(target_arch = "wasm32"))]
unsafe fn log(_: i32, _: i32, _: i32) {}
#[cfg(not(target_arch = "wasm32"))]
unsafe fn dispatch_hook(_: i32, _: i32, _: i32, _: i32, _: i32, _: i32) -> i32 {
    -1
}

fn host_log(level: i32, msg: &str) {
    unsafe { log(level, msg.as_ptr() as i32, msg.len() as i32) }
}

fn host_register_hook(hook_id: &str, phase: i32, priority: i32, callback_id: u32) -> i64 {
    unsafe {
        register_hook(
            hook_id.as_ptr() as i32,
            hook_id.len() as i32,
            phase,
            priority,
            callback_id,
        )
    }
}

fn host_dispatch_custom_hook(hook_id: &str, payload: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0u8; 32_768];
    let written = unsafe {
        dispatch_hook(
            hook_id.as_ptr() as i32,
            hook_id.len() as i32,
            payload.as_ptr() as i32,
            payload.len() as i32,
            out.as_mut_ptr() as i32,
            out.len() as i32,
        )
    };
    if written <= 0 {
        return None;
    }
    out.truncate(written as usize);
    Some(out)
}

fn return_mutated(mut json: Vec<u8>, cancel: bool) -> i64 {
    json.shrink_to_fit();
    let len = json.len() as u32;
    let ptr = json.as_mut_ptr() as u32;
    core::mem::forget(json);
    let low = (len & 0x7FFF_FFFF) | if cancel { 0x8000_0000 } else { 0 };
    (((ptr as u64) << 32) | (low as u64)) as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn d2r_mod_alloc(len: i32) -> i32 {
    if len <= 0 {
        return 0;
    }
    let mut buf = Vec::<u8>::with_capacity(len as usize);
    let ptr = buf.as_mut_ptr();
    core::mem::forget(buf);
    ptr as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn d2r_mod_dealloc(ptr: i32, len: i32) {
    if ptr <= 0 || len <= 0 {
        return;
    }
    unsafe {
        let _ = Vec::from_raw_parts(ptr as *mut u8, 0, len as usize);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn d2r_mod_init() {
    host_log(LOG_INFO, "maphack wasm mod initializing");
    host_register_hook("automap.overlay", PHASE_AFTER, 0, CB_AUTOMAP_OVERLAY);
}

#[unsafe(no_mangle)]
pub extern "C" fn d2r_mod_shutdown() {
    host_log(LOG_INFO, "maphack wasm mod shutting down");
}

#[unsafe(no_mangle)]
pub extern "C" fn d2r_mod_invoke(callback_id: u32, payload_ptr: i32, payload_len: i32) -> i64 {
    if callback_id != CB_AUTOMAP_OVERLAY || payload_ptr <= 0 || payload_len <= 0 {
        return 0;
    }
    let slice =
        unsafe { core::slice::from_raw_parts(payload_ptr as *const u8, payload_len as usize) };
    let Ok(text) = core::str::from_utf8(slice) else {
        return 0;
    };
    let Some(updated) = handle_automap_overlay(text) else {
        return 0;
    };
    return_mutated(updated.into_bytes(), false)
}

// ---------------------------------------------------------------------------
// Compact zero-dependency JSON parser for AutomapOverlayPayload & FindPath
// ---------------------------------------------------------------------------

struct Scanner<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Scanner<'a> {
    fn new(s: &'a str) -> Self {
        Self { b: s.as_bytes(), i: 0 }
    }

    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.b.get(self.i).copied()
    }

    fn eat(&mut self, ch: u8) -> bool {
        if self.peek() == Some(ch) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = String::new();
        while self.i < self.b.len() {
            let c = self.b[self.i];
            self.i += 1;
            if c == b'"' {
                return Some(out);
            }
            if c == b'\\' && self.i < self.b.len() {
                let esc = self.b[self.i];
                self.i += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' if self.i + 4 <= self.b.len() => {
                        if let Ok(hex) = core::str::from_utf8(&self.b[self.i..self.i + 4]) {
                            if let Ok(cp) = u32::from_str_radix(hex, 16) {
                                if let Some(ch) = char::from_u32(cp) {
                                    out.push(ch);
                                }
                            }
                        }
                        self.i += 4;
                    }
                    other => out.push(other as char),
                }
            } else if c < 0x80 {
                out.push(c as char);
            } else {
                // Multi-byte UTF-8 sequence.
                let start = self.i - 1;
                while self.i < self.b.len() && (self.b[self.i] & 0xC0) == 0x80 {
                    self.i += 1;
                }
                if let Ok(s) = core::str::from_utf8(&self.b[start..self.i]) {
                    out.push_str(s);
                }
            }
        }
        None
    }

    fn parse_number_str(&mut self) -> Option<&'a str> {
        self.ws();
        let start = self.i;
        while self.i < self.b.len()
            && matches!(
                self.b[self.i],
                b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'
            )
        {
            self.i += 1;
        }
        if self.i == start {
            None
        } else {
            core::str::from_utf8(&self.b[start..self.i]).ok()
        }
    }

    fn parse_f32(&mut self) -> Option<f32> {
        self.parse_number_str()?.parse::<f32>().ok()
    }

    fn parse_u32(&mut self) -> Option<u32> {
        self.parse_number_str()?.parse::<u32>().ok()
    }

    fn parse_bool(&mut self) -> Option<bool> {
        self.ws();
        if self.b[self.i..].starts_with(b"true") {
            self.i += 4;
            Some(true)
        } else if self.b[self.i..].starts_with(b"false") {
            self.i += 5;
            Some(false)
        } else {
            None
        }
    }

    fn skip_value(&mut self) -> bool {
        match self.peek() {
            Some(b'"') => self.parse_string().is_some(),
            Some(b'{') => {
                self.i += 1;
                if self.eat(b'}') {
                    return true;
                }
                loop {
                    if self.parse_string().is_none() || !self.eat(b':') || !self.skip_value() {
                        return false;
                    }
                    if self.eat(b'}') {
                        return true;
                    }
                    if !self.eat(b',') {
                        return false;
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                if self.eat(b']') {
                    return true;
                }
                loop {
                    if !self.skip_value() {
                        return false;
                    }
                    if self.eat(b']') {
                        return true;
                    }
                    if !self.eat(b',') {
                        return false;
                    }
                }
            }
            Some(b't') if self.b[self.i..].starts_with(b"true") => {
                self.i += 4;
                true
            }
            Some(b'f') if self.b[self.i..].starts_with(b"false") => {
                self.i += 5;
                true
            }
            Some(b'n') if self.b[self.i..].starts_with(b"null") => {
                self.i += 4;
                true
            }
            Some(_) => self.parse_number_str().is_some(),
            None => false,
        }
    }
}

struct MonsterIn {
    world_x: f32,
    world_y: f32,
    rarity: String,
    alive: bool,
    name: String,
}

struct ObjectiveIn {
    name: String,
    world_x: f32,
    world_y: f32,
    target_level_id: u32,
}

struct WorldIn {
    level_id: u32,
    level_name: String,
    act: u32,
    hero_x: f32,
    hero_y: f32,
    monsters: Vec<MonsterIn>,
    exits: Vec<ObjectiveIn>,
    waypoints: Vec<ObjectiveIn>,
    quest_goals: Vec<ObjectiveIn>,
}

fn parse_monster(sc: &mut Scanner<'_>) -> Option<MonsterIn> {
    if !sc.eat(b'{') {
        return None;
    }
    let mut m = MonsterIn {
        world_x: 0.0,
        world_y: 0.0,
        rarity: String::new(),
        alive: true,
        name: String::new(),
    };
    if sc.eat(b'}') {
        return Some(m);
    }
    loop {
        let key = sc.parse_string()?;
        if !sc.eat(b':') {
            return None;
        }
        match key.as_str() {
            "world_x" => m.world_x = sc.parse_f32()?,
            "world_y" => m.world_y = sc.parse_f32()?,
            "rarity" => m.rarity = sc.parse_string()?,
            "alive" => m.alive = sc.parse_bool()?,
            "name" => m.name = sc.parse_string()?,
            _ => {
                if !sc.skip_value() {
                    return None;
                }
            }
        }
        if sc.eat(b'}') {
            return Some(m);
        }
        if !sc.eat(b',') {
            return None;
        }
    }
}

fn parse_objective(sc: &mut Scanner<'_>) -> Option<ObjectiveIn> {
    if !sc.eat(b'{') {
        return None;
    }
    let mut o = ObjectiveIn {
        name: String::new(),
        world_x: 0.0,
        world_y: 0.0,
        target_level_id: 0,
    };
    if sc.eat(b'}') {
        return Some(o);
    }
    loop {
        let key = sc.parse_string()?;
        if !sc.eat(b':') {
            return None;
        }
        match key.as_str() {
            "name" => o.name = sc.parse_string()?,
            "world_x" => o.world_x = sc.parse_f32()?,
            "world_y" => o.world_y = sc.parse_f32()?,
            "target_level_id" => o.target_level_id = sc.parse_u32()?,
            _ => {
                if !sc.skip_value() {
                    return None;
                }
            }
        }
        if sc.eat(b'}') {
            return Some(o);
        }
        if !sc.eat(b',') {
            return None;
        }
    }
}

fn parse_array<T>(sc: &mut Scanner<'_>, mut f: impl FnMut(&mut Scanner<'_>) -> Option<T>) -> Option<Vec<T>> {
    if !sc.eat(b'[') {
        return None;
    }
    let mut out = Vec::new();
    if sc.eat(b']') {
        return Some(out);
    }
    loop {
        out.push(f(sc)?);
        if sc.eat(b']') {
            return Some(out);
        }
        if !sc.eat(b',') {
            return None;
        }
    }
}

fn parse_world(json: &str) -> Option<WorldIn> {
    let mut sc = Scanner::new(json);
    if !sc.eat(b'{') {
        return None;
    }
    let mut w = WorldIn {
        level_id: 0,
        level_name: String::new(),
        act: 0,
        hero_x: 0.0,
        hero_y: 0.0,
        monsters: Vec::new(),
        exits: Vec::new(),
        waypoints: Vec::new(),
        quest_goals: Vec::new(),
    };
    if sc.eat(b'}') {
        return Some(w);
    }
    loop {
        let key = sc.parse_string()?;
        if !sc.eat(b':') {
            return None;
        }
        match key.as_str() {
            "level_id" => w.level_id = sc.parse_u32()?,
            "level_name" => w.level_name = sc.parse_string()?,
            "act" => w.act = sc.parse_u32()?,
            "hero_x" => w.hero_x = sc.parse_f32()?,
            "hero_y" => w.hero_y = sc.parse_f32()?,
            "monsters" => w.monsters = parse_array(&mut sc, parse_monster)?,
            "exits" => w.exits = parse_array(&mut sc, parse_objective)?,
            "waypoints" => w.waypoints = parse_array(&mut sc, parse_objective)?,
            "quest_goals" => w.quest_goals = parse_array(&mut sc, parse_objective)?,
            _ => {
                if !sc.skip_value() {
                    return None;
                }
            }
        }
        if sc.eat(b'}') {
            return Some(w);
        }
        if !sc.eat(b',') {
            return None;
        }
    }
}

fn parse_path_points(json: &str) -> Option<Vec<[f32; 2]>> {
    let mut sc = Scanner::new(json);
    if !sc.eat(b'{') {
        return None;
    }
    let mut pts = Vec::new();
    let mut ok = false;
    if sc.eat(b'}') {
        return None;
    }
    loop {
        let key = sc.parse_string()?;
        if !sc.eat(b':') {
            return None;
        }
        match key.as_str() {
            "ok" => ok = sc.parse_bool()?,
            "points" => {
                pts = parse_array(&mut sc, |s| {
                    if !s.eat(b'[') {
                        return None;
                    }
                    let x = s.parse_f32()?;
                    if !s.eat(b',') {
                        return None;
                    }
                    let y = s.parse_f32()?;
                    if !s.eat(b']') {
                        return None;
                    }
                    Some([x, y])
                })?;
            }
            _ => {
                if !sc.skip_value() {
                    return None;
                }
            }
        }
        if sc.eat(b'}') {
            break;
        }
        if !sc.eat(b',') {
            return None;
        }
    }
    if ok && pts.len() >= 2 {
        Some(pts)
    } else {
        None
    }
}

fn query_host_path(from_x: f32, from_y: f32, to_x: f32, to_y: f32) -> Vec<[f32; 2]> {
    let mut req = String::with_capacity(96);
    let _ = write!(
        req,
        r#"{{"from_x":{from_x:.1},"from_y":{from_y:.1},"to_x":{to_x:.1},"to_y":{to_y:.1}}}"#
    );
    if let Some(resp) = host_dispatch_custom_hook("mod:automap.find_path", req.as_bytes()) {
        if let Ok(text) = core::str::from_utf8(&resp) {
            if let Some(pts) = parse_path_points(text) {
                return pts;
            }
        }
    }
    vec![[from_x, from_y], [to_x, to_y]]
}

fn write_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str(r#"\""#),
            '\\' => out.push_str(r#"\\"#),
            '\n' => out.push_str(r#"\n"#),
            '\r' => out.push_str(r#"\r"#),
            '\t' => out.push_str(r#"\t"#),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_rgba(out: &mut String, c: [u8; 4]) {
    let _ = write!(out, "[{},{},{},{}]", c[0], c[1], c[2], c[3]);
}

/// Rarity color & cross size mapping computed inside WebAssembly:
/// Normal (crimson), Minion (orange), Champion (blue), Unique/Elite (gold),
/// SuperUnique (magenta), Boss (bright purple-magenta).
fn monster_style(rarity: &str) -> ([u8; 4], f32, Option<&'static str>) {
    match rarity {
        "boss" => ([255, 45, 210, 255], 14.5, Some("star")),
        "super_unique" => ([235, 85, 255, 255], 12.5, Some("diamond")),
        "unique" => ([255, 215, 45, 255], 11.0, None),
        "champion" => ([75, 165, 255, 248], 9.5, None),
        "minion" => ([245, 140, 45, 230], 7.5, None),
        _ => ([220, 50, 50, 220], 6.5, None),
    }
}

fn handle_automap_overlay(input_json: &str) -> Option<String> {
    let w = parse_world(input_json)?;

    let mut crosses = String::new();
    let mut arrows = String::new();
    let mut polylines = String::new();
    let mut markers = String::new();

    // 1. Color-coded monster crosses + Boss/SuperUnique labeled markers.
    for m in &w.monsters {
        if !m.alive {
            continue;
        }
        let (rgba, size_px, badge) = monster_style(&m.rarity);
        if !crosses.is_empty() {
            crosses.push(',');
        }
        let _ = write!(
            crosses,
            r#"{{"world_x":{:.1},"world_y":{:.1},"size_px":{:.1},"rgba":"#,
            m.world_x, m.world_y, size_px
        );
        write_rgba(&mut crosses, rgba);
        crosses.push('}');

        if let Some(shape) = badge {
            if !markers.is_empty() {
                markers.push(',');
            }
            let _ = write!(
                markers,
                r#"{{"world_x":{:.1},"world_y":{:.1},"shape":"{}","rgba":"#,
                m.world_x, m.world_y, shape
            );
            write_rgba(&mut markers, rgba);
            if !m.name.is_empty() {
                markers.push_str(r#","label":"#);
                write_json_str(&mut markers, &m.name);
            }
            markers.push('}');
        }
    }

    let mut emit_objective = |obj: &ObjectiveIn, rgba: [u8; 4], shape: &str, width_px: f32, route: bool| {
        if !arrows.is_empty() {
            arrows.push(',');
        }
        let _ = write!(
            arrows,
            r#"{{"from_x":{:.1},"from_y":{:.1},"to_x":{:.1},"to_y":{:.1},"rgba":"#,
            w.hero_x, w.hero_y, obj.world_x, obj.world_y
        );
        write_rgba(&mut arrows, rgba);
        if !obj.name.is_empty() {
            arrows.push_str(r#","label":"#);
            write_json_str(&mut arrows, &obj.name);
        }
        arrows.push('}');

        if !markers.is_empty() {
            markers.push(',');
        }
        let _ = write!(
            markers,
            r#"{{"world_x":{:.1},"world_y":{:.1},"shape":"{}","rgba":"#,
            obj.world_x, obj.world_y, shape
        );
        write_rgba(&mut markers, rgba);
        if !obj.name.is_empty() {
            markers.push_str(r#","label":"#);
            write_json_str(&mut markers, &obj.name);
        }
        markers.push('}');

        if route {
            let pts = query_host_path(w.hero_x, w.hero_y, obj.world_x, obj.world_y);
            if pts.len() >= 2 {
                if !polylines.is_empty() {
                    polylines.push(',');
                }
                polylines.push_str(r#"{"points":["#);
                for (idx, p) in pts.iter().enumerate() {
                    if idx > 0 {
                        polylines.push(',');
                    }
                    let _ = write!(polylines, "[{:.1},{:.1}]", p[0], p[1]);
                }
                polylines.push_str(r#"],"rgba":"#);
                let line_rgba = [rgba[0], rgba[1], rgba[2], rgba[3].saturating_sub(30).max(160)];
                write_rgba(&mut polylines, line_rgba);
                let _ = write!(polylines, r#","width_px":{width_px:.1}}}"#);
            }
        }
    };

    // 2. Quest goals: bright gold arrow + diamond marker + walkable A* path line.
    const QUEST_COLOR: [u8; 4] = [255, 210, 35, 250];
    for q in w.quest_goals.iter().take(4) {
        emit_objective(q, QUEST_COLOR, "diamond", 3.2, true);
    }

    // 3. Level exits/warps: bright cyan arrow + square marker + walkable A* path line.
    const EXIT_COLOR: [u8; 4] = [60, 235, 245, 235];
    for e in w.exits.iter().take(6) {
        emit_objective(e, EXIT_COLOR, "square", 2.4, true);
    }

    // 4. Waypoints: electric green arrow + ring marker + walkable A* path line.
    const WP_COLOR: [u8; 4] = [70, 240, 120, 235];
    for wp in w.waypoints.iter().take(2) {
        emit_objective(wp, WP_COLOR, "ring", 2.2, true);
    }

    // Assemble mutated AutomapOverlayPayload JSON (preserving required top-level fields).
    let mut out = String::with_capacity(
        256 + crosses.len() + arrows.len() + polylines.len() + markers.len(),
    );
    out.push_str(r#"{"level_id":"#);
    let _ = write!(out, r#"{},"level_name":"#, w.level_id);
    write_json_str(&mut out, &w.level_name);
    let _ = write!(
        out,
        r#","act":{},"hero_x":{:.1},"hero_y":{:.1},"reveal_map":true,"crosses":[{}],"arrows":[{}],"polylines":[{}],"markers":[{}]}}"#,
        w.act, w.hero_x, w.hero_y, crosses, arrows, polylines, markers
    );
    Some(out)
}
