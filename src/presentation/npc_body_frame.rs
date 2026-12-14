//! Private copied-frame diagnostics for presentation (world only).
pub mod npc_field;

use super::world_view::{actor_of_supplier, frame_cursor};
use crate::monster_motion::MonsterPath;
use crate::monster_view::ActorKey;
use crate::npc_pick::TownNpc;
use crate::world_feed::{UnitCommand, WorldIdentity};
use crate::world_pointer::ObjectInput;
use d2r_render::map_cows::external_body::{ENV, FrameTicket, Observation, Readout};
use d2r_render::map_external_units::external_id;
use d2r_render::world_frame::{UnitFeed, WorldFrame};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Same process switch as the renderer. The ticket is still required independently.
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var(ENV).as_deref() == Ok("1"))
}

#[derive(Clone, Copy, Debug)]
pub struct Movement {
    pub key: ActorKey,
    pub assigned_class: u16,
    pub registry_revision: u64,
    pub last_server_subtile: [f32; 2],
    pub destination_67: Option<[f32; 2]>,
    pub mode: u8,
    pub action: Option<u8>,
    pub presentation_path: Option<MonsterPath>,
}

/// Stack-local identity for one call to world_frame, created before the feed.
/// Two draws of the same map, source and host frame still have different owners.
pub struct Redraw<'a> {
    pub world: WorldIdentity,
    pub source: &'a ObjectInput,
}

pub struct PendingFeed<'a> {
    draw: &'a Redraw<'a>,
    rows: BTreeMap<ActorKey, Movement>,
}

pub struct FrameMovement<'a>(PendingFeed<'a>);

impl<'a> PendingFeed<'a> {
    pub fn capture(draw: &'a Redraw<'a>, commands: &[UnitCommand]) -> Self {
        let mut rows = BTreeMap::new();
        for command in commands {
            match command {
                UnitCommand::Reset(_) => rows.clear(),
                UnitCommand::Despawn(key) => {
                    rows.remove(key);
                }
                UnitCommand::Spawn(actor) | UnitCommand::Update(actor) => {
                    // host_commands drops unresolved assets before feed_units sees them.
                    rows.remove(&actor.key);
                    if actor.class.id.is_some() && actor.class.entity_path.is_some() {
                        rows.insert(
                            actor.key,
                            Movement {
                                key: actor.key,
                                assigned_class: actor.class.class.0,
                                registry_revision: actor.changed_at,
                                last_server_subtile: actor.subtile,
                                destination_67: actor.destination,
                                mode: actor.mode,
                                action: actor.action,
                                presentation_path: actor.path,
                            },
                        );
                    }
                }
                UnitCommand::Object(_) | UnitCommand::RevealedMissile(_) => {}
            }
        }
        Self { draw, rows }
    }

    pub fn accepted(mut self, result: &UnitFeed) -> FrameMovement<'a> {
        // The host gives keyed refusals without per-command ordinals. Withhold an
        // ambiguous key even if a later command for that key succeeded.
        self.rows.retain(|key, _| {
            !result
                .refused
                .iter()
                .any(|&(id, spawn, _)| (id, spawn) == (key.id.0, key.spawn))
        });
        FrameMovement(self)
    }
}

/// From the open host's successful Scene call and its exact ...::ext() and VP.
#[derive(Clone, Copy, Debug)]
pub struct NativeFrame {
    pub ticket: FrameTicket,
    pub frame: u64,
    pub extent: [u32; 2],
    pub vp: [f32; 16],
}

pub struct CopiedFrame {
    native: NativeFrame,
    world: WorldIdentity,
    source: ObjectInput,
    units: Vec<(u64, [f32; 4])>,
    motion: BTreeMap<ActorKey, Movement>,
}

pub struct Pointer<'a> {
    pub input_ready_and_focused: bool,
    pub physical: [f32; 2],
    pub client_extent: [u32; 2],
    pub output_extent: [u32; 2],
    pub title_cursor: [f32; 2],
    /// From the ordinary cursor_hits call that actually refined this redraw's picks.
    pub posed_hits: &'a [ActorKey],
}

#[derive(Clone, Copy, Debug)]
pub struct Query {
    pub native: NativeFrame,
    pub supplier: u64,
    pub owner: ActorKey,
    pub pixel: [u32; 2],
}

#[derive(Debug)]
pub struct HoverEvidence {
    pub world: WorldIdentity,
    pub source_identity: usize,
    pub ticket: FrameTicket,
    pub winner: ActorKey,
    pub assigned_class: u16,
    pub raw_rect: [f32; 4],
    pub physical: [f32; 2],
    pub client_extent: [u32; 2],
    pub frame_cursor: [f32; 2],
    pub movement: Option<Movement>,
    pub geometry: Readout,
}

