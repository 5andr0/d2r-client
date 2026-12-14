//! Select a footstep surface from the terrain layer under a unit. Adjust both horizontal
//! coordinates by the height-dependent shift, wrap to the 180-unit terrain ring, then
//! read the layer from the high nibble of the composite's blue channel.
//!
//! The material is the `FootstepMaterial` of that index in the biome json `terrainLayers`. These
//! are the layer tables the window's composite used: the window's single biome, else
//! act1_outdoors. This follows the window producer's rule.
//!
//! Sampling assumptions
//! - Query the CPU map synchronously per step. The game's readback latency and query
//!   cadence are unknown, so matching results are an assumption.
//! - Use the unit's height on the highest terrain surface. Assume it agrees with the
//!   bilinear height sample to within one texel (0.078 HD units).
//! - Each prepared window keeps its u5 layer nibbles, run-length coded per ring row. The window
//!   whose bounds hold (x, z) deepest inside answers (AUTHORED choice; its ring covers the window
//!   plus 2 tiles).
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Ring outputs u4 / u5: 2304^2 texels over 180 HD units (terrain_cache RING_TILES 18 x 10).
pub const RING_TEXELS: usize = 2304;
pub const RING_SPAN: f32 = 180.0;
/// `cs_terrain_query_c` height shift factor (both axes).
pub const QUERY_SHIFT: f32 = 1.224745;
/// Fallback biome of windows with mixed or no biome (window producer, terrain_packet).
pub const BASE_BIOME: &str = "act1_outdoors";

/// One window's terrain layer map.
pub struct LayerMap {
    /// Window bounds [x0, z0, x1, z1] (HD).
    pub bounds: [f32; 4],
    /// Biome stem whose `terrainLayers` the window's composite used.
    pub biome: String,
    /// Per ring row: runs `(first column << 4) | layer` (column < 2304 and a 4-bit layer fit 16 bits).
    rows: Vec<Box<[u16]>>,
}

impl LayerMap {
    /// From the u5 texels (mip 0, row-major `RING_TEXELS`^2). `float`: RGBA32F texels, else RGBA8.
    pub fn from_u5(bounds: [f32; 4], biome: String, texels: &[u8], float: bool) -> Result<Self, String> {
        let bpt = if float { 16 } else { 4 };
        if texels.len() < RING_TEXELS * RING_TEXELS * bpt {
            return Err(format!("u5 has {} bytes, want {}", texels.len(), RING_TEXELS * RING_TEXELS * bpt));
        }
        let layer = |i: usize| -> u32 {
            if float {
                let o = i * 16 + 8;
                let b = f32::from_le_bytes(texels[o..o + 4].try_into().unwrap());
                // HLSL `ftou`: truncation, negatives / NaN to 0.
                ((b * 255.0).max(0.0) as u32) >> 4
            } else {
                u32::from(texels[i * 4 + 2]) >> 4
            }
        };
        let mut rows = Vec::with_capacity(RING_TEXELS);
        let mut run = Vec::new();
        for y in 0..RING_TEXELS {
            run.clear();
            let mut last = u32::MAX;
            for x in 0..RING_TEXELS {
                let l = layer(y * RING_TEXELS + x);
                if l != last {
                    run.push(((x as u32) << 4 | (l & 15)) as u16);
                    last = l;
                }
            }
            rows.push(run.clone().into_boxed_slice());
        }
        Ok(Self { bounds, biome, rows })
    }

    /// Bytes held by the runs.
    pub fn bytes(&self) -> usize {
        self.rows.iter().map(|r| r.len() * 2).sum::<usize>() + self.rows.len() * 16
    }

    /// The texel `(column, row)` and layer index the query reads for a unit at `at` (HD x, y, z).
    pub fn query(&self, at: [f32; 3]) -> ([usize; 2], u32) {
        let t = texel(at);
        let row = &self.rows[t[1]];
        let i = row.partition_point(|r| (r >> 4) as usize <= t[0]).saturating_sub(1);
        (t, row.get(i).map_or(0, |r| u32::from(r & 15)))
    }

    /// How deep (x, z) lies inside the bounds (negative: outside).
    fn depth(&self, x: f32, z: f32) -> f32 {
        let b = self.bounds;
        (x - b[0]).min(b[2] - x).min(z - b[1]).min(b[3] - z)
    }
}

