//! Original Inferno flame programs on a preview-local clock and render owner.
use std::{collections::BTreeMap, path::Path, sync::Arc};

#[cfg(test)]
use glam::{Mat4, Vec3};
use d2r_particles::pvm::EffectInstance;
use d2r_render::map_particles::{
    Catalogue, ParticleDraw, M4, ParticleStreamer,
    cast::AFTER_RANGE_CAP_S,
    diablo::heading_quat,
    particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources},
};

use super::super::effect_preview::{Live, Program, Sim};
use super::super::skull::{PreviewAim, fx::PreviewFrame};
use super::{HZ, InfernoCast, Timeline};

pub(in crate::bestiary_view) struct InfernoResources {
    program: Program,
    sources: Arc<PreviewSources>,
    timeline: Timeline,
}

impl InfernoResources {
    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &InfernoCast) -> Result<Self, String> {
        let program = Program::load_in(
            repo, "bestiary-inferno", "Sorceress Inferno", "flame",
            &cast.plan.program, Sim::native_missile(&cast.plan),
        )?;
        let timeline = cast.timeline();
        let effect = &program.effect.effect;
        let catalogue = Arc::new(Catalogue { effects: BTreeMap::from([(effect.key.clone(), effect.clone())]) });
        let sources = Arc::new(PreviewSources::prepare(repo, catalogue).map_err(|error| error.to_string())?);
        Ok(Self { program, sources, timeline })
    }

    pub(in crate::bestiary_view) fn sources(&self) -> &Arc<PreviewSources> {
        &self.sources
    }

    pub(in crate::bestiary_view) fn timeline(&self) -> &Timeline {
        &self.timeline
    }

    pub(in crate::bestiary_view) fn framing_points(&self, cast: &InfernoCast, world: &M4) -> Result<Vec<[f32; 3]>, String> {
        let [x, z] = PreviewAim::actor_forward(world)?;
        let end = cast.plan.range_s();
        let transition = cast.plan.track_transition.expect("validated Inferno track").min(end);
        Ok([0., transition, end].into_iter().map(|age| {
            let point = Flame::position(cast, [x, 0., z], age);
            std::array::from_fn(|axis| world[12 + axis] + point[axis])
        }).collect())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::bestiary_view) enum InfernoCue {
    TravelStart { token: u64, name: String, at: [f32; 3] },
    TravelMove { token: u64, at: [f32; 3] },
    TravelEnd { token: u64 },
}

struct Flame {
    live: Live,
    token: u64,
    origin: [f32; 3],
    heading: [f32; 3],
    travel: bool,
}

impl Flame {
    fn position(cast: &InfernoCast, heading: [f32; 3], age: f32) -> [f32; 3] {
        let [x, y, z] = cast.release_offset;
        let from = [heading[2] * x + heading[0] * z, y, -heading[0] * x + heading[2] * z];
        let progress = (age / cast.plan.track_transition.expect("validated Inferno track")).clamp(0., 1.);
        let distance = age.min(cast.plan.range_s()) * cast.plan.speed_world_per_s;
        std::array::from_fn(|axis| {
            from[axis] + (cast.plan.offset[axis] - from[axis]) * progress + heading[axis] * distance
        })
    }

    fn tick_pose(cast: &InfernoCast, inst: &mut EffectInstance, heading: [f32; 3], age: f32) {
        inst.set_owner_pose(Self::position(cast, heading, age), heading_quat(heading));
        if age < cast.plan.range_s() {
            inst.set_owner_velocity(heading.map(|value| value * cast.plan.speed_world_per_s));
        } else {
            inst.set_owner_velocity([0.; 3]);
            if !inst.is_stopped() {
                inst.stop_effect();
            }
        }
    }
}


struct Playback {
    stream: ParticleStreamer,
    serial: u64,
    previous_tick: Option<u64>,
    elapsed: f64,
    flames: Vec<Flame>,
}

impl Playback {
    fn new(resources: &InfernoResources, serial: u64) -> Result<Self, String> {
        let stream = ParticleStreamer::new(resources.sources.catalogue().clone(), BTreeMap::new())
            .map_err(|error| error.to_string())?;
        Ok(Self { stream, serial, previous_tick: None, elapsed: 0., flames: Vec::new() })
    }

