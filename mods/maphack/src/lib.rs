//! Tier 2 WebAssembly Maphack Showcase Mod (`mods/maphack/client.wasm`).
//!
//! Pure clean-room Core WebAssembly mod with zero external crate dependencies.
//! Compile directly to `client.wasm`:
//!
//! ```text
//! rustc --edition 2024 --target wasm32-unknown-unknown --crate-type cdylib \
//!     -C opt-level=s -C panic=abort -C strip=symbols mods/maphack/src/lib.rs -o mods/maphack/client.wasm
//! ```
//!
//! Behaviors implemented entirely inside WebAssembly via the generic client automap host API:
//! 1. Requests full automap reveal (`reveal_map: true`) while enabled; cleanly clears when disabled.
//! 2. Draws color-coded crosses for every living monster by rarity (`normal`, `minion`, `champion`,
//!    `unique`, `super_unique`, `boss`) plus labeled markers for SuperUniques and Bosses.
//! 3. Draws directional arrows, destination markers, and walkable A* pathing polylines (queried
//!    synchronously through `d2r_host::dispatch_hook("mod:automap.find_path", ...)`) toward quest
//!    goals (clustered when nearby same-name objectives overlap), level exits, and waypoints,
//!    using fixed-point integer byte scanning/formatting and pre-formatted per-level path caching
//!    to stay far below the per-call Wasm fuel budget.

#![allow(dead_code)]

const PHASE_AFTER: i32 = 2;
const LOG_INFO: i32 = 2;
const CB_AUTOMAP_OVERLAY: u32 = 1;

/// Fixed-point scale: 10 tenths per 1.0 HD unit (`HD_PER_TILE = 10.0` => 100 tenths per tile).
const TENTHS_PER_TILE: i32 = 100;
/// Re-query cached A* paths once the hero moves at least 4 tiles from the cached origin.
const PATH_REQUERY_DIST_TENTHS: i32 = 4 * TENTHS_PER_TILE;
/// Maximum fresh A* host queries issued on a single cold overlay tick.
const MAX_NEW_PATHS_PER_TICK: usize = 4;
/// Maximum stale cached A* paths refreshed on a single tick after hero movement.
const MAX_REFRESH_PATHS_PER_TICK: usize = 2;
/// Maximum cached path entries kept for the active level.
const MAX_CACHED_PATHS: usize = 24;
/// Maximum emitted vertices per polyline after simplification/downsampling.
const MAX_POLYLINE_POINTS: usize = 40;
/// Cluster radius for deduplicating nearby same-name quest goals (18 tiles = 180 HD = 1800 tenths).
const QUEST_CLUSTER_RADIUS_TENTHS: i64 = 18 * (TENTHS_PER_TILE as i64);
const QUEST_CLUSTER_RADIUS_SQ: i64 = QUEST_CLUSTER_RADIUS_TENTHS * QUEST_CLUSTER_RADIUS_TENTHS;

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

/// Reusable BSS response scratch buffer for `mod:automap.find_path` (zero per-call allocation/zeroing).
static mut PATH_RESP_BUF: [u8; 32_768] = [0u8; 32_768];

struct CachedPath {
    target_key: [i32; 2],
    hero_at: [i32; 2],
    /// Pre-formatted JSON coordinate tail `,[x1,y1],[x2,y2],...,[xn,yn]` (everything after `pts[0]`).
    tail_json: Vec<u8>,
}

struct ModState {
    path_req: Vec<u8>,
    crosses: Vec<u8>,
    arrows: Vec<u8>,
    polylines: Vec<u8>,
    markers: Vec<u8>,
    scratch_pts: Vec<[i32; 2]>,
    cached_level_id: u32,
    has_level: bool,
    path_cache: Vec<CachedPath>,
}

impl ModState {
    fn new() -> Self {
        Self {
            path_req: Vec::with_capacity(96),
            crosses: Vec::with_capacity(4096),
            arrows: Vec::with_capacity(2048),
            polylines: Vec::with_capacity(4096),
            markers: Vec::with_capacity(2048),
            scratch_pts: Vec::with_capacity(256),
            cached_level_id: 0,
            has_level: false,
            path_cache: Vec::with_capacity(MAX_CACHED_PATHS),
        }
    }

    fn reset_cache(&mut self) {
        self.has_level = false;
        self.path_cache.clear();
    }
}

static mut STATE: Option<ModState> = None;

fn with_state<R>(f: impl FnOnce(&mut ModState) -> R) -> R {
    // Core Wasm guest execution is strictly single-threaded.
    unsafe {
        let slot = &raw mut STATE;
        if (*slot).is_none() {
            *slot = Some(ModState::new());
        }
        f((*slot).as_mut().unwrap_unchecked())
    }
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

#[inline(never)]
fn host_dispatch_path_hook(payload: &[u8]) -> Option<&'static [u8]> {
    unsafe {
        let buf_ptr = (&raw mut PATH_RESP_BUF) as *mut u8;
        let written = dispatch_hook(
            "mod:automap.find_path".as_ptr() as i32,
            "mod:automap.find_path".len() as i32,
            payload.as_ptr() as i32,
            payload.len() as i32,
            buf_ptr as i32,
            32_768,
        );
        if written <= 0 {
            return None;
        }
        let len = (written as usize).min(32_768);
        Some(core::slice::from_raw_parts(buf_ptr as *const u8, len))
    }
}

