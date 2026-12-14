//! Capture the Vampire cast's original wrist motion when sizing its billboard package.
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use d2r_assets::{Error, gr2::Reader, skeleton::Skeleton};
use d2r_animation::Animation;
use d2r_render::{map_actor::ActorSet, map_particles::{M4, mat}};
use d2r_particles::pvm::{EffectInstance, EffectProgram, InstanceConfig, SeedPolicy, runtime::ViewInput};
use d2r_render::map_particles::castapi::diabclip::clip_fx;
use d2r_render::prepared::packaging::{SimulationHost, Session, EffectSimulation};

pub(in crate::bestiary_view) const PROGRAM: &str = "data/hd/vfx/particles/character/enemy/vampire1/vfx_vampire1_cast.particles";
const OWNER: &str = "data/hd/character/enemy/vampire1";

#[derive(Clone, Copy)]
struct Socket {
    scale: f32,
    position: Vec3,
    rotation: Quat,
}

#[derive(Clone)]
pub(in crate::bestiary_view) struct Track(Arc<[Socket]>);

#[derive(Clone)]
struct Motion {
    track: Track,
    config: InstanceConfig,
}

pub(in crate::bestiary_view) fn host(session: &Session<'_, '_>, config: InstanceConfig) -> d2r_assets::Result<SimulationHost> {
    let timeline = session.game(&format!("{OWNER}/animation/combined.timelines"))?;
    let document = serde_json::from_slice(&timeline).map_err(|e| Error(format!("Vampire cast timeline: {e}")))?;
    let (events, _) = clip_fx(&document, "cast").map_err(Error)?;
    let mut placements = events.iter().filter(|e| e.program.eq_ignore_ascii_case(PROGRAM));
    let event = placements.next().ok_or_else(|| Error("Vampire cast placement missing".into()))?;
    if placements.next().is_some() || event.kind != "SpawnVFX" || event.time != 0. || !event.played() || event.translation_offset != [0.; 3] {
        return Err(Error("Vampire cast package requires one supported cast-start placement".into()));
    }
    let skeleton = session.game(&format!("{OWNER}/skeleton/vampire1.skeleton"))?;
    let skeleton = d2r_assets::skeleton::read_skeleton(&mut Reader::new(&skeleton)?)?;
    let bone = skeleton.bones.iter().position(|b| b.name.eq_ignore_ascii_case(&event.bone))
        .ok_or_else(|| Error(format!("Vampire cast socket {} missing", event.bone)))?;
    let animations = session.game(&format!("{OWNER}/animation/combined.animations"))?;
    let clip = d2r_animation::decode::read_animation(&mut Reader::new(&animations)?, "cast").map_err(|error| Error(error.to_string()))?;
    let track = Track::sample(&skeleton, &clip, bone)?;
    Ok(SimulationHost(Arc::new(Motion { track, config })))
}

impl Track {
    pub(in crate::bestiary_view) fn for_actor(actor: &ActorSet, bone: usize) -> Result<Self, String> {
        let (_, clip) = actor.clips().iter().find(|(name, _)| name.eq_ignore_ascii_case("cast"))
            .ok_or("Vampire cast clip missing from selected actor")?;
        Self::sample(actor.skeleton(), clip, bone).map_err(|e| e.to_string())
    }

    pub(super) fn sample(skeleton: &Skeleton, clip: &Animation, bone: usize) -> d2r_assets::Result<Self> {
        let samples = (clip.duration * 60.).ceil() as usize + 1;
        let mut poses = Vec::with_capacity(samples);
        for frame in 0..samples {
            let seconds = (frame as f32 / 60.).min(clip.duration);
            let pose = d2r_animation::pose_original(skeleton, clip, seconds).map_err(|error| Error(error.to_string()))?;
            let (scale, rotation, position) = Mat4::from_cols_array(&pose.world[bone]).to_scale_rotation_translation();
            if !scale.is_finite() || !rotation.is_finite() || !position.is_finite()
                || scale.x <= 0. || !scale.abs_diff_eq(Vec3::splat(scale.x), 1e-3)
            {
                return Err(Error(format!("Vampire cast socket {} is not a uniform rigid pose at {seconds}s", skeleton.bones[bone].name)));
            }
            poses.push(Socket { scale: scale.x, position: position / scale.x, rotation });
        }
        Ok(Self(poses.into()))
    }

    fn apply(&self, instance: &mut EffectInstance, frame: usize, world: &M4, view: &M4) -> M4 {
        let last = self.0.len() - 1;
        let current = self.0[frame.min(last)];
        let previous = self.0[frame.saturating_sub(1).min(last)];
        let draw = mat(&Mat4::from_scale(Vec3::splat(current.scale)).to_cols_array(), world);
        instance.set_view(ViewInput { view: mat(&draw, view) });
        instance.set_owner_pose(current.position.to_array(), current.rotation.to_array());
        instance.set_owner_velocity(((current.position - previous.position) * 60.).to_array());
        draw
    }

    pub(in crate::bestiary_view) fn advance(&self, instance: &mut EffectInstance, world: &M4, view: &M4, due: u64)
        -> Result<M4, String>
    {
        let end = due.min(instance.frame + 8);
        while instance.frame < end {
            self.apply(instance, instance.frame as usize, world, view);
            instance.tick_frame(1. / 60.).map_err(|e| e.0)?;
        }
        let sample = (instance.frame.saturating_sub(1) as usize).min(self.0.len() - 1);
        Ok(mat(&Mat4::from_scale(Vec3::splat(self.0[sample].scale)).to_cols_array(), world))
    }
}

impl EffectSimulation for Motion {
    fn instance(&self, program: Arc<EffectProgram>) -> Result<EffectInstance, String> {
        EffectInstance::new(program, self.config.clone()).map_err(|error| error.0)
    }

    fn before_frame(&self, instance: &mut EffectInstance, frame: usize) {
        let identity = Mat4::IDENTITY.to_cols_array();
        self.track.apply(instance, frame, &identity, &identity);
    }

    fn label(&self) -> String { "original Vampire cast socket, sampled at 60 Hz".into() }

    fn reseeded(&self, root_word: u32) -> Option<SimulationHost> {
        let config = InstanceConfig { seed: SeedPolicy::Native { root_word }, ..self.config.clone() };
        Some(SimulationHost(Arc::new(Self { config, ..self.clone() })))
    }
}