/// The ring texel the query loads for a unit at `at`: height shift, then `frac(p / 180) * 2304`
/// (the ring origin is a multiple of 180, so it drops out of the fraction).
pub fn texel(at: [f32; 3]) -> [usize; 2] {
    let shift = at[1] * QUERY_SHIFT;
    let f = |v: f32| {
        let u = (v - shift) / RING_SPAN;
        let u = u - u.floor();
        ((u * RING_TEXELS as f32) as usize).min(RING_TEXELS - 1)
    };
    [f(at[0]), f(at[2])]
}

static LAYERS: Mutex<BTreeMap<String, Arc<LayerMap>>> = Mutex::new(BTreeMap::new());

/// Keep a window's layer map (replaces an older one of the same key).
pub fn insert(key: &str, m: LayerMap) {
    if let Ok(mut l) = LAYERS.lock() {
        l.insert(key.to_owned(), Arc::new(m));
    }
}

/// Drop a window's layer map (window evicted). Returns the bytes it held.
pub fn remove(key: &str) -> Option<usize> {
    LAYERS.lock().ok()?.remove(key).map(|m| m.bytes())
}

/// The window that answers for (x, z), with its key.
pub fn window_at(x: f32, z: f32) -> Option<(String, Arc<LayerMap>)> {
    let l = LAYERS.lock().ok()?;
    l.iter().filter(|(_, m)| m.depth(x, z) >= 0.0).max_by(|a, b| a.1.depth(x, z).total_cmp(&b.1.depth(x, z))).map(|(k, m)| (k.clone(), m.clone()))
}

/// (windows, bytes) held.
pub fn stats() -> (usize, usize) {
    LAYERS.lock().map(|l| (l.len(), l.values().map(|m| m.bytes()).sum())).unwrap_or_default()
}

/// Decode the prepared window's terrain ring t36 (u5, mip 0) without publishing it.
pub fn decode_window(bounds: [f32; 4], biome: String, src: &d2r_map::renderer_prep::RendererPrepared) -> Result<LayerMap, String> {
    use d2r_map::renderer_prep::TextureFormat as F;
    let packet = src.packet(0).map_err(|e| e.to_string())?;
    let terrain = packet.terrain();
    let b = terrain.bindings().iter().find(|b| b.slot() == 36).ok_or("terrain ring t36 absent")?;
    let tex = b.texture();
    let d = tex.descriptor();
    if d.width as usize != RING_TEXELS || d.height as usize != RING_TEXELS {
        return Err(format!("terrain ring t36 is {}x{}, want {RING_TEXELS}^2", d.width, d.height));
    }
    let float = match d.format {
        F::Rgba8Unorm => false,
        F::Rgba32Float => true,
        f => return Err(format!("terrain ring t36 format {f:?}")),
    };
    let mip0 = tex.subresources().first().ok_or("terrain ring t36 has no mip 0")?;
    let mut bytes = vec![0u8; mip0.len() as usize];
    mip0.read_exact_at(0, &mut bytes).map_err(|e| e.to_string())?;
    LayerMap::from_u5(bounds, biome, &bytes, float)
}

/// Install a decoded map after its owner's window ticket has been accepted.
pub fn admit_window(key: &str, m: LayerMap) -> (usize, usize) {
    let runs = m.rows.iter().map(|r| r.len()).sum();
    let held = m.bytes();
    insert(key, m);
    (runs, held)
}

#[cfg(test)]
mod footstep_tests {
    use super::*;

    fn ring(layer_of: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        let mut b = vec![0u8; RING_TEXELS * RING_TEXELS * 4];
        for y in 0..RING_TEXELS {
            for x in 0..RING_TEXELS {
                // Blue = (layer << 4) | the composite's low nibble (cb7[24].x), here 5.
                b[(y * RING_TEXELS + x) * 4 + 2] = layer_of(x, y) << 4 | 5;
            }
        }
        b
    }