    fn advance(
        &mut self, cast: &InfernoCast, resources: &InfernoResources, elapsed: f64,
        world: &M4, view: &M4, cue: &mut impl FnMut(InfernoCue),
    ) -> Result<Vec<ParticleDraw>, String> {
        if !elapsed.is_finite() || elapsed < 0. {
            return Err("invalid Inferno preview time".into());
        }
        if elapsed < self.elapsed {
            for flame in self.flames.drain(..).filter(|flame| flame.travel) {
                cue(InfernoCue::TravelEnd { token: flame.token });
            }
            self.previous_tick = None;
        }
        self.elapsed = elapsed;
        let program = &resources.program;
        let [x, z] = PreviewAim::actor_forward(world)?;
        let heading = [x, 0., z];
        let origin = [world[12], world[13], world[14]];
        if let Some(now) = resources.timeline.tick_at(elapsed) {
            let horizon = (f64::from(cast.plan.range_s() + AFTER_RANGE_CAP_S) * HZ).ceil() as u64;
            let after_dead = now.checked_sub(horizon + 1);
            for tick in resources.timeline.emissions(self.previous_tick.max(after_dead), now) {
                let born = resources.timeline.start_of(tick);
                let age = elapsed - born;
                if age >= f64::from(cast.plan.range_s() + AFTER_RANGE_CAP_S) {
                    continue;
                }
                let sequence = self.serial.rotate_left(19).wrapping_add(tick);
                let live = Live::new_native(program, born, sequence)?;
                let travel = age < f64::from(cast.plan.range_s());
                if travel {
                    let from = Flame::position(cast, heading, age.max(0.) as f32);
                    cue(InfernoCue::TravelStart {
                        token: tick, name: cast.travel.clone(),
                        at: std::array::from_fn(|axis| origin[axis] + from[axis]),
                    });
                }
                self.flames.push(Flame { live, token: tick, origin, heading, travel });
            }
            self.previous_tick = Some(now);
        }
        self.stream.instances.clear();
        let mut draws = Vec::new();
        let mut survivors = Vec::with_capacity(self.flames.len());
        for mut flame in self.flames.drain(..) {
            let age = (elapsed - flame.live.born).max(0.);
            let flying = age < f64::from(cast.plan.range_s());
            if flame.travel {
                if flying {
                    let from = Flame::position(cast, flame.heading, age as f32);
                    cue(InfernoCue::TravelMove {
                        token: flame.token,
                        at: std::array::from_fn(|axis| flame.origin[axis] + from[axis]),
                    });
                } else {
                    cue(InfernoCue::TravelEnd { token: flame.token });
                    flame.travel = false;
                }
            }
            if age >= f64::from(cast.plan.range_s() + AFTER_RANGE_CAP_S) {
                continue;
            }
            flame.live.tick(program, elapsed, flame.origin, view, |inst, age| {
                Flame::tick_pose(cast, inst, flame.heading, age as f32);
            })?;
            let previous = draws.len();
            flame.live.draw(program, flame.token + 1, flame.origin, &mut self.stream, &mut draws)?;
            if flying || draws.len() != previous {
                survivors.push(flame);
            }
        }
        self.flames = survivors;
        Ok(draws)
    }
}

pub(in crate::bestiary_view) struct InfernoPreview {
    playback: Playback,
    gpu: MapParticlesGpu,
    donor: Option<String>,
}

impl InfernoPreview {
    pub(in crate::bestiary_view) fn new(
        resources: &InfernoResources, serial: u64, gpu: MapParticlesGpu,
    ) -> Result<Self, String> {
        Ok(Self { playback: Playback::new(resources, serial)?, gpu, donor: None })
    }