fn return_mutated(mut json: Vec<u8>, cancel: bool) -> i64 {
    if json.capacity() != json.len() {
        json.shrink_to_fit();
    }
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
    with_state(|st| st.reset_cache());
    host_log(LOG_INFO, "maphack wasm mod shutting down");
}

#[unsafe(no_mangle)]
pub extern "C" fn d2r_mod_invoke(callback_id: u32, payload_ptr: i32, payload_len: i32) -> i64 {
    if callback_id != CB_AUTOMAP_OVERLAY || payload_ptr <= 0 || payload_len <= 0 {
        return 0;
    }
    let slice =
        unsafe { core::slice::from_raw_parts(payload_ptr as *const u8, payload_len as usize) };
    let Some(updated) = handle_automap_overlay(slice) else {
        return 0;
    };
    return_mutated(updated, false)
}

// ---------------------------------------------------------------------------
// Compact byte-slice fixed-point integer JSON scanner & formatter
// ---------------------------------------------------------------------------
// Helper methods are kept out-of-line (`#[inline(never)]`) so `wasmi` does not
// fold mutually-exclusive branch bodies into enclosing loop BlockFuel charges.

struct Scanner<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Scanner<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, i: 0 }
    }

    #[cold]
    #[inline(never)]
    fn skip_ws_slow(&mut self) {
        let b = self.b;
        let len = b.len();
        let mut i = self.i;
        while i < len && b[i] <= b' ' {
            i += 1;
        }
        self.i = i;
    }

    #[inline(always)]
    fn ws(&mut self) {
        if self.i < self.b.len() && self.b[self.i] <= b' ' {
            self.skip_ws_slow();
        }
    }

    #[inline(never)]
    fn eat(&mut self, ch: u8) -> bool {
        self.ws();
        if self.i < self.b.len() && self.b[self.i] == ch {
            self.i += 1;
            true
        } else {
            false
        }
    }

    /// Scans a JSON string and returns the raw inner bytes (already valid JSON-escaped UTF-8).
    #[inline(never)]
    fn parse_raw_str(&mut self) -> Option<&'a [u8]> {
        self.ws();
        let b = self.b;
        let len = b.len();
        let mut i = self.i;
        if i >= len || b[i] != b'"' {
            return None;
        }
        i += 1;
        let start = i;
        while i < len {
            let c = b[i];
            if c == b'"' {
                self.i = i + 1;
                return Some(&b[start..i]);
            }
            if c == b'\\' {
                i += 2;
                continue;
            }
            i += 1;
        }
        None
    }

    #[inline(never)]
    fn skip_number(&mut self) -> bool {
        self.ws();
        let b = self.b;
        let len = b.len();
        let start = self.i;
        let mut i = start;
        while i < len {
            let c = b[i];
            if c.wrapping_sub(b'0') <= 9 || c == b'-' || c == b'.' || c == b'+' || c == b'e' || c == b'E' {
                i += 1;
            } else {
                break;
            }
        }
        self.i = i;
        i > start
    }

    #[cold]
    #[inline(never)]
    fn parse_exponent(&mut self, mut scaled: i32) -> i32 {
        let b = self.b;
        let len = b.len();
        let mut i = self.i + 1;
        let exp_neg = i < len && b[i] == b'-';
        if exp_neg || (i < len && b[i] == b'+') {
            i += 1;
        }
        let mut exp: i32 = 0;
        while i < len {
            let d = b[i].wrapping_sub(b'0');
            if d <= 9 {
                if exp < 100 {
                    exp = exp * 10 + d as i32;
                }
                i += 1;
            } else {
                break;
            }
        }
        self.i = i;
        if exp_neg {
            if exp >= 10 {
                return 0;
            }
            for _ in 0..exp {
                scaled /= 10;
            }
        } else {
            for _ in 0..exp.min(8) {
                scaled = scaled.saturating_mul(10);
            }
        }
        scaled
    }

    /// Parses a JSON number directly into fixed-point tenths (`value * 10`) using pure integer math.
    #[inline(never)]
    fn parse_tenths(&mut self) -> Option<i32> {
        self.ws();
        let b = self.b;
        let len = b.len();
        let mut i = self.i;
        if i >= len {
            return None;
        }
        let neg = b[i] == b'-';
        if neg || b[i] == b'+' {
            i += 1;
        }
        let mut int_part: i32 = 0;
        let start_digits = i;
        while i < len {
            let d = b[i].wrapping_sub(b'0');
            if d <= 9 {
                int_part = int_part * 10 + d as i32;
                i += 1;
            } else {
                break;
            }
        }
        let mut frac1: i32 = 0;
        let mut round_up: i32 = 0;
        if i < len && b[i] == b'.' {
            i += 1;
            if i < len {
                let d1 = b[i].wrapping_sub(b'0');
                if d1 <= 9 {
                    frac1 = d1 as i32;
                    i += 1;
                    if i < len {
                        let d2 = b[i].wrapping_sub(b'0');
                        if d2 <= 9 {
                            if d2 >= 5 {
                                round_up = 1;
                            }
                            i += 1;
                            while i < len && b[i].wrapping_sub(b'0') <= 9 {
                                i += 1;
                            }
                        }
                    }
                }
            }
        }
        if i == start_digits {
            return None;
        }
        let mut scaled = int_part.saturating_mul(10).saturating_add(frac1 + round_up);
        self.i = i;
        if i < len && (b[i] == b'e' || b[i] == b'E') {
            scaled = self.parse_exponent(scaled);
        }
        Some(if neg { -scaled } else { scaled })
    }

    #[inline(never)]
    fn parse_u32(&mut self) -> Option<u32> {
        self.ws();
        let b = self.b;
        let len = b.len();
        let mut i = self.i;
        let start = i;
        let mut acc: u32 = 0;
        while i < len {
            let d = b[i].wrapping_sub(b'0');
            if d <= 9 {
                acc = acc.saturating_mul(10).saturating_add(d as u32);
                i += 1;
            } else {
                break;
            }
        }
        if i == start {
            return None;
        }
        self.i = i;
        Some(acc)
    }

    #[inline(never)]
    fn parse_bool(&mut self) -> Option<bool> {
        self.ws();
        let b = self.b;
        let i = self.i;
        if i + 4 <= b.len() && b[i] == b't' {
            self.i = i + 4;
            Some(true)
        } else if i + 5 <= b.len() && b[i] == b'f' {
            self.i = i + 5;
            Some(false)
        } else {
            None
        }
    }

    #[inline(never)]
    fn skip_value(&mut self) -> bool {
        self.ws();
        if self.i >= self.b.len() {
            return false;
        }
        match self.b[self.i] {
            b'"' => self.parse_raw_str().is_some(),
            b'{' => {
                self.i += 1;
                if self.eat(b'}') {
                    return true;
                }
                loop {
                    if self.parse_raw_str().is_none() || !self.eat(b':') || !self.skip_value() {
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
            b'[' => {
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
            b't' | b'n' if self.i + 4 <= self.b.len() => {
                self.i += 4;
                true
            }
            b'f' if self.i + 5 <= self.b.len() => {
                self.i += 5;
                true
            }
            _ => self.skip_number(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Rarity {
    Normal = 0,
    Minion = 1,
    Champion = 2,
    Unique = 3,
    SuperUnique = 4,
    Boss = 5,
}

impl Rarity {
    #[inline(never)]
    fn from_bytes(b: &[u8]) -> Self {
        match b.len() {
            4 if b[0] == b'b' => Self::Boss,
            12 if b[0] == b's' => Self::SuperUnique,
            6 if b[0] == b'u' => Self::Unique,
            8 if b[0] == b'c' => Self::Champion,
            6 if b[0] == b'm' => Self::Minion,
            _ => Self::Normal,
        }
    }
}

struct ObjectiveIn<'a> {
    name: &'a [u8],
    world_x: i32,
    world_y: i32,
}

const DIGITS2: &[u8; 200] = b"0001020304050607080910111213141516171819\
2021222324252627282930313233343536373839\
4041424344454647484950515253545556575859\
6061626364656667686970717273747576777879\
8081828384858687888990919293949596979899";

#[cold]
#[inline(never)]
fn push_u32_large(out: &mut Vec<u8>, mut v: u32) {
    let mut tmp = [0u8; 10];
    let mut pos = 10usize;
    while v >= 100 {
        let rem = (v % 100) as usize;
        v /= 100;
        pos -= 2;
        tmp[pos] = DIGITS2[rem * 2];
        tmp[pos + 1] = DIGITS2[rem * 2 + 1];
    }
    if v >= 10 {
        let rem = v as usize;
        pos -= 2;
        tmp[pos] = DIGITS2[rem * 2];
        tmp[pos + 1] = DIGITS2[rem * 2 + 1];
    } else {
        pos -= 1;
        tmp[pos] = b'0' + v as u8;
    }
    out.extend_from_slice(&tmp[pos..]);
}

#[inline(never)]
fn push_u32(out: &mut Vec<u8>, v: u32) {
    if v < 10 {
        out.push(b'0' + v as u8);
    } else if v < 100 {
        let idx = (v as usize) * 2;
        out.push(DIGITS2[idx]);
        out.push(DIGITS2[idx + 1]);
    } else if v < 10_000 {
        let hi = (v / 100) as usize;
        let lo = (v % 100) as usize;
        if hi >= 10 {
            out.push(DIGITS2[hi * 2]);
            out.push(DIGITS2[hi * 2 + 1]);
        } else {
            out.push(b'0' + hi as u8);
        }
        out.push(DIGITS2[lo * 2]);
        out.push(DIGITS2[lo * 2 + 1]);
    } else {
        push_u32_large(out, v);
    }
}

#[inline(never)]
fn push_tenths(out: &mut Vec<u8>, val: i32) {
    if val < 0 {
        out.push(b'-');
    }
    let abs = val.unsigned_abs();
    push_u32(out, abs / 10);
    let frac = (abs % 10) as u8;
    if frac != 0 {
        out.push(b'.');
        out.push(b'0' + frac);
    }
}

#[inline(never)]
fn push_rgba(out: &mut Vec<u8>, c: [u8; 4]) {
    out.push(b'[');
    push_u32(out, c[0] as u32);
    out.push(b',');
    push_u32(out, c[1] as u32);
    out.push(b',');
    push_u32(out, c[2] as u32);
    out.push(b',');
    push_u32(out, c[3] as u32);
    out.push(b']');
}

/// Rarity color, cross size (in tenths of pixels), and optional badge shape computed inside Wasm:
/// Normal (crimson), Minion (orange), Champion (blue), Unique/Elite (gold),
/// SuperUnique (magenta), Boss (bright purple-magenta).
#[inline(never)]
fn monster_style(rarity: Rarity) -> ([u8; 4], i32, Option<&'static str>) {
    match rarity {
        Rarity::Boss => ([255, 45, 210, 255], 145, Some("star")),
        Rarity::SuperUnique => ([235, 85, 255, 255], 125, Some("diamond")),
        Rarity::Unique => ([255, 215, 45, 255], 110, None),
        Rarity::Champion => ([75, 165, 255, 248], 95, None),
        Rarity::Minion => ([245, 140, 45, 230], 75, None),
        Rarity::Normal => ([220, 50, 50, 220], 65, None),
    }
}

#[inline(never)]
fn emit_monster_cross(
    crosses: &mut Vec<u8>,
    markers: &mut Vec<u8>,
    world_x: i32,
    world_y: i32,
    rarity: Rarity,
    name: &[u8],
) {
    let (rgba, size_tenths, badge) = monster_style(rarity);
    if !crosses.is_empty() {
        crosses.push(b',');
    }
    crosses.extend_from_slice(br#"{"world_x":"#);
    push_tenths(crosses, world_x);
    crosses.extend_from_slice(br#","world_y":"#);
    push_tenths(crosses, world_y);
    crosses.extend_from_slice(br#","size_px":"#);
    push_tenths(crosses, size_tenths);
    crosses.extend_from_slice(br#","rgba":"#);
    push_rgba(crosses, rgba);
    crosses.push(b'}');

    if let Some(shape) = badge {
        if !markers.is_empty() {
            markers.push(b',');
        }
        markers.extend_from_slice(br#"{"world_x":"#);
        push_tenths(markers, world_x);
        markers.extend_from_slice(br#","world_y":"#);
        push_tenths(markers, world_y);
        markers.extend_from_slice(br#","shape":""#);
        markers.extend_from_slice(shape.as_bytes());
        markers.extend_from_slice(br#"","rgba":"#);
        push_rgba(markers, rgba);
        if !name.is_empty() {
            markers.extend_from_slice(br#","label":""#);
            markers.extend_from_slice(name);
            markers.push(b'"');
        }
        markers.push(b'}');
    }
}

#[inline(never)]
fn parse_one_monster<'a>(
    sc: &mut Scanner<'a>,
    crosses: &mut Vec<u8>,
    markers: &mut Vec<u8>,
) -> bool {
    if !sc.eat(b'{') {
        return false;
    }
    let mut world_x: i32 = 0;
    let mut world_y: i32 = 0;
    let mut rarity = Rarity::Normal;
    let mut alive = true;
    let mut name: &[u8] = b"";
    if !sc.eat(b'}') {
        loop {
            let Some(key) = sc.parse_raw_str() else {
                return false;
            };
            if !sc.eat(b':') {
                return false;
            }
            let ok = match (key.len(), key.first().copied().unwrap_or(0)) {
                (7, b'w') if key[6] == b'x' => match sc.parse_tenths() {
                    Some(v) => {
                        world_x = v;
                        true
                    }
                    None => false,
                },
                (7, b'w') if key[6] == b'y' => match sc.parse_tenths() {
                    Some(v) => {
                        world_y = v;
                        true
                    }
                    None => false,
                },
                (6, b'r') => match sc.parse_raw_str() {
                    Some(r) => {
                        rarity = Rarity::from_bytes(r);
                        true
                    }
                    None => false,
                },
                (5, b'a') => match sc.parse_bool() {
                    Some(v) => {
                        alive = v;
                        true
                    }
                    None => false,
                },
                (4, b'n') => match sc.parse_raw_str() {
                    Some(s) => {
                        name = s;
                        true
                    }
                    None => false,
                },
                _ => sc.skip_value(),
            };
            if !ok {
                return false;
            }
            if sc.eat(b'}') {
                break;
            }
            if !sc.eat(b',') {
                return false;
            }
        }
    }
    if alive {
        emit_monster_cross(crosses, markers, world_x, world_y, rarity, name);
    }
    true
}

/// Streams the `monsters` JSON array directly into `crosses` and `markers` without intermediate Vecs.
#[inline(never)]
fn parse_and_emit_monsters(
    sc: &mut Scanner<'_>,
    crosses: &mut Vec<u8>,
    markers: &mut Vec<u8>,
) -> bool {
    if !sc.eat(b'[') {
        return false;
    }
    if sc.eat(b']') {
        return true;
    }
    loop {
        if !parse_one_monster(sc, crosses, markers) {
            return false;
        }
        if sc.eat(b']') {
            return true;
        }
        if !sc.eat(b',') {
            return false;
        }
    }
}

#[inline(never)]
fn parse_one_objective<'a>(sc: &mut Scanner<'a>) -> Option<ObjectiveIn<'a>> {
    if !sc.eat(b'{') {
        return None;
    }
    let mut obj = ObjectiveIn {
        name: b"",
        world_x: 0,
        world_y: 0,
    };
    if sc.eat(b'}') {
        return Some(obj);
    }
    loop {
        let key = sc.parse_raw_str()?;
        if !sc.eat(b':') {
            return None;
        }
        match (key.len(), key.first().copied().unwrap_or(0)) {
            (4, b'n') => obj.name = sc.parse_raw_str()?,
            (7, b'w') if key[6] == b'x' => obj.world_x = sc.parse_tenths()?,
            (7, b'w') if key[6] == b'y' => obj.world_y = sc.parse_tenths()?,
            _ => {
                if !sc.skip_value() {
                    return None;
                }
            }
        }
        if sc.eat(b'}') {
            return Some(obj);
        }
        if !sc.eat(b',') {
            return None;
        }
    }
}

#[inline(never)]
fn parse_objectives<'a>(sc: &mut Scanner<'a>, out: &mut Vec<ObjectiveIn<'a>>) -> bool {
    if !sc.eat(b'[') {
        return false;
    }
    if sc.eat(b']') {
        return true;
    }
    loop {
        let Some(obj) = parse_one_objective(sc) else {
            return false;
        };
        out.push(obj);
        if sc.eat(b']') {
            return true;
        }
        if !sc.eat(b',') {
            return false;
        }
    }
}

#[inline(never)]
fn parse_point_array(sc: &mut Scanner<'_>, pts: &mut Vec<[i32; 2]>) -> bool {
    if !sc.eat(b'[') {
        return false;
    }
    if sc.eat(b']') {
        return true;
    }
    loop {
        if !sc.eat(b'[') {
            return false;
        }
        let Some(x) = sc.parse_tenths() else {
            return false;
        };
        if !sc.eat(b',') {
            return false;
        }
        let Some(y) = sc.parse_tenths() else {
            return false;
        };
        if !sc.eat(b']') {
            return false;
        }
        pts.push([x, y]);
        if sc.eat(b']') {
            return true;
        }
        if !sc.eat(b',') {
            return false;
        }
    }
}

/// Fast byte-slice parser for `mod:automap.find_path` JSON response (`{"ok":true,"points":[[x,y],...]}`).
#[inline(never)]
fn parse_path_points_into(resp: &[u8], pts: &mut Vec<[i32; 2]>) -> bool {
    pts.clear();
    let mut sc = Scanner::new(resp);
    if !sc.eat(b'{') || sc.eat(b'}') {
        return false;
    }
    let mut ok = false;
    loop {
        let Some(key) = sc.parse_raw_str() else {
            return false;
        };
        if !sc.eat(b':') {
            return false;
        }
        match (key.len(), key.first().copied().unwrap_or(0)) {
            (2, b'o') => {
                let Some(v) = sc.parse_bool() else {
                    return false;
                };
                ok = v;
            }
            (6, b'p') => {
                if !parse_point_array(&mut sc, pts) {
                    return false;
                }
            }
            _ => {
                if !sc.skip_value() {
                    return false;
                }
            }
        }
        if sc.eat(b'}') {
            break;
        }
        if !sc.eat(b',') {
            return false;
        }
    }
    ok && pts.len() >= 2
}

/// Downsamples `pts` in-place to at most `MAX_POLYLINE_POINTS` vertices using pure 64-bit integer
/// math (no floats, no `i128`) and encodes `pts[1..]` into a reusable JSON tail byte slice.
#[inline(never)]
fn downsample_and_format_tail(pts: &mut Vec<[i32; 2]>) -> Vec<u8> {
    if pts.len() > MAX_POLYLINE_POINTS {
        // Pass 1: drop near-collinear / tiny-step intermediate points in-place (pure i64 math).
        let mut write = 1usize;
        let last_idx = pts.len() - 1;
        for i in 1..last_idx {
            let a = pts[write - 1];
            let b = pts[i];
            let c = pts[i + 1];
            let abx = (b[0] - a[0]) as i64;
            let aby = (b[1] - a[1]) as i64;
            if abx.abs() + aby.abs() < 12 {
                continue;
            }
            let acx = (c[0] - a[0]) as i64;
            let acy = (c[1] - a[1]) as i64;
            let cross = (abx * acy - aby * acx).abs();
            let ac_man = acx.abs() + acy.abs();
            // Keep vertices deviating >= ~2.5 HD (25 tenths) from segment AC.
            if ac_man == 0 || cross >= 25 * ac_man {
                pts[write] = b;
                write += 1;
            }
        }
        pts[write] = pts[last_idx];
        pts.truncate(write + 1);

        // Pass 2: uniform stride if still above cap, always keeping start and end vertices.
        if pts.len() > MAX_POLYLINE_POINTS {
            let n = pts.len();
            let interior = MAX_POLYLINE_POINTS - 2;
            let mut out = Vec::with_capacity(MAX_POLYLINE_POINTS);
            out.push(pts[0]);
            for k in 1..=interior {
                out.push(pts[(k * (n - 1)) / (interior + 1)]);
            }
            out.push(pts[n - 1]);
            *pts = out;
        }
    }

    let mut tail = Vec::with_capacity(pts.len() * 14);
    for &p in pts.iter().skip(1) {
        tail.extend_from_slice(b",[");
        push_tenths(&mut tail, p[0]);
        tail.push(b',');
        push_tenths(&mut tail, p[1]);
        tail.push(b']');
    }
    tail
}

#[inline(never)]
fn query_host_path_tail(
    req_buf: &mut Vec<u8>,
    scratch_pts: &mut Vec<[i32; 2]>,
    from_x: i32,
    from_y: i32,
    to_x: i32,
    to_y: i32,
) -> Option<Vec<u8>> {
    req_buf.clear();
    req_buf.extend_from_slice(br#"{"from_x":"#);
    push_tenths(req_buf, from_x);
    req_buf.extend_from_slice(br#","from_y":"#);
    push_tenths(req_buf, from_y);
    req_buf.extend_from_slice(br#","to_x":"#);
    push_tenths(req_buf, to_x);
    req_buf.extend_from_slice(br#","to_y":"#);
    push_tenths(req_buf, to_y);
    req_buf.push(b'}');
    let resp = host_dispatch_path_hook(req_buf)?;
    if !parse_path_points_into(resp, scratch_pts) {
        return None;
    }
    Some(downsample_and_format_tail(scratch_pts))
}

#[inline(never)]
fn format_single_target_tail(to_x: i32, to_y: i32) -> Vec<u8> {
    let mut tail = Vec::with_capacity(20);
    tail.extend_from_slice(b",[");
    push_tenths(&mut tail, to_x);
    tail.push(b',');
    push_tenths(&mut tail, to_y);
    tail.push(b']');
    tail
}

/// Clusters nearby same-name quest goals within `QUEST_CLUSTER_RADIUS_TENTHS` (18 tiles) into
/// a single centroid objective (e.g. collapsing all 5 Cairn Stones into one clean marker/label).
#[inline(never)]
fn deduplicate_quest_goals<'a>(goals: &[ObjectiveIn<'a>]) -> Vec<ObjectiveIn<'a>> {
    struct Cluster<'a> {
        name: &'a [u8],
        sum_x: i64,
        sum_y: i64,
        count: i64,
    }
    let mut clusters: Vec<Cluster<'a>> = Vec::with_capacity(goals.len().min(8));
    for g in goals {
        let mut merged = false;
        if !g.name.is_empty() {
            for c in &mut clusters {
                if c.name != g.name {
                    continue;
                }
                let cx = c.sum_x / c.count;
                let cy = c.sum_y / c.count;
                let dx = g.world_x as i64 - cx;
                let dy = g.world_y as i64 - cy;
                if dx * dx + dy * dy <= QUEST_CLUSTER_RADIUS_SQ {
                    c.sum_x += g.world_x as i64;
                    c.sum_y += g.world_y as i64;
                    c.count += 1;
                    merged = true;
                    break;
                }
            }
        }
        if !merged {
            clusters.push(Cluster {
                name: g.name,
                sum_x: g.world_x as i64,
                sum_y: g.world_y as i64,
                count: 1,
            });
        }
    }
    clusters
        .into_iter()
        .map(|c| ObjectiveIn {
            name: c.name,
            world_x: (c.sum_x / c.count) as i32,
            world_y: (c.sum_y / c.count) as i32,
        })
        .collect()
}

#[inline(never)]
fn push_polyline_from_tail(
    polylines: &mut Vec<u8>,
    hero: [i32; 2],
    tail_json: &[u8],
    rgba: [u8; 4],
    width_tenths: i32,
) {
    if tail_json.is_empty() {
        return;
    }
    if !polylines.is_empty() {
        polylines.push(b',');
    }
    polylines.extend_from_slice(br#"{"points":[["#);
    push_tenths(polylines, hero[0]);
    polylines.push(b',');
    push_tenths(polylines, hero[1]);
    polylines.push(b']');
    polylines.extend_from_slice(tail_json);
    polylines.extend_from_slice(br#"],"rgba":"#);
    let line_rgba = [rgba[0], rgba[1], rgba[2], rgba[3].saturating_sub(30).max(160)];
    push_rgba(polylines, line_rgba);
    polylines.extend_from_slice(br#","width_px":"#);
    push_tenths(polylines, width_tenths);
    polylines.push(b'}');
}

#[inline(never)]
fn emit_objective_entry(
    st: &mut ModState,
    hero: [i32; 2],
    obj: &ObjectiveIn<'_>,
    rgba: [u8; 4],
    shape: &str,
    width_tenths: i32,
    new_queries_used: &mut usize,
    refresh_queries_used: &mut usize,
) {
    if !st.arrows.is_empty() {
        st.arrows.push(b',');
    }
    st.arrows.extend_from_slice(br#"{"from_x":"#);
    push_tenths(&mut st.arrows, hero[0]);
    st.arrows.extend_from_slice(br#","from_y":"#);
    push_tenths(&mut st.arrows, hero[1]);
    st.arrows.extend_from_slice(br#","to_x":"#);
    push_tenths(&mut st.arrows, obj.world_x);
    st.arrows.extend_from_slice(br#","to_y":"#);
    push_tenths(&mut st.arrows, obj.world_y);
    st.arrows.extend_from_slice(br#","rgba":"#);
    push_rgba(&mut st.arrows, rgba);
    if !obj.name.is_empty() {
        st.arrows.extend_from_slice(br#","label":""#);
        st.arrows.extend_from_slice(obj.name);
        st.arrows.push(b'"');
    }
    st.arrows.push(b'}');

    if !st.markers.is_empty() {
        st.markers.push(b',');
    }
    st.markers.extend_from_slice(br#"{"world_x":"#);
    push_tenths(&mut st.markers, obj.world_x);
    st.markers.extend_from_slice(br#","world_y":"#);
    push_tenths(&mut st.markers, obj.world_y);
    st.markers.extend_from_slice(br#","shape":""#);
    st.markers.extend_from_slice(shape.as_bytes());
    st.markers.extend_from_slice(br#"","rgba":"#);
    push_rgba(&mut st.markers, rgba);
    if !obj.name.is_empty() {
        st.markers.extend_from_slice(br#","label":""#);
        st.markers.extend_from_slice(obj.name);
        st.markers.push(b'"');
    }
    st.markers.push(b'}');

    let target_key = [obj.world_x / 10, obj.world_y / 10];
    let cache_pos = st.path_cache.iter().position(|c| c.target_key == target_key);
    if let Some(pos) = cache_pos {
        let drift_x = (hero[0] - st.path_cache[pos].hero_at[0]).abs();
        let drift_y = (hero[1] - st.path_cache[pos].hero_at[1]).abs();
        let stale = drift_x >= PATH_REQUERY_DIST_TENTHS || drift_y >= PATH_REQUERY_DIST_TENTHS;
        if stale && *refresh_queries_used < MAX_REFRESH_PATHS_PER_TICK {
            *refresh_queries_used += 1;
            if let Some(tail) = query_host_path_tail(
                &mut st.path_req,
                &mut st.scratch_pts,
                hero[0],
                hero[1],
                obj.world_x,
                obj.world_y,
            ) {
                st.path_cache[pos].hero_at = hero;
                st.path_cache[pos].tail_json = tail;
            }
        }
        push_polyline_from_tail(
            &mut st.polylines,
            hero,
            &st.path_cache[pos].tail_json,
            rgba,
            width_tenths,
        );
    } else if *new_queries_used < MAX_NEW_PATHS_PER_TICK {
        *new_queries_used += 1;
        let tail = query_host_path_tail(
            &mut st.path_req,
            &mut st.scratch_pts,
            hero[0],
            hero[1],
            obj.world_x,
            obj.world_y,
        )
        .unwrap_or_else(|| format_single_target_tail(obj.world_x, obj.world_y));
        push_polyline_from_tail(&mut st.polylines, hero, &tail, rgba, width_tenths);
        if st.path_cache.len() >= MAX_CACHED_PATHS {
            st.path_cache.remove(0);
        }
        st.path_cache.push(CachedPath {
            target_key,
            hero_at: hero,
            tail_json: tail,
        });
    } else {
        // Cold-tick fallback guide until the next tick fills remaining cache slots.
        let tail = format_single_target_tail(obj.world_x, obj.world_y);
        push_polyline_from_tail(&mut st.polylines, hero, &tail, rgba, width_tenths);
    }
}

fn handle_automap_overlay(input_bytes: &[u8]) -> Option<Vec<u8>> {
    with_state(|st| {
        st.crosses.clear();
        st.arrows.clear();
        st.polylines.clear();
        st.markers.clear();

        let mut sc = Scanner::new(input_bytes);
        if !sc.eat(b'{') {
            return None;
        }
        let mut level_id: u32 = 0;
        let mut level_name: &[u8] = b"";
        let mut act: u32 = 0;
        let mut hero_x: i32 = 0;
        let mut hero_y: i32 = 0;
        let mut exits: Vec<ObjectiveIn<'_>> = Vec::with_capacity(8);
        let mut waypoints: Vec<ObjectiveIn<'_>> = Vec::with_capacity(4);
        let mut raw_quests: Vec<ObjectiveIn<'_>> = Vec::with_capacity(8);

        if !sc.eat(b'}') {
            loop {
                let key = sc.parse_raw_str()?;
                if !sc.eat(b':') {
                    return None;
                }
                match (key.len(), key.first().copied().unwrap_or(0)) {
                    (8, b'l') => level_id = sc.parse_u32()?,
                    (10, b'l') => level_name = sc.parse_raw_str()?,
                    (3, b'a') => act = sc.parse_u32()?,
                    (6, b'h') if key[5] == b'x' => hero_x = sc.parse_tenths()?,
                    (6, b'h') if key[5] == b'y' => hero_y = sc.parse_tenths()?,
                    (8, b'm') => {
                        if !parse_and_emit_monsters(&mut sc, &mut st.crosses, &mut st.markers) {
                            return None;
                        }
                    }
                    (5, b'e') => {
                        if !parse_objectives(&mut sc, &mut exits) {
                            return None;
                        }
                    }
                    (9, b'w') => {
                        if !parse_objectives(&mut sc, &mut waypoints) {
                            return None;
                        }
                    }
                    (11, b'q') => {
                        if !parse_objectives(&mut sc, &mut raw_quests) {
                            return None;
                        }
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
        }

        if !st.has_level || st.cached_level_id != level_id {
            st.cached_level_id = level_id;
            st.has_level = true;
            st.path_cache.clear();
        }

        let quest_goals = deduplicate_quest_goals(&raw_quests);
        let mut new_queries_used = 0usize;
        let mut refresh_queries_used = 0usize;
        let hero = [hero_x, hero_y];

        // 2. Quest goals (clustered): bright gold arrow + diamond marker + walkable A* path line.
        const QUEST_COLOR: [u8; 4] = [255, 210, 35, 250];
        for q in quest_goals.iter().take(4) {
            emit_objective_entry(
                st,
                hero,
                q,
                QUEST_COLOR,
                "diamond",
                32,
                &mut new_queries_used,
                &mut refresh_queries_used,
            );
        }

        // 3. Level exits/warps: bright cyan arrow + square marker + walkable A* path line.
        const EXIT_COLOR: [u8; 4] = [60, 235, 245, 235];
        for e in exits.iter().take(6) {
            emit_objective_entry(
                st,
                hero,
                e,
                EXIT_COLOR,
                "square",
                24,
                &mut new_queries_used,
                &mut refresh_queries_used,
            );
        }

        // 4. Waypoints: electric green arrow + ring marker + walkable A* path line.
        const WP_COLOR: [u8; 4] = [70, 240, 120, 235];
        for wp in waypoints.iter().take(2) {
            emit_objective_entry(
                st,
                hero,
                wp,
                WP_COLOR,
                "ring",
                22,
                &mut new_queries_used,
                &mut refresh_queries_used,
            );
        }

        // Assemble mutated AutomapOverlayPayload JSON (preserving required top-level fields).
        let cap = 160
            + level_name.len()
            + st.crosses.len()
            + st.arrows.len()
            + st.polylines.len()
            + st.markers.len();
        let mut out = Vec::with_capacity(cap);
        out.extend_from_slice(br#"{"level_id":"#);
        push_u32(&mut out, level_id);
        out.extend_from_slice(br#","level_name":""#);
        out.extend_from_slice(level_name);
        out.extend_from_slice(br#"","act":"#);
        push_u32(&mut out, act);
        out.extend_from_slice(br#","hero_x":"#);
        push_tenths(&mut out, hero_x);
        out.extend_from_slice(br#","hero_y":"#);
        push_tenths(&mut out, hero_y);
        out.extend_from_slice(br#","reveal_map":true,"crosses":["#);
        out.extend_from_slice(&st.crosses);
        out.extend_from_slice(br#"],"arrows":["#);
        out.extend_from_slice(&st.arrows);
        out.extend_from_slice(br#"],"polylines":["#);
        out.extend_from_slice(&st.polylines);
        out.extend_from_slice(br#"],"markers":["#);
        out.extend_from_slice(&st.markers);
        out.extend_from_slice(br#"]}"#);
        Some(out)
    })
}
