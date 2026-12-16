//! Tier 2 WebAssembly Maphack Showcase Mod (`mods/maphack/client.wasm`).
//!
//! Zero-dependency Core WebAssembly mod using the mandatory little-endian binary Automap &
//! Pathing Wasm Host ABI (`ABI_VER = 1`).
//!
//! Compile directly to `client.wasm`:
//! ```text
//! rustc --edition 2024 --target wasm32-unknown-unknown --crate-type cdylib \
//!     -C opt-level=z -C panic=abort -C strip=symbols mods/maphack/src/lib.rs -o mods/maphack/client.wasm
//! ```
//!
//! Behaviors implemented entirely inside WebAssembly via the generic client automap host API:
//! 1. Requests full automap reveal (`reveal_all = 1`) while enabled; cleanly clears when disabled.
//! 2. Draws color-coded crosses for every living monster by rarity (Normal, Minion, Champion,
//!    Unique, SuperUnique, Boss) plus labeled badges for SuperUniques and Bosses.
//! 3. Draws directional arrows, destination markers, and walkable A* pathing polylines (queried
//!    synchronously through `d2r_host::dispatch_hook("mod:automap.find_path", ...)`) toward quest
//!    goals (clustered when nearby same-name objectives overlap within 18 tiles), level exits,
//!    and waypoints, with per-level path caching and `<= 40`-vertex polyline downsampling.

#![allow(dead_code)]

const ABI_VER: u8 = 1;
const PHASE_AFTER: i32 = 2;
const LOG_INFO: i32 = 2;
const CB_AUTOMAP_OVERLAY: u32 = 1;

const OBJ_EXIT: u8 = 0;
const OBJ_WAYPOINT: u8 = 1;
const OBJ_QUEST: u8 = 2;

const SHAPE_CROSS: u8 = 0;
const SHAPE_DIAMOND: u8 = 1;
const SHAPE_CIRCLE: u8 = 2;
const SHAPE_SQUARE: u8 = 3;
const SHAPE_STAR: u8 = 4;

/// Re-query cached A* paths once the hero moves at least 4 tiles (`40.0` HD units) from the cached origin.
const PATH_REQUERY_DIST_HD: f32 = 40.0;
/// Maximum fresh A* host queries issued on a single cold overlay tick.
const MAX_NEW_PATHS_PER_TICK: usize = 4;
/// Maximum stale cached A* paths refreshed on a single tick after hero movement.
const MAX_REFRESH_PATHS_PER_TICK: usize = 2;
/// Maximum cached path entries kept for the active level.
const MAX_CACHED_PATHS: usize = 24;
/// Maximum emitted vertices per polyline after simplification/downsampling.
const MAX_POLYLINE_POINTS: usize = 40;
/// Cluster radius for deduplicating nearby same-name quest goals (18 tiles = 180.0 HD units).
const QUEST_CLUSTER_RADIUS_HD: f32 = 180.0;
const QUEST_CLUSTER_RADIUS_SQ: f32 = QUEST_CLUSTER_RADIUS_HD * QUEST_CLUSTER_RADIUS_HD;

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

/// Reusable BSS response scratch buffer for `mod:automap.find_path`.
static mut PATH_RESP_BUF: [u8; 16_384] = [0u8; 16_384];

struct CachedPath {
    target_key: [i32; 2],
    hero_at: [f32; 2],
    /// Number of vertices stored in `tail_bytes` (`pts[1..]`).
    tail_count: u16,
    /// Pre-encoded LE `f32` vertex pairs for `pts[1..]`.
    tail_bytes: Vec<u8>,
}

struct ModState {
    markers: Vec<u8>,
    marker_count: u16,
    arrows: Vec<u8>,
    arrow_count: u16,
    polylines: Vec<u8>,
    polyline_count: u16,
    scratch_pts: Vec<[f32; 2]>,
    cached_level_id: u32,
    has_level: bool,
    path_cache: Vec<CachedPath>,
}

