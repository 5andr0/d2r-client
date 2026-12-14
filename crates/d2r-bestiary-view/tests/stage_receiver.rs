//! The copied view is excluded from lib tests. Exercise its production receiver
//! selection, packet mask lookup and upload layout without a graphics device.
#[path = "../src/bestiary_stage_receiver.rs"]
mod receiver;

use d2r_map::generation::window_packets::packet::DrawReceipt;
use d2r_render::{map_decal_receiver::DECAL_GRID_BYTES, map_lights, terrain_decals};

#[test]
fn stage_receiver_only_unshadowed_acts_with_model_decals_enabled() {
    for act in 0..=6 {
        assert_eq!(
            receiver::requested(act, false, true),
            matches!(act, 1 | 4 | 5)
        );
        assert!(!receiver::requested(act, true, true));
        assert!(!receiver::requested(act, false, false));
        assert!(!receiver::requested(act, true, false));
    }
}

#[test]
fn stage_receiver_only_explicit_packet_masks_on_standard_draws() {
    let rows = [
        Some(19),
        Some(1),
        Some(17),
        None,
        Some(2),
        Some(16),
        Some(19),
    ]
    .map(|light_mask| DrawReceipt {
        light_mask,
        ..Default::default()
    });
    // Missing mesh 2, an unknown mask, the first alpha draw and bad indices.
    let meshes = [1, 3, 4, 5, 6, 7, 0, 9];
    assert_eq!(
        receiver::receivers(meshes.into_iter(), Some(6), &rows),
        [true, true, false, false, true, false, false, false]
    );
    assert_eq!(
        receiver::receivers([7, 2, 9].into_iter(), None, &rows),
        [true, false, false]
    );
}

#[test]
fn stage_receiver_tiled_decal_prefix_keeps_unassigned_spots() {
    let mut base = map_lights::LightGrid {
        count: ((1u32 << 6) | (1 << 16)).to_le_bytes(),
        grid: vec![0; map_lights::GRID_BYTES],
        data: vec![0x35; map_lights::POINT_RECORD + 64],
    };
    base.grid[4..8].copy_from_slice(&3u32.to_le_bytes());
    let selector = map_lights::POINT_RECORD + 32;
    base.data[selector..selector + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let decals = [[0x71; 112]; 3];
    let cell = terrain_decals::prepend(&base, &decals).unwrap();
    let tiled = receiver::TiledGrid::from_cell(cell);
    assert_eq!(tiled.counts.len() as u64, DECAL_GRID_BYTES[0]);
    assert_eq!(tiled.indices.len() as u64, DECAL_GRID_BYTES[1]);
    assert!(tiled.data.len() as u64 <= DECAL_GRID_BYTES[2]);
    let count = u32::from_le_bytes(base.count) | 3;
    assert!(
        tiled
            .counts
            .chunks_exact(4)
            .all(|word| word == count.to_le_bytes())
    );
    for tile in tiled.indices.chunks_exact(map_lights::GRID_BYTES) {
        for (word, index) in tile.chunks_exact(4).zip([0u32, 7, 14, 21, 24]) {
            assert_eq!(word, index.to_le_bytes());
        }
    }
    assert_eq!(&tiled.data[..3 * 112], decals.as_flattened());
    assert_eq!(&tiled.data[3 * 112..], base.data.as_slice());
}

#[test]
fn installed_stone_decal_receiver_wgsl_carries_single_ring_period_anchor() {
    d2r_assets::gamefiles::require();
    let root = std::path::Path::new(".");
    let scale = "vec2<f32>(0.0055555557f, 0.0055555557f)";
    for shadow in [false, true] {
        let program = d2r_render::map_decal_receiver::TerrainDecalProgram::prepare(root, shadow)
            .expect("terrain decal receiver program");
        assert_eq!(
            program.pixel_wgsl.matches(scale).count(),
            1,
            "stone material period anchor in terrain decal pixel WGSL (shadow={shadow})"
        );
    }
}
