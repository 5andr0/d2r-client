//! Original timed socket renderers with no generic mesh or billboard records.
use super::{ActorSet, EffectInstance, EffectProgram, InstanceConfig, LayerPlan, LightRenderer,
    M4, MapLightSources, Mount, MountPose, Placement, Pose, Socket, WorldPointLight, admit,
    advance_mounted, capture, light_renderers, light_samples, liquid as socket_liquid};
use d2r_render::map_particles::{liquid::{self, Renderer, ScreenColorRenderer}, liquid_billboard::{LightAbi, LiquidSources, ScreenColorRow}};
use std::{path::Path, sync::Arc};

pub(super) const CATAPULT: &str = "data/hd/vfx/particles/character/enemy/catapult1/vfx_catapult1_attack_light.particles";
pub(super) const SCARAB: &str = "data/hd/vfx/particles/character/enemy/scarab1/death/vfx_scarab_bloodspray.particles";
pub(super) const MOUTH: &str = "data/hd/vfx/particles/character/enemy/baalcrab/baal_mouthfluids.particles";

enum Output {
    Points(Vec<LightRenderer>),
    Spray(Box<(Renderer, LiquidSources)>),
    Mouth(Box<[(ScreenColorRenderer, LiquidSources); 2]>),
}

pub(super) struct Source {
    pub actor: String,
    pub event: Placement,
    program: Arc<EffectProgram>,
    plans: Vec<LayerPlan>,
    mount: Mount,
    output: Output,
}

impl Source {
    pub fn load(root: &Path, actor: &ActorSet, id: &str, mode: &str, event: &Placement) -> Result<Self, String> {
        let path = event.program.as_str();
        let socket = match path {
            CATAPULT => "root",
            SCARAB => "L_Calf_no_chunk",
            MOUTH if mode.rsplit('/').next() == Some("DT") && event.offset == [0.; 3] => "Bone_C_mouth_up",
            _ => return Err(format!("unreviewed socket renderer {path}")),
        };
        if !event.bone.eq_ignore_ascii_case(socket) || event.connection.is_some() || event.detached_clip.is_some()
            || event.end.is_some() || event.hard_kill
        {
            return Err(format!("unsupported socket or lifetime for {path}"));
        }
        let bone = actor.bone_names().iter().position(|name| name.eq_ignore_ascii_case(socket))
            .ok_or_else(|| format!("unbound source socket {socket}"))?;
        let mount = Mount { socket: Socket::Following(bone), local: event.local, position_only: false, offset: event.offset };
        let bytes = d2r_assets::gamefiles::read_under(root, path).map_err(|e| e.to_string())?;
        let program = Arc::new(EffectProgram::bind(&bytes).map_err(|e| e.0)?);
        let plans = capture::plan(&program).map_err(|e| e.0)?;
        let output = if path == CATAPULT {
            let lights = light_renderers(&program, &plans)?;
            if lights.len() != 1 || (lights[0].layer, lights[0].renderer) != (1, 0)
                || program.layers.iter().map(|l| l.renderers.len()).sum::<usize>() != 1
            {
                return Err("expected Catapult's single light renderer 1/0".into());
            }
            Output::Points(lights)
        } else if path == MOUTH {
            if !liquid::on() { return Err("liquid receiver disabled".into()); }
            let mut assets = d2r_assets::source::ExtractedFolder::new(root).map_err(|e| e.to_string())?;
            let mut load = |layer| -> Result<_, String> {
                let material = LiquidSources::load_screen_color(&mut assets, path, layer).map_err(|e| e.to_string())?;
                let renderer = ScreenColorRenderer::bind(&plans, &material).map_err(|e| e.to_string())?;
                Ok((renderer, material))
            };
            Output::Mouth(Box::new([load(3)?, load(5)?]))
        } else {
            // Only 2/0 uses the standard liquid request. 4/0 requires an unported dissolve
            // permutation and the decal layers require a collision with the scene.
            if !liquid::on() { return Err("liquid receiver disabled".into()); }
            let mut assets = d2r_assets::source::ExtractedFolder::new(root).map_err(|e| e.to_string())?;
            let sources = LiquidSources::load_renderer(&mut assets, path, 2, 0, LightAbi::OneCell)
                .map_err(|e| e.to_string())?;
            if sources.mode != 3 || sources.uv || sources.ribbon.is_some() {
                return Err("unexpected Scarab spray material".into());
            }
            let renderer = Renderer::bind(&plans, 2, 0, false, None).map_err(|e| e.to_string())?;
            Output::Spray(Box::new((renderer, sources)))
        };
        Ok(Self { actor: id.into(), event: event.clone(), program, plans, mount, output })
    }

    pub fn material(&self) -> Option<&LiquidSources> {
        match &self.output {
            Output::Spray(spray) => Some(&spray.1),
            Output::Points(_) | Output::Mouth(_) => None,
        }
    }

    pub fn mouth_materials(&self) -> Option<[&LiquidSources; 2]> {
        let Output::Mouth(pair) = &self.output else { return None };
        Some([&pair[0].1, &pair[1].1])
    }

    pub fn playback(&self) -> Result<Playback, String> {
        let mut instance = EffectInstance::new(self.program.clone(), InstanceConfig {
            native_axes: true, no_scene_hit: true, ..InstanceConfig::default()
        }).map_err(|e| e.0)?;
        instance.set_object_context(false);
        // Death has enableVfxAttributes off. Keep the original MonsterState
        // default and do not synthesize contact.
        Ok(Playback { instance, previous: None, frame: Default::default(), mouth: Default::default() })
    }
}

pub(super) struct Playback {
    pub instance: EffectInstance,
    previous: Option<MountPose>,
    pub frame: socket_liquid::LiquidFrame,
    pub mouth: [Vec<ScreenColorRow>; 2],
}

impl Playback {
    pub fn clear_rows(&mut self) {
        self.frame.rows.clear();
        for rows in &mut self.mouth { rows.clear(); }
    }

    pub fn row_count(&self) -> usize {
        self.frame.rows.len() + self.mouth.iter().map(Vec::len).sum::<usize>()
    }

    pub fn sample(&mut self, source: &Source, elapsed: f64, pose: &Pose, world: &M4, view: &M4,
        points: &mut Vec<WorldPointLight>) -> Result<(), String>
    {
        self.clear_rows();
        let Some(due) = source.event.due(elapsed) else { return Ok(()) };
        let owner = source.mount.in_actor_space(pose);
        self.frame.world = advance_mounted(&mut self.instance, owner, world, view, due, &mut self.previous)?;
        match &source.output {
            Output::Points(lights) => {
                let samples = light_samples(&self.instance, &source.plans, lights, &self.frame.world);
                let mut bank = MapLightSources::default();
                admit(&mut bank, &source.event.program, &samples);
                points.extend(bank.points);
            }
            Output::Mouth(pair) => {
                for ((renderer, _), rows) in pair.iter().zip(&mut self.mouth) {
                    renderer.rows(&self.instance, rows).map_err(|e| e.to_string())?;
                }
            }
            Output::Spray(spray) => spray.0.rows(&self.instance, &mut self.frame.rows).map_err(|e| e.to_string())?,
        }
        Ok(())
    }
}