impl ModState {
    fn new() -> Self {
        Self {
            markers: Vec::with_capacity(4096),
            marker_count: 0,
            arrows: Vec::with_capacity(1024),
            arrow_count: 0,
            polylines: Vec::with_capacity(6144),
            polyline_count: 0,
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
            16_384,
        );
        if written <= 0 {
            return None;
        }
        let len = (written as usize).min(16_384);
        Some(core::slice::from_raw_parts(buf_ptr as *const u8, len))
    }
}

fn return_mutated(mut bytes: Vec<u8>, cancel: bool) -> i64 {
    if bytes.capacity() != bytes.len() {
        bytes.shrink_to_fit();
    }
    let len = bytes.len() as u32;
    let ptr = bytes.as_mut_ptr() as u32;
    core::mem::forget(bytes);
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
    host_log(LOG_INFO, "maphack wasm mod initializing (binary ABI v1)");
    host_register_hook("automap.overlay", PHASE_AFTER, 0, CB_AUTOMAP_OVERLAY);
}

#[unsafe(no_mangle)]
pub extern "C" fn d2r_mod_shutdown() {
    with_state(|st| st.reset_cache());
    host_log(LOG_INFO, "maphack wasm mod shutting down");
}

#[unsafe(no_mangle)]
pub extern "C" fn d2r_mod_invoke(callback_id: u32, payload_ptr: i32, payload_len: i32) -> i64 {
    if callback_id != CB_AUTOMAP_OVERLAY {
        return 0;
    }
    if payload_ptr <= 0 || payload_len <= 0 {
        return -2;
    }
    let slice =
        unsafe { core::slice::from_raw_parts(payload_ptr as *const u8, payload_len as usize) };
    let Some(updated) = handle_automap_overlay(slice) else {
        return -2;
    };
    return_mutated(updated, false)
}

// ---------------------------------------------------------------------------
// Tiny little-endian binary reader & writer helpers (zero JSON, zero ASCII)
// ---------------------------------------------------------------------------

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    #[inline(always)]
    fn new(b: &'a [u8]) -> Self {
        Self { b, i: 0 }
    }

    #[inline(always)]
    fn read_u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.i)?;
        self.i += 1;
        Some(v)
    }

    #[inline(always)]
    fn read_u16(&mut self) -> Option<u16> {
        let end = self.i.checked_add(2)?;
        if end > self.b.len() {
            return None;
        }
        let v = unsafe {
            u16::from_le(core::ptr::read_unaligned(self.b.as_ptr().add(self.i) as *const u16))
        };
        self.i = end;
        Some(v)
    }

    #[inline(always)]
    fn read_u32(&mut self) -> Option<u32> {
        let end = self.i.checked_add(4)?;
        if end > self.b.len() {
            return None;
        }
        let v = unsafe {
            u32::from_le(core::ptr::read_unaligned(self.b.as_ptr().add(self.i) as *const u32))
        };
        self.i = end;
        Some(v)
    }

    #[inline(always)]
    fn read_f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.read_u32()?))
    }

    #[inline(always)]
    fn read_str_bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.read_u16()? as usize;
        let end = self.i.checked_add(len)?;
        if end > self.b.len() {
            return None;
        }
        let s = &self.b[self.i..end];
        self.i = end;
        Some(s)
    }
}

#[inline(always)]
const fn pack_rgba(c: [u8; 4]) -> u32 {
    u32::from_be_bytes(c)
}

