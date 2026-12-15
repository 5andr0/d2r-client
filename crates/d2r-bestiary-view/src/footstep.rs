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
use std::sync::Arc;

/// Ring outputs u4 / u5: 2304^2 texels over 180 HD units (terrain_cache RING_TILES 18 x 10).
pub const RING_TEXELS: usize = d2r_render::footprint::layers::RING_TEXELS;
pub const RING_SPAN: f32 = d2r_render::footprint::layers::RING_SPAN;
/// `cs_terrain_query_c` height shift factor (both axes).
pub const QUERY_SHIFT: f32 = d2r_render::footprint::layers::QUERY_SHIFT;
/// Fallback biome of windows with mixed or no biome (window producer, terrain_packet).
pub const BASE_BIOME: &str = d2r_render::footprint::layers::BASE_BIOME;

/// Shared packed terrain layer map (single copy shared with footprint VFX).
pub type LayerMap = d2r_render::footprint::layers::LayerMap;

/// The ring texel the query loads for a unit at `at`: height shift, then `frac(p / 180) * 2304`
/// (the ring origin is a multiple of 180, so it drops out of the fraction).
pub fn texel(at: [f32; 3]) -> [usize; 2] {
    d2r_render::footprint::layers::texel_with(at, [0, 0])
}

/// Keep a window's layer map in the shared store (replaces an older one of the same key).
pub fn insert(key: &str, m: LayerMap) {
    d2r_render::footprint::layers::insert(key, m);
}

/// Drop a window's layer map from the shared store (window evicted). Returns the bytes it held.
pub fn remove(key: &str) -> Option<usize> {
    d2r_render::footprint::layers::remove(key)
}

/// The window that answers for (x, z), with its key, from the shared store.
pub fn window_at(x: f32, z: f32) -> Option<(String, Arc<LayerMap>)> {
    d2r_render::footprint::layers::window_at(x, z)
}

/// (windows, bytes) held in the shared store.
pub fn stats() -> (usize, usize) {
    d2r_render::footprint::layers::live_stats()
}

/// Decode the prepared window's terrain ring t36 (u5, mip 0) without publishing it.
pub fn decode_window(bounds: [f32; 4], biome: String, src: &d2r_map::renderer_prep::RendererPrepared) -> Result<LayerMap, String> {
    d2r_render::footprint::layers::decode_window(bounds, biome, src)
}

/// Install a decoded map into the shared store after its owner's window ticket has been accepted.
pub fn admit_window(key: &str, m: LayerMap) -> (usize, usize) {
    let strips = m.strip_count();
    let held = m.bytes();
    insert(key, m);
    (strips, held)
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
