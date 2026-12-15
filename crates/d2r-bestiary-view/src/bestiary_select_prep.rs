//! A selected unit's remaining GPU preparation on its load thread.
//!
//! Selecting a unit loads it on a thread and showed "Loading the model..." meanwhile, but the
//! first frames after the load then compiled the Zombie surface pipelines, built the authored
//! effects' pipelines, records and images (read and decoded every time) and, on the first
//! Champion, the variant body pipeline, all on the frame thread. The load thread now does that
//! work before it hands the unit over, so the frame keeps drawing (the status, the stage, the UI)
//! and the first unit frame only makes buffers, bind groups and extent targets. A later selection
//! supersedes the load: its remaining steps stop and its result is dropped.
//!
//! The actor's hair pipelines are made here too: on the first ever run of a build's shaders (cold
//! driver caches) the first unit frame waited 17.4 s while it compiled them beside the speculative
//! Ghostly preparation. That preparation now starts after the unit's first drawn frame.
use super::Loaded;
use d2r_render::{
    map_actor::upload_textures,
    map_actor_shadow::CasterShared,
    map_shadows::DepthPolicy,
    map_standard::StandardPipeline,
    precise_stage::PreciseOwner,
};
use std::{path::Path, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::Instant};

/// The current load's cancel flag; a new load or a release raises the previous one.
#[derive(Default)]
pub(super) struct LoadTicket(Arc<AtomicBool>);

impl LoadTicket {
    /// Supersede the running load (if any) and return the flag of the next one.
    pub(super) fn next(&mut self) -> Arc<AtomicBool> {
        self.release();
        self.0 = Arc::new(AtomicBool::new(false));
        self.0.clone()
    }

    pub(super) fn release(&self) {
        self.0.store(true, Ordering::Release);
    }
}

/// What the load thread needs beside the unit (all cheap clones of the frame's device objects).
pub(super) struct LoadGpu {
    pub owner: PreciseOwner,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The view has no variant body pipeline yet (it is made once per open Bestiary).
    pub variant: bool,
    /// Shadow depth policy when the view has no cached shared caster pipelines for it yet.
    pub caster_policy: Option<DepthPolicy>,
    pub cancel: Arc<AtomicBool>,
}

/// The preview projections are reversed infinite perspectives (near plane 0.01): this one gives
/// the pipelines their depth compare; the frame refuses assets made for another convention.
pub(super) const PREVIEW_PROJECTION: [f32; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 0., 1., 0., 0., 0.01, 0.];

/// Prepare on the load thread; a failed step only leaves its work to the frame as before.
pub(super) fn prepare(l: &mut Loaded, gpu: &LoadGpu, root: &Path, label: &str) -> Result<(), String> {
    let started = Instant::now();
    let mut steps: Vec<String> = Vec::new();
    let mut step = |name: &str, work: &mut dyn FnMut() -> Result<bool, String>| -> Result<(), String> {
        if gpu.cancel.load(Ordering::Acquire) {
            return Err(format!("superseded before {name}"));
        }
        let t = Instant::now();
        match work() {
            Ok(true) => steps.push(format!("{name} {:.1} ms", t.elapsed().as_secs_f64() * 1e3)),
            Ok(false) => {}
            Err(error) => steps.push(format!("{name} left to the frame ({error})")),
        }
        Ok(())
    };
    let set = l.set.clone();
    let outcome = (|| -> Result<(), String> {
        let mut uploaded = None;
        step("actor textures", &mut || {
            let textures = set.textures.snapshot().map_err(|e| format!("{e:?}"))?;
            let mut views = upload_textures(&gpu.device, &gpu.queue, textures.as_slice())
                .map_err(|e| format!("{e:?}"))?;
            if let Some(appearance) = &l.appearance {
                views.extend(upload_textures(&gpu.device, &gpu.queue, &appearance.masks)
                    .map_err(|e| format!("{e:?}"))?);
            }
            uploaded = Some(views);
            Ok(true)
        })?;
        l.uploaded_views = uploaded;
        if let Some(programs) = l.zombie.clone() {
            step("Zombie surfaces", &mut || programs.prewarm(&gpu.owner, &set).map(|_| true).map_err(|e| format!("{e:?}")))?;
        }
        if let Some(effects) = l.effects.as_mut() {
            step("authored effects", &mut || {
                let compare = d2r_render::map_terrain::depth_convention(&PREVIEW_PROJECTION).map_err(|e| e.to_string())?.compare();
                effects.prepare_gpu(&gpu.device, &gpu.queue, root, compare).map(|_| true)
            })?;
        }
        if let Some(programs) = l.hair_programs.as_mut() {
            step("hair pipelines", &mut || {
                let [hdr, normal] = d2r_render::formats::opaque_formats();
                let formats = [hdr, normal, d2r_render::map_terrain::scene_depth_format()];
                let shared = d2r_render::map_hair::HairShared::new(&gpu.owner, root, &programs.hair, &set.hair, &set.reflectance)
                    .map_err(|e| format!("{e:?}"))?;
                programs.pipelines = Some(super::ActorHairPipelines { device: gpu.device.clone(), formats, shared: Arc::new(shared) });
                Ok(true)
            })?;
        }
        if let (Some(policy), Some(programs)) = (gpu.caster_policy, l.caster_programs.as_ref()) {
            let mut compiled: Option<Arc<CasterShared>> = None;
            step("shadow caster pipelines", &mut || {
                compiled = Some(Arc::new(CasterShared::new(&gpu.owner, root, programs, policy)
                    .map_err(|e| format!("{e:?}"))?));
                Ok(true)
            })?;
            l.caster_shared = compiled.map(|shared| (policy, shared));
        }
        if gpu.variant && let Some(appearance) = l.appearance.as_ref() {
            let mut compiled: Option<StandardPipeline> = None;
            step("variant body pipeline", &mut || {
                compiled = Some(d2r_render::map_cold::variant_body_compile(&gpu.device, &appearance.program)?);
                Ok(true)
            })?;
            l.variant_pipeline = compiled;
        }
        Ok(())
    })();
    let total = started.elapsed().as_secs_f64() * 1e3;
    match &outcome {
        Ok(()) if !steps.is_empty() => println!("906 bestiary selstall {label} prepared on the load thread in {total:.1} ms: {}", steps.join(", ")),
        Ok(()) => {}
        Err(why) => println!("906 bestiary selstall {label} load stopped after {total:.1} ms: {why}"),
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_load_or_a_release_supersedes_the_running_one() {
        let mut ticket = LoadTicket::default();
        let first = ticket.next();
        assert!(!first.load(Ordering::Acquire));
        let second = ticket.next();
        assert!(first.load(Ordering::Acquire), "the previous load stops");
        assert!(!second.load(Ordering::Acquire));
        ticket.release();
        assert!(second.load(Ordering::Acquire), "a released view stops its load");
    }

    #[test]
    fn the_preview_projection_is_the_reversed_convention() {
        let depth = d2r_render::map_terrain::depth_convention(&PREVIEW_PROJECTION).unwrap();
        assert!(matches!(depth, d2r_render::map_terrain::DepthConvention::Reversed));
    }
}