#[inline(never)]
fn push_marker(
    st: &mut ModState,
    shape: u8,
    x: f32,
    y: f32,
    size_px: f32,
    rgba: [u8; 4],
    label: &[u8],
) {
    if st.marker_count == u16::MAX {
        return;
    }
    st.marker_count += 1;
    let l = label.len().min(u16::MAX as usize);
    st.markers.reserve(19 + l);
    let len = st.markers.len();
    unsafe {
        let p = st.markers.as_mut_ptr().add(len);
        *p = shape;
        core::ptr::write_unaligned(p.add(1) as *mut u32, x.to_bits().to_le());
        core::ptr::write_unaligned(p.add(5) as *mut u32, y.to_bits().to_le());
        core::ptr::write_unaligned(p.add(9) as *mut u32, size_px.to_bits().to_le());
        core::ptr::write_unaligned(p.add(13) as *mut u32, pack_rgba(rgba).to_le());
        core::ptr::write_unaligned(p.add(17) as *mut u16, (l as u16).to_le());
        if l > 0 {
            core::ptr::copy_nonoverlapping(label.as_ptr(), p.add(19), l);
        }
        st.markers.set_len(len + 19 + l);
    }
}

#[inline(never)]
fn push_arrow(st: &mut ModState, target_x: f32, target_y: f32, rgba: [u8; 4], label: &[u8]) {
    if st.arrow_count == u16::MAX {
        return;
    }
    st.arrow_count += 1;
    let l = label.len().min(u16::MAX as usize);
    st.arrows.reserve(14 + l);
    let len = st.arrows.len();
    unsafe {
        let p = st.arrows.as_mut_ptr().add(len);
        core::ptr::write_unaligned(p as *mut u32, target_x.to_bits().to_le());
        core::ptr::write_unaligned(p.add(4) as *mut u32, target_y.to_bits().to_le());
        core::ptr::write_unaligned(p.add(8) as *mut u32, pack_rgba(rgba).to_le());
        core::ptr::write_unaligned(p.add(12) as *mut u16, (l as u16).to_le());
        if l > 0 {
            core::ptr::copy_nonoverlapping(label.as_ptr(), p.add(14), l);
        }
        st.arrows.set_len(len + 14 + l);
    }
}

#[inline(never)]
fn push_polyline_from_tail(
    st: &mut ModState,
    hero: [f32; 2],
    tail_count: u16,
    tail_bytes: &[u8],
    rgba: [u8; 4],
    width_px: f32,
) {
    if tail_count == 0 || st.polyline_count == u16::MAX {
        return;
    }
    st.polyline_count += 1;
    let line_rgba = [rgba[0], rgba[1], rgba[2], rgba[3].saturating_sub(30).max(160)];
    let tlen = tail_bytes.len();
    st.polylines.reserve(18 + tlen);
    let len = st.polylines.len();
    unsafe {
        let p = st.polylines.as_mut_ptr().add(len);
        core::ptr::write_unaligned(p as *mut u32, pack_rgba(line_rgba).to_le());
        core::ptr::write_unaligned(p.add(4) as *mut u32, width_px.to_bits().to_le());
        core::ptr::write_unaligned(p.add(8) as *mut u16, tail_count.saturating_add(1).to_le());
        core::ptr::write_unaligned(p.add(10) as *mut u32, hero[0].to_bits().to_le());
        core::ptr::write_unaligned(p.add(14) as *mut u32, hero[1].to_bits().to_le());
        core::ptr::copy_nonoverlapping(tail_bytes.as_ptr(), p.add(18), tlen);
        st.polylines.set_len(len + 18 + tlen);
    }
}

// ---------------------------------------------------------------------------
// Monster rarity styling & binary pathing helpers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Rarity {
    Normal = 0,
    Champion = 1,
    Unique = 2,
    SuperUnique = 3,
    Boss = 4,
    Minion = 5,
}

impl Rarity {
    #[inline(always)]
    fn from_bin(b: u8) -> Self {
        match b {
            1 => Self::Champion,
            2 => Self::Unique,
            3 => Self::SuperUnique,
            4 => Self::Boss,
            5 => Self::Minion,
            _ => Self::Normal,
        }
    }
}

