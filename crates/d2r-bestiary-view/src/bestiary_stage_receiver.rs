//! Standard colour receivers on stages without a shadow rig.
use d2r_map::generation::window_packets::packet::DrawReceipt;
use d2r_render::{map_decal_receiver::DECAL_FLAG, map_standard::standard_program_draw};

/// Never substitute for a missing or disabled Act II/III shadow rig.
pub fn requested(act: u8, scene_shadows: bool, model_decals: bool) -> bool {
    model_decals && !scene_shadows && matches!(act, 1 | 4 | 5)
}

/// Admitted models can have gaps. Mesh numbers are one-based packet indices,
/// not indices in the filtered Standard draw list. An absent mask grants nothing.
pub fn receivers(
    meshes: impl Iterator<Item = usize>,
    alpha_first: Option<usize>,
    receipts: &[DrawReceipt],
) -> Vec<bool> {
    meshes
        .map(|mesh| {
            standard_program_draw(mesh, alpha_first)
                && mesh
                    .checked_sub(1)
                    .and_then(|i| receipts.get(i))
                    .and_then(|r| r.light_mask)
                    .is_some_and(|mask| mask & DECAL_FLAG != 0)
        })
        .collect()
}

/// Both colour receivers consume the exact same tiled bytes. Only a successful
/// terrain upload publishes them, with the original unassigned spot selectors.
pub struct TiledGrid {
    pub counts: Vec<u8>,
    pub indices: Vec<u8>,
    pub data: Vec<u8>,
}

impl TiledGrid {
    pub fn from_cell(cell: d2r_render::map_lights::LightGrid) -> Self {
        use d2r_render::map_lights::TILE_COUNT;
        Self {
            counts: cell.count.repeat(TILE_COUNT),
            indices: cell.grid.repeat(TILE_COUNT),
            data: cell.data,
        }
    }
}