    pub(in crate::bestiary_view) fn stage(
        &mut self, cast: &InfernoCast, resources: &InfernoResources, elapsed: f64,
        world: &M4, view: &PreviewFrame<'_>, mut cue: impl FnMut(InfernoCue),
    ) -> Result<ParticleGpuStats, String> {
        let draws = self.playback.advance(cast, resources, elapsed, world, &view.authored.view, &mut cue)?;
        if self.gpu.lit() {
            let light = view.lighting.as_ref().ok_or("missing original Inferno effect lighting")?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = light.images.clone();
                self.gpu.set_lit_images(a, b).map_err(|error| error.to_string())?;
                self.donor = Some(light.donor.into());
            }
            self.gpu.set_environment(view.queue, light.bank, light.lights).map_err(|error| error.to_string())?;
        }
        let stats = self.gpu.update(
            view.device, view.queue, &self.playback.stream, &draws,
            &view.authored.view, &view.authored.projection,
        ).map_err(|error| error.to_string())?;
        drop(self.gpu.take_released());
        Ok(stats)
    }

    pub(in crate::bestiary_view) fn encode(
        &self, enc: &mut wgpu::CommandEncoder, view: &PreviewFrame<'_>, stats: &mut ParticleGpuStats,
    ) -> Result<Option<wgpu::TextureView>, String> {
        self.gpu.encode(enc, view.hdr, view.hdr_view, view.depth, None, stats)
            .map_err(|error| error.to_string())?;
        Ok(self.gpu.preview_transmission())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_assets::source::ExtractedFolder;

    #[test]
    #[ignore = "uses the installed Sorceress and original Inferno particles"]
    fn installed_inferno_showcase_draws_the_original_cast_and_natural_tail() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| error.to_string());
        let mut source = ExtractedFolder::new(game.mirror()).unwrap();
        let repo = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let cast = InfernoCast::load(&mut source, &read).unwrap();
        assert_eq!(cast.opening, "hth_cast");
        assert_eq!(cast.looping, "hth_skill2");
        assert!((cast.opening_s - 0.266666681).abs() < 1e-7);
        assert_eq!(cast.release_offset, [0., 4., 3.]);
        assert_eq!((cast.plan.vel, cast.plan.range_frames), (12, 17.));
        assert_eq!(cast.travel, "sorceress_inferno");
        let resources = InfernoResources::load(&repo, &cast).unwrap();
        assert_eq!(cast.pose(resources.timeline(), 0.), ("hth_cast", 0.));
        assert_eq!(cast.pose(resources.timeline(), cast.opening_s), ("hth_skill2", 0.));
        let (clip, sample) = cast.pose(resources.timeline(), cast.opening_s + 5.5);
        assert_eq!(clip, "hth_neutral");
        cast.actor.pose_matrices(clip, sample).unwrap();

        let world = Mat4::IDENTITY.to_cols_array();
        let camera = Mat4::look_at_rh(Vec3::new(10., 16., -25.), Vec3::new(0., 4., 5.), Vec3::Y).to_cols_array();
        let mut playback = Playback::new(&resources, 41).unwrap();
        let mut launches = BTreeMap::new();
        let mut stops = BTreeMap::new();
        let mut peak_draws = 0;
        let mut tail_draws = 0;
        let mut final_draws = None;
        let end = resources.timeline.start_of(resources.timeline.period) - 0.1;
        for frame in 0..=(end * 30.).floor() as u32 {
            let elapsed = f64::from(frame) / 30.;
            let mut event = |cue| match cue {
                InfernoCue::TravelStart { token, name, .. } => {
                    assert_eq!(name, "sorceress_inferno");
                    assert!(launches.insert(token, elapsed).is_none(), "duplicate {token}");
                }
                InfernoCue::TravelEnd { token } => {
                    assert!(stops.insert(token, elapsed).is_none(), "duplicate {token}");
                }
                InfernoCue::TravelMove { .. } => {}
            };
            let draws = playback.advance(&cast, &resources, elapsed, &world, &camera, &mut event).unwrap();
            peak_draws = peak_draws.max(draws.len());
            if elapsed >= cast.opening_s + 5.0 {
                tail_draws += draws.len();
            }
            final_draws = Some(draws.len());
        }
        assert_eq!(launches.keys().copied().collect::<Vec<_>>(), (0..=124).step_by(2).collect::<Vec<_>>());
        assert_eq!(stops.keys().copied().collect::<Vec<_>>(), launches.keys().copied().collect::<Vec<_>>());
        assert!(peak_draws > 0 && tail_draws > 0);
        assert_eq!(final_draws, Some(0));
        assert!(playback.flames.is_empty());
        println!("Inferno showcase: period {} ticks, {} original flame voices, peak {peak_draws} records, {tail_draws} tail records",
            resources.timeline.period, launches.len());
    }
}