/// Rarity color, cross size (in pixels), and optional badge shape computed inside Wasm:
/// Normal (crimson), Minion (orange), Champion (blue), Unique/Elite (gold),
/// SuperUnique (magenta), Boss (bright purple-magenta).
#[inline(never)]
fn monster_style(rarity: Rarity) -> ([u8; 4], f32, Option<&'static str>) {
    match rarity {
        Rarity::Boss => ([255, 45, 210, 255], 14.5, Some("star")),
        Rarity::SuperUnique => ([235, 85, 255, 255], 12.5, Some("diamond")),
        Rarity::Unique => ([255, 215, 45, 255], 11.0, None),
        Rarity::Champion => ([75, 165, 255, 248], 9.5, None),
        Rarity::Minion => ([245, 140, 45, 230], 7.5, None),
        Rarity::Normal => ([220, 50, 50, 220], 6.5, None),
    }
}

struct ObjectiveIn<'a> {
    name: &'a [u8],
    x: f32,
    y: f32,
}

/// Downsamples `pts` in-place to at most `MAX_POLYLINE_POINTS` vertices and encodes `pts[1..]`
/// into compact raw LE `f32` pairs.
#[inline(never)]
fn downsample_and_encode_tail(pts: &mut Vec<[f32; 2]>) -> (u16, Vec<u8>) {
    if pts.len() > MAX_POLYLINE_POINTS {
        // Pass 1: drop near-collinear / tiny-step intermediate vertices in-place.
        let mut write = 1usize;
        let last_idx = pts.len() - 1;
        for i in 1..last_idx {
            let a = pts[write - 1];
            let b = pts[i];
            let c = pts[i + 1];
            let abx = b[0] - a[0];
            let aby = b[1] - a[1];
            if abx.abs() + aby.abs() < 1.2 {
                continue;
            }
            let acx = c[0] - a[0];
            let acy = c[1] - a[1];
            let cross = (abx * acy - aby * acx).abs();
            let ac_man = acx.abs() + acy.abs();
            // Keep vertices deviating >= ~2.5 HD units from segment AC.
            if ac_man == 0.0 || cross >= 2.5 * ac_man {
                pts[write] = b;
                write += 1;
            }
        }
        pts[write] = pts[last_idx];
        pts.truncate(write + 1);

        // Pass 2: in-place uniform stride if still above cap, always keeping start and end vertices.
        if pts.len() > MAX_POLYLINE_POINTS {
            let n = pts.len();
            let interior = MAX_POLYLINE_POINTS - 2;
            for k in 1..=interior {
                let src = (k * (n - 1)) / (interior + 1);
                pts[k] = pts[src];
            }
            pts[interior + 1] = pts[n - 1];
            pts.truncate(MAX_POLYLINE_POINTS);
        }
    }

    let tail_count = (pts.len().saturating_sub(1)).min(u16::MAX as usize) as u16;
    let byte_len = tail_count as usize * 8;
    let mut tail = Vec::<u8>::with_capacity(byte_len);
    unsafe {
        let mut p = tail.as_mut_ptr();
        for &pt in pts.iter().skip(1).take(tail_count as usize) {
            core::ptr::write_unaligned(p as *mut u32, pt[0].to_bits().to_le());
            core::ptr::write_unaligned(p.add(4) as *mut u32, pt[1].to_bits().to_le());
            p = p.add(8);
        }
        tail.set_len(byte_len);
    }
    (tail_count, tail)
}

