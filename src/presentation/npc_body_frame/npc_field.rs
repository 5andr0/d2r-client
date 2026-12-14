//! Allowlisted fields from a successful NPC copied-frame observation.
use super::{HoverEvidence, Movement, Observation, enabled};
use crate::world_pointer::ObjectInput;
use serde::Serialize;

#[derive(Serialize)]
struct FieldEvent {
    act: u8,
    area: u16,
    seed: u32,
    source_ordinal: u64,
    guid: u32,
    spawn: u32,
    assigned_class: u16,
    supplier_key: u64,
    renderer_id: u64,
    host_frame: u64,
    render_frame_serial: u64,
    renderer_frame: u64,
    supplier_revision: u64,
    view_projection: [f32; 16],
    extent: [u32; 2],
    client_extent: [u32; 2],
    physical: [f32; 2],
    frame_cursor: [f32; 2],
    pixel: [u32; 2],
    raw_rect: [f32; 4],
    pick_cube_pixel: [f32; 4],
    clip: &'static str,
    actor_world: [f32; 16],
    actor_root_pixel: [f32; 2],
    pixel_bounds: [f32; 4],
    world_bounds: [[f32; 3]; 2],
    triangles: usize,
    movement: Option<FieldMovement>,
}

#[derive(Serialize)]
struct FieldMovement {
    guid: u32,
    spawn: u32,
    assigned_class: u16,
    registry_revision: u64,
    last_server_subtile: [f32; 2],
    destination_67: Option<[f32; 2]>,
    mode: u8,
    action: Option<u8>,
    chase_target: Option<(u8, u32)>,
}

impl FieldMovement {
    fn from_row(m: Movement) -> Option<Self> {
        if !m
            .last_server_subtile
            .into_iter()
            .chain(m.destination_67.into_iter().flatten())
            .all(f32::is_finite)
        {
            return None;
        }
        Some(Self {
            guid: m.key.id.0,
            spawn: m.key.spawn,
            assigned_class: m.assigned_class,
            registry_revision: m.registry_revision,
            last_server_subtile: m.last_server_subtile,
            destination_67: m.destination_67,
            mode: m.mode,
            action: m.action,
            chase_target: m
                .presentation_path
                .and_then(|path| path.chase)
                .map(|chase| chase.target),
        })
    }
}

impl FieldEvent {
    fn from_observation(row: &HoverEvidence, source: &ObjectInput) -> Option<Self> {
        let g = &row.geometry;
        let Observation::Body(b) = &g.observation else {
            return None;
        };
        let (name, entity) = match (row.world.act, row.world.area, row.assigned_class) {
            (0, 1, 150) => ("kashya", "data/hd/character/npc/kashya.json"),
            (4, 109, 513) => ("malah", "data/hd/character/npc/malah.json"),
            _ => return None,
        };
        if b.monstats != name
            || b.entity != entity
            || !source.live()
            || source.identity() != row.source_identity
        {
            return None;
        }
        // Return the allowlist entry itself. No string from the receipt is serialized.
        let clip = d2r_render::map_cows::COW_CLIPS
            .into_iter()
            .find(|&clip| clip == b.clip)?;
        let movement = match (row.assigned_class, row.movement) {
            (513, Some(m)) if m.key == row.winner && m.assigned_class == row.assigned_class => {
                Some(FieldMovement::from_row(m)?)
            }
            (513, Some(_)) => return None,
            _ => None,
        };
        let surface = &b.standard;
        if !surface
            .world_bounds
            .iter()
            .flatten()
            .chain(&surface.pixel_bounds)
            .chain(&b.actor_world)
            .chain(&b.actor_root_pixel)
            .chain(&b.pick_cube_pixel)
            .all(|v| v.is_finite())
            || surface.triangles == 0
        {
            return None;
        }
        Some(Self {
            act: row.world.act,
            area: row.world.area,
            seed: row.world.seed,
            source_ordinal: source.npc_field_source_ordinal()?,
            guid: row.winner.id.0,
            spawn: row.winner.spawn,
            assigned_class: row.assigned_class,
            supplier_key: g.supplier_key,
            renderer_id: g.renderer_id,
            host_frame: g.host_frame,
            render_frame_serial: row.ticket.render_frame_serial(),
            renderer_frame: g.renderer_frame,
            supplier_revision: g.supplier_revision,
            view_projection: g.view_projection,
            extent: g.extent,
            client_extent: row.client_extent,
            physical: row.physical,
            frame_cursor: row.frame_cursor,
            pixel: g.cursor?,
            raw_rect: row.raw_rect,
            pick_cube_pixel: b.pick_cube_pixel,
            clip,
            actor_world: b.actor_world,
            actor_root_pixel: b.actor_root_pixel,
            pixel_bounds: surface.pixel_bounds,
            world_bounds: surface.world_bounds,
            triangles: surface.triangles,
            movement,
        })
    }
}

pub fn emit(row: &HoverEvidence, source: &ObjectInput) {
    if enabled()
        && let Some(event) = FieldEvent::from_observation(row, source)
        && let Ok(json) = serde_json::to_string(&event)
    {
        eprintln!("d2r-client npc-field-v1 {json}");
    }
}