impl CopiedFrame {
    pub fn copied_ticket(&self) -> Option<(u64, u64)> {
        Some((self.native.ticket.render_frame_serial(), self.source.npc_field_source_ordinal()?))
    }

    /// Call inside the admitted resident-bounds branch with its units and its
    /// local feed receipt. Never cache this object in the host or window.
    #[allow(clippy::too_many_arguments)]
    pub fn admit(
        native: Option<NativeFrame>,
        result: WorldFrame,
        copied_and_admitted: bool,
        resident: bool,
        draw: &Redraw<'_>,
        swap: [u32; 2],
        units: &[(u64, [f32; 4])],
        motion: Option<FrameMovement<'_>>,
    ) -> Option<Self> {
        let native = native?;
        if !result.presented
            || !copied_and_admitted
            || !resident
            || result.frame == 0
            || native.frame != result.frame
            || native.extent != swap
            || swap.contains(&0)
            || native.vp.iter().any(|x| !x.is_finite())
            || draw.source.identity() == 0
            || !draw.source.live()
        {
            return None;
        }
        let motion = motion
            .filter(|m| std::ptr::eq(m.0.draw, draw))
            .map(|m| m.0.rows)
            .unwrap_or_default();
        Some(Self {
            native,
            world: draw.world,
            source: draw.source.clone(),
            units: units.to_vec(),
            motion,
        })
    }

    /// The presenter supplies the reference returned by its existing hovered_town_npc.
    /// The reply ticket is the ticket the open host actually used in the donor call.
    pub fn observe(
        &self,
        world: Option<WorldIdentity>,
        source: &ObjectInput,
        p: &Pointer<'_>,
        winner: &TownNpc,
        read: impl FnOnce(Query) -> Option<(FrameTicket, Readout)>,
    ) -> Option<HoverEvidence> {
        if world != Some(self.world)
            || source != &self.source
            || !source.live()
            || !p.input_ready_and_focused
            || p.output_extent != self.native.extent
            || p.client_extent.contains(&0)
            || winner.guid != winner.key.id.0
            || !p.posed_hits.contains(&winner.key)
        {
            return None;
        }
        if !(0..2).all(|a| (0.0..p.client_extent[a] as f32).contains(&p.physical[a])) {
            return None;
        }
        let mapped = frame_cursor(p.physical, p.client_extent, p.output_extent);
        if mapped.map(f32::to_bits) != p.title_cursor.map(f32::to_bits)
            || !(0..2).all(|a| (0.0..p.output_extent[a] as f32).contains(&mapped[a]))
        {
            return None;
        }
        // Count raw rows before validating the rectangle. A malformed duplicate
        // cannot turn an ambiguous supplier into a unique observation.
        let mut rows = self
            .units
            .iter()
            .filter(|(k, _)| actor_of_supplier(*k) == Some(winner.key));
        let &(supplier, raw_rect) = rows.next()?;
        if rows.next().is_some()
            || !raw_rect.iter().all(|n| n.is_finite())
            || raw_rect[2] <= 0.
            || raw_rect[3] <= 0.
        {
            return None;
        }
        let pixel = mapped.map(|x| x.floor() as u32);
        let (ticket, geometry) = read(Query {
            native: self.native,
            supplier,
            owner: winner.key,
            pixel,
        })?;
        if ticket != self.native.ticket
            || geometry.host_frame != self.native.frame
            || geometry.supplier_key != supplier
            || geometry.renderer_id != external_id(supplier)?
            || geometry.guid != winner.guid
            || geometry.generation != winner.key.spawn
            || geometry.extent != self.native.extent
            || geometry.cursor != Some(pixel)
            || geometry.view_projection.map(f32::to_bits) != self.native.vp.map(f32::to_bits)
            || !source.live()
        {
            return None;
        }
        let Observation::Body(body) = &geometry.observation else {
            return None;
        };
        if body.pick_cube_pixel != raw_rect {
            return None;
        }
        let movement = self
            .motion
            .get(&winner.key)
            .copied()
            .filter(|m| m.assigned_class == winner.class);
        Some(HoverEvidence {
            world: self.world,
            source_identity: source.identity(),
            ticket,
            winner: winner.key,
            assigned_class: winner.class,
            raw_rect,
            physical: p.physical,
            client_extent: p.client_extent,
            frame_cursor: mapped,
            movement,
            geometry,
        })
    }
}