#[inline(never)]
fn query_host_path_tail(
    scratch_pts: &mut Vec<[f32; 2]>,
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
) -> Option<(u16, Vec<u8>)> {
    let mut req = [0u8; 19];
    req[0] = ABI_VER;
    unsafe {
        let p = req.as_mut_ptr();
        core::ptr::write_unaligned(p.add(1) as *mut u32, from_x.to_bits().to_le());
        core::ptr::write_unaligned(p.add(5) as *mut u32, from_y.to_bits().to_le());
        core::ptr::write_unaligned(p.add(9) as *mut u32, to_x.to_bits().to_le());
        core::ptr::write_unaligned(p.add(13) as *mut u32, to_y.to_bits().to_le());
        core::ptr::write_unaligned(p.add(17) as *mut u16, (MAX_POLYLINE_POINTS as u16).to_le());
    }

    let resp = host_dispatch_path_hook(&req)?;
    if resp.len() < 4 || resp[0] != ABI_VER || resp[1] != 1 {
        return None;
    }
    let count = u16::from_le_bytes([resp[2], resp[3]]) as usize;
    if count < 2 || resp.len() < 4 + count * 8 {
        return None;
    }

    // Fast zero-parse copy when host already respected the <= 40 vertex cap.
    if count <= MAX_POLYLINE_POINTS {
        let tail_count = (count - 1) as u16;
        let tail_bytes = resp[12..4 + count * 8].to_vec();
        return Some((tail_count, tail_bytes));
    }

    scratch_pts.clear();
    scratch_pts.reserve(count);
    unsafe {
        let mut p = resp.as_ptr().add(4);
        let dst = scratch_pts.as_mut_ptr();
        for idx in 0..count {
            let x = f32::from_bits(u32::from_le(core::ptr::read_unaligned(p as *const u32)));
            let y = f32::from_bits(u32::from_le(core::ptr::read_unaligned(p.add(4) as *const u32)));
            dst.add(idx).write([x, y]);
            p = p.add(8);
        }
        scratch_pts.set_len(count);
    }
    Some(downsample_and_encode_tail(scratch_pts))
}

#[inline(never)]
fn encode_single_target_tail(to_x: f32, to_y: f32) -> (u16, Vec<u8>) {
    let mut tail = Vec::<u8>::with_capacity(8);
    unsafe {
        let p = tail.as_mut_ptr();
        core::ptr::write_unaligned(p as *mut u32, to_x.to_bits().to_le());
        core::ptr::write_unaligned(p.add(4) as *mut u32, to_y.to_bits().to_le());
        tail.set_len(8);
    }
    (1, tail)
}

/// Clusters nearby same-name quest goals within `QUEST_CLUSTER_RADIUS_HD` (18 tiles) into
/// a single centroid objective (e.g. collapsing all 5 Cairn Stones into one clean marker/label).
#[inline(never)]
fn deduplicate_quest_goals<'a>(goals: &[ObjectiveIn<'a>]) -> Vec<ObjectiveIn<'a>> {
    struct Cluster<'a> {
        name: &'a [u8],
        sum_x: f32,
        sum_y: f32,
        count: u32,
    }
    let mut clusters: Vec<Cluster<'a>> = Vec::with_capacity(goals.len().min(8));
    for g in goals {
        let mut merged = false;
        if !g.name.is_empty() {
            for c in &mut clusters {
                if c.name != g.name {
                    continue;
                }
                let inv = 1.0 / (c.count as f32);
                let dx = g.x - c.sum_x * inv;
                let dy = g.y - c.sum_y * inv;
                if dx * dx + dy * dy <= QUEST_CLUSTER_RADIUS_SQ {
                    c.sum_x += g.x;
                    c.sum_y += g.y;
                    c.count += 1;
                    merged = true;
                    break;
                }
            }
        }
        if !merged {
            clusters.push(Cluster {
                name: g.name,
                sum_x: g.x,
                sum_y: g.y,
                count: 1,
            });
        }
    }
    clusters
        .into_iter()
        .map(|c| {
            let inv = 1.0 / (c.count as f32);
            ObjectiveIn {
                name: c.name,
                x: c.sum_x * inv,
                y: c.sum_y * inv,
            }
        })
        .collect()
}

