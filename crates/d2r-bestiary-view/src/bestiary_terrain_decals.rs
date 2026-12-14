//! Character-select ground projections. The terrain receiver packs the frame's particle decal records, uploads their
//! texture slots and draws the resident terrain window with the decal loop.
//! decal-receiver 1211 (GPU result): on the act stages that terrain window is hidden under the authored Standard ground
//! models (`frontendact2.json` places `terrain.model`, `ui_act2_vignette_terrain.model`, `act2_groundplane.model`, ...
//! with lightMask 19 = 1 | 2 | 16, bit 16 = decal receiver), so the visible ground receives the records only through
//! the Standard model decal receiver. Shadow rigs assign their own spot slots.
use super::stage_receiver::TiledGrid;
use d2r_particles::pvm::{EffectInstance, capture::LayerPlan};
use d2r_render::{map_decal_receiver as dr, map_lights::LightGrid,
    map_particle_decals as pd, map_terrain::TerrainPipeline, terrain_decals::{ProjectionReceipt, TerrainReceiver, prepend}};
use std::{collections::BTreeMap, path::Path};

pub struct Event<'a> {
    pub program: &'a str,
    pub instance: &'a EffectInstance,
    pub plans: &'a [LayerPlan],
    pub world: pd::M4,
}

#[derive(serde::Serialize)]
pub struct EventReceipt {
    program: String,
    vm_tick: u64,
    projection: ProjectionReceipt,
}

#[derive(Default)]
pub struct GroundDraws {
    pub terrain: usize,
    pub with_decals: usize,
    pub unshadowed_receiver: bool,
}

pub struct Stage {
    receiver: TerrainReceiver,
    renderers: BTreeMap<String, Vec<pd::DecalRenderer>>,
    pub events: Vec<EventReceipt>,
    pub packed_records: usize,
    pub bank_bit16: bool,
    pub bound: bool,
    pub error: Option<String>,
}

impl Stage {
    pub fn new(root: &Path) -> Self {
        Self { receiver: TerrainReceiver::new(root), renderers: BTreeMap::new(), events: Vec::new(),
            packed_records: 0, bank_bit16: false, bound: false, error: None }
    }

    pub fn stage(&mut self, events: &[Event<'_>], view: &pd::M4, device: &wgpu::Device, queue: &wgpu::Queue,
        terrain: &TerrainPipeline, bank: &mut [u8], lights: impl FnOnce() -> Result<LightGrid,String>) -> Result<Option<TiledGrid>,String> {
        self.stage_with_shadow_and_rewrite(events, view, device, queue, terrain, None, bank, lights, Ok)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stage_with_shadow_and_rewrite(
        &mut self,
        events: &[Event<'_>],
        view: &pd::M4,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        terrain: &TerrainPipeline,
        shadow: Option<&d2r_render::map_shadows::ShadowTargets>,
        bank: &mut [u8],
        lights: impl FnOnce() -> Result<LightGrid, String>,
        rewrite: impl FnOnce(String) -> Result<String, String>,
    ) -> Result<Option<TiledGrid>, String> {
        self.events.clear();
        self.packed_records = 0;
        self.bank_bit16 = false;
        self.bound = false;
        self.receiver.frame.begin();
        if events.is_empty() || !dr::decals_enabled() { return Ok(None); }
        if let Some(error) = &self.error { return Err(error.clone()); }
        for event in events {
            if !self.renderers.contains_key(event.program) {
                let bound = pd::decal_renderers(&event.instance.program, event.plans)?;
                self.renderers.insert(event.program.to_owned(), bound);
            }
            let r = &self.renderers[event.program];
            let samples = pd::decal_samples(event.instance, event.plans, r);
            if trace() {
                let projection = self.receiver.frame.add_traced(event.program, r, &samples, &event.world, view);
                self.events.push(EventReceipt { program: event.program.into(), vm_tick: event.instance.frame, projection });
            } else {
                self.receiver.frame.add(event.program, r, &samples, &event.world, view);
            }
        }
        let records = self.receiver.frame.records();
        if records.is_empty() { return Ok(None); }
        let one = prepend(&lights()?, records).map_err(|e| e.to_string())?;
        let count = one.decals() as usize;
        let gpu = self.receiver.prepare_rewritten(device, queue, terrain, shadow, rewrite)?;
        let grid = TiledGrid::from_cell(one);
        gpu.write_grid(queue, &grid.counts, &grid.indices, &grid.data).map_err(|e| e.to_string())?;
        let bit = dr::bank_bit();
        dr::set_decal_flag(bank, bit).map_err(|e| e.to_string())?;
        self.bank_bit16 = bit;
        self.packed_records = count;
        self.bound = true;
        Ok(Some(grid))
    }

    pub fn pipeline(&self) -> Option<&dr::TerrainDecalPipeline> {
        self.pipeline_for(false)
    }

    pub fn pipeline_for(&self, shadows: bool) -> Option<&dr::TerrainDecalPipeline> {
        self.bound.then(|| self.receiver.pipeline(shadows)).flatten()
    }

    /// decal-receiver 1211: the stage's Standard model decal receiver reads the same decal arrays as this terrain
    /// receiver (the receiver uploads each record's texture slots on its prepare). Only before the first stage call.
    pub fn share_arrays(&mut self, arrays: d2r_render::decal_arrays::DecalArrays) {
        self.receiver.share_arrays(arrays);
    }

    /// decal-receiver 1211: this frame's packed decal records (empty unless the terrain receiver bound them, so their
    /// texture slots are resident). The stage Standard receiver prepends them to its own light grid.
    pub fn records(&self) -> &[[u8; 112]] {
        if self.bound { self.receiver.frame.records() } else { &[] }
    }
}

pub fn trace() -> bool { std::env::var_os("D2R_DECAL_TRACE").is_some() }