    #[test]
    fn live_handoff_keeps_surface_lookup_across_the_ring_aligned_shift() {
        let raw = ring(|x, z| if x + z < 2222 { 3 } else { 10 });
        let a = LayerMap::from_u5([3040., 160., 3200., 320.], BASE_BIOME.into(), &raw, false).unwrap();
        let b = LayerMap::from_u5([-2720., 160., -2560., 320.], BASE_BIOME.into(), &raw, false).unwrap();
        let keys = ("live-handoff-old-surface-test", "live-handoff-new-surface-test");
        assert_eq!(admit_window(keys.0, a), admit_window(keys.1, b));
        let old = window_at(3041., 283.).unwrap();
        let new = window_at(-2719., 283.).unwrap();
        assert_eq!((&old.0[..], &new.0[..]), keys);
        let old_query = old.1.query([3041., 0., 283.]);
        let new_query = new.1.query([-2719., 0., 283.]);
        assert_eq!(old_query, new_query);
        assert_eq!(old.1.biome, new.1.biome);
        assert!(remove(keys.0).is_some() && remove(keys.1).is_some());
    }

    /// The query texel: height shift on both axes, toroidal `frac(p / 180) * 2304`.
    #[test]
    fn query_texel_shift_and_wrap() {
        assert_eq!(texel([0.0, 0.0, 0.0]), [0, 0]);
        assert_eq!(texel([90.0, 0.0, 45.0]), [1152, 576]);
        // One ring further: same texel.
        assert_eq!(texel([270.0, 0.0, 225.0]), [1152, 576]);
        // y = 10: both axes move by -12.24745 HD units = -156.77 texels.
        assert_eq!(texel([90.0, 10.0, 45.0]), [995, 419]);
        // Negative positions wrap.
        assert_eq!(texel([-1.0, 0.0, -1.0]), [2291, 2291]);
    }

    /// Run-length coded layers give the texel's high nibble of u5 blue.
    #[test]
    fn layer_runs() {
        let b = ring(|x, y| if x < 1000 { 6 } else if y < 500 { 9 } else { 1 });
        let m = LayerMap::from_u5([0.0, 0.0, 160.0, 160.0], BASE_BIOME.into(), &b, false).unwrap();
        assert_eq!(m.query([10.0, 0.0, 10.0]).1, 6);
        assert_eq!(m.query([100.0, 0.0, 10.0]).1, 9);
        assert_eq!(m.query([100.0, 0.0, 100.0]).1, 1);
        // Column 999 / 1000 edge: 1000 texels = 78.125 HD units.
        assert_eq!(m.query([78.12, 0.0, 100.0]).1, 6);
        assert_eq!(m.query([78.13, 0.0, 100.0]).1, 1);
        assert!(m.bytes() < 64 * 1024, "{}", m.bytes());
        // RGBA32F form: blue (layer << 4 | 5) / 255.
        let mut f = vec![0u8; RING_TEXELS * RING_TEXELS * 16];
        for i in 0..RING_TEXELS * RING_TEXELS {
            let v = f32::from(b[i * 4 + 2]) / 255.0;
            f[i * 16 + 8..i * 16 + 12].copy_from_slice(&v.to_le_bytes());
        }
        let mf = LayerMap::from_u5([0.0, 0.0, 160.0, 160.0], BASE_BIOME.into(), &f, true).unwrap();
        for p in [[10.0, 0.0, 10.0], [100.0, 0.0, 10.0], [100.0, 0.0, 100.0], [78.12, 0.0, 100.0]] {
            assert_eq!(mf.query(p).1, m.query(p).1, "{p:?}");
        }
    }

    /// The window holding (x, z) deepest inside answers.
    #[test]
    fn deepest_window_answers() {
        let b = ring(|_, _| 7);
        insert("test-a", LayerMap::from_u5([-10000.0, -10000.0, -9840.0, -9840.0], BASE_BIOME.into(), &b, false).unwrap());
        insert("test-b", LayerMap::from_u5([-9850.0, -10000.0, -9690.0, -9840.0], "act1_campfire".into(), &b, false).unwrap());
        assert_eq!(window_at(-9845.0, -9900.0).unwrap().0, "test-b");
        assert_eq!(window_at(-9900.0, -9900.0).unwrap().0, "test-a");
        assert!(window_at(-20000.0, 0.0).is_none());
        // Evicted window: its map goes, the other answers again.
        let held = remove("test-b").unwrap();
        assert_eq!(held, LayerMap::from_u5([0.0; 4], String::new(), &b, false).unwrap().bytes());
        assert_eq!(window_at(-9845.0, -9900.0).unwrap().0, "test-a");
        assert!(remove("test-b").is_none());
        remove("test-a");
    }
}