#[inline(never)]
fn emit_objective_entry(
    st: &mut ModState,
    hero: [f32; 2],
    obj: &ObjectiveIn<'_>,
    rgba: [u8; 4],
    shape: u8,
    size_px: f32,
    width_px: f32,
    new_queries_used: &mut usize,
    refresh_queries_used: &mut usize,
) {
    push_arrow(st, obj.x, obj.y, rgba, obj.name);
    push_marker(st, shape, obj.x, obj.y, size_px, rgba, obj.name);

    let target_key = [obj.x as i32, obj.y as i32];
    let cache_pos = st.path_cache.iter().position(|c| c.target_key == target_key);
    if let Some(pos) = cache_pos {
        let drift_x = (hero[0] - st.path_cache[pos].hero_at[0]).abs();
        let drift_y = (hero[1] - st.path_cache[pos].hero_at[1]).abs();
        let stale = drift_x >= PATH_REQUERY_DIST_HD || drift_y >= PATH_REQUERY_DIST_HD;
        if stale && *refresh_queries_used < MAX_REFRESH_PATHS_PER_TICK {
            *refresh_queries_used += 1;
            if let Some((tail_count, tail_bytes)) =
                query_host_path_tail(&mut st.scratch_pts, hero[0], hero[1], obj.x, obj.y)
            {
                st.path_cache[pos].hero_at = hero;
                st.path_cache[pos].tail_count = tail_count;
                st.path_cache[pos].tail_bytes = tail_bytes;
            }
        }
        let tail_count = st.path_cache[pos].tail_count;
        let tail_ptr = st.path_cache[pos].tail_bytes.as_ptr();
        let tail_len = st.path_cache[pos].tail_bytes.len();
        // Borrow tail_bytes cleanly without cloning; `st.polylines` is disjoint from `st.path_cache`.
        let tail_slice = unsafe { core::slice::from_raw_parts(tail_ptr, tail_len) };
        push_polyline_from_tail(st, hero, tail_count, tail_slice, rgba, width_px);
    } else if *new_queries_used < MAX_NEW_PATHS_PER_TICK {
        *new_queries_used += 1;
        let (tail_count, tail_bytes) =
            query_host_path_tail(&mut st.scratch_pts, hero[0], hero[1], obj.x, obj.y)
                .unwrap_or_else(|| encode_single_target_tail(obj.x, obj.y));
        push_polyline_from_tail(st, hero, tail_count, &tail_bytes, rgba, width_px);
        if st.path_cache.len() >= MAX_CACHED_PATHS {
            st.path_cache.remove(0);
        }
        st.path_cache.push(CachedPath {
            target_key,
            hero_at: hero,
            tail_count,
            tail_bytes,
        });
    } else {
        let (tail_count, tail_bytes) = encode_single_target_tail(obj.x, obj.y);
        push_polyline_from_tail(st, hero, tail_count, &tail_bytes, rgba, width_px);
    }
}

fn handle_automap_overlay(input_bytes: &[u8]) -> Option<Vec<u8>> {
    with_state(|st| {
        st.markers.clear();
        st.marker_count = 0;
        st.arrows.clear();
        st.arrow_count = 0;
        st.polylines.clear();
        st.polyline_count = 0;

        let mut r = Reader::new(input_bytes);
        let ver = r.read_u8()?;
        if ver != ABI_VER {
            return None;
        }
        let level_id = r.read_u32()?;
        let _act = r.read_u8()?;
        let hero_x = r.read_f32()?;
        let hero_y = r.read_f32()?;

        // 1. Living monsters -> rarity-colored crosses + Boss/SuperUnique labeled badges.
        let monster_count = r.read_u16()? as usize;
        for _ in 0..monster_count {
            let _unit_id = r.read_u32()?;
            let _class_id = r.read_u16()?;
            let rarity = Rarity::from_bin(r.read_u8()?);
            let alive = r.read_u8()?;
            let x = r.read_f32()?;
            let y = r.read_f32()?;
            let name = r.read_str_bytes()?;
            if alive != 0 {
                let (rgba, size_px, badge) = monster_style(rarity);
                push_marker(st, SHAPE_CROSS, x, y, size_px, rgba, b"");
                if let Some(badge_name) = badge {
                    let badge_shape = if badge_name.as_bytes()[0] == b's' {
                        SHAPE_STAR
                    } else {
                        SHAPE_DIAMOND
                    };
                    push_marker(st, badge_shape, x, y, size_px, rgba, name);
                }
            }
        }

        // 2. Partition objectives into exits, waypoints, and quest goals.
        let objective_count = r.read_u16()? as usize;
        let mut exits: Vec<ObjectiveIn<'_>> = Vec::with_capacity(8);
        let mut waypoints: Vec<ObjectiveIn<'_>> = Vec::with_capacity(4);
        let mut raw_quests: Vec<ObjectiveIn<'_>> = Vec::with_capacity(8);
        for _ in 0..objective_count {
            let kind = r.read_u8()?;
            let _target_level = r.read_u16()?;
            let x = r.read_f32()?;
            let y = r.read_f32()?;
            let label = r.read_str_bytes()?;
            let entry = ObjectiveIn { name: label, x, y };
            match kind {
                OBJ_EXIT => exits.push(entry),
                OBJ_WAYPOINT => waypoints.push(entry),
                OBJ_QUEST => raw_quests.push(entry),
                _ => {}
            }
        }
        if r.i != input_bytes.len() {
            return None;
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

        // 3. Quest goals (clustered): bright gold arrow + diamond marker + walkable A* path line.
        const QUEST_COLOR: [u8; 4] = [255, 210, 35, 250];
        for q in quest_goals.iter().take(4) {
            emit_objective_entry(
                st,
                hero,
                q,
                QUEST_COLOR,
                SHAPE_DIAMOND,
                14.0,
                3.2,
                &mut new_queries_used,
                &mut refresh_queries_used,
            );
        }

        // 4. Level exits/warps: bright cyan arrow + square marker + walkable A* path line.
        const EXIT_COLOR: [u8; 4] = [60, 235, 245, 235];
        for e in exits.iter().take(6) {
            emit_objective_entry(
                st,
                hero,
                e,
                EXIT_COLOR,
                SHAPE_SQUARE,
                12.0,
                2.4,
                &mut new_queries_used,
                &mut refresh_queries_used,
            );
        }

        // 5. Waypoints: electric green arrow + circle marker + walkable A* path line.
        const WP_COLOR: [u8; 4] = [70, 240, 120, 235];
        for wp in waypoints.iter().take(2) {
            emit_objective_entry(
                st,
                hero,
                wp,
                WP_COLOR,
                SHAPE_CIRCLE,
                12.0,
                2.2,
                &mut new_queries_used,
                &mut refresh_queries_used,
            );
        }

        // Assemble canonical binary response:
        // [abi_ver=1][reveal_all=1][marker_count][markers...][arrow_count][arrows...][polyline_count][polylines...]
        let mlen = st.markers.len();
        let alen = st.arrows.len();
        let plen = st.polylines.len();
        let total_len = 8 + mlen + alen + plen;
        let mut out = Vec::with_capacity(total_len);
        unsafe {
            let p = out.as_mut_ptr();
            *p = ABI_VER;
            *p.add(1) = 1;
            core::ptr::write_unaligned(p.add(2) as *mut u16, st.marker_count.to_le());
            if mlen > 0 {
                core::ptr::copy_nonoverlapping(st.markers.as_ptr(), p.add(4), mlen);
            }
            let a_off = 4 + mlen;
            core::ptr::write_unaligned(p.add(a_off) as *mut u16, st.arrow_count.to_le());
            if alen > 0 {
                core::ptr::copy_nonoverlapping(st.arrows.as_ptr(), p.add(a_off + 2), alen);
            }
            let p_off = a_off + 2 + alen;
            core::ptr::write_unaligned(p.add(p_off) as *mut u16, st.polyline_count.to_le());
            if plen > 0 {
                core::ptr::copy_nonoverlapping(st.polylines.as_ptr(), p.add(p_off + 2), plen);
            }
            out.set_len(total_len);
        }
        Some(out)
    })
}
