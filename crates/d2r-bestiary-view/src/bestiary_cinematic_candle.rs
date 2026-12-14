//! The installed character-select Act III candle emits a point light only.

use std::{path::Path, sync::Arc};

use glam::{Mat4, Vec3};
use d2r_assets::gamefiles;
use d2r_particles::pvm::{EffectInstance, EffectProgram, InstanceConfig, SeedPolicy, capture::{self, LayerPlan}, runtime::ViewInput};
use d2r_render::{
    map_lights::{MapLightSources, WorldPointLight},
    map_particle_lights::{LightRenderer, admit, light_renderers, light_samples},
    map_particles::{
        ParticleInstance, placement_frame,
        live_particles::PlacementSeed,
        native_particles::NativeConfig,
    },
};

use super::source::Light;

const SOURCE: &str = "data/hd/vfx/particles/env/common/generic/vfx_candle_light_lrg.particles";

pub(super) fn is_source(path: &str) -> bool {
    path.replace('\\', "/").eq_ignore_ascii_case(SOURCE)
}

pub(super) struct Candle {
    entity: String,
    mount: Mat4,
    instance: EffectInstance,
    plans: Vec<LayerPlan>,
    renderers: Vec<LightRenderer>,
    catch_up: usize,
    reported: bool,
}

impl Candle {
    pub(super) fn load(root: &Path, act: u8, effects: &[Light], eye: [f32; 3]) -> Result<Option<Self>, String> {
        if act != 3 || std::env::var("D2R_CINEMATIC_AMBIENT").as_deref() == Ok("0") {
            return Ok(None);
        }
        let mut candles = effects.iter().enumerate().filter(|(_, effect)| {
            effect.fields["filename"].as_str().is_some_and(is_source)
        });
        let Some((id, effect)) = candles.next() else { return Ok(None) };
        if candles.next().is_some() {
            return Err("Act III has more than one placement of the original large candle".into());
        }

        let native = NativeConfig::new(root);
        let bytes = gamefiles::read_under(&native.extracted, SOURCE).map_err(|e| format!("{SOURCE}: {e}"))?;
        let program = Arc::new(EffectProgram::bind(&bytes).map_err(|e| e.0)?);
        let plans = capture::plan(&program).map_err(|e| e.0)?;
        let renderers = light_renderers(&program, &plans)?;
        let total = program.layers.iter().map(|layer| layer.renderers.len()).sum::<usize>();
        if renderers.len() != 1 || total != 1 {
            return Err(format!("{SOURCE}: expected one original point-light renderer, got {}/{}", renderers.len(), total));
        }

        let mount = effect.placement;
        let placement = ParticleInstance {
            serial: 0,
            window: (0, 0),
            key: SOURCE.into(),
            world: mount.to_cols_array(),
            spawned: 0.0,
            entity_id: id as u64,
            source: format!("frontendact2/act{act}"),
            owner: None,
            world_bounds: [0.0; 6],
        };
        let camera_position = mount.inverse().transform_point3(Vec3::from_array(eye)).to_array();
        if !camera_position.iter().all(|n| n.is_finite()) {
            return Err(format!("{}: invalid candle placement or cinematic eye", effect.entity));
        }
        let instance = EffectInstance::new(program, InstanceConfig {
            seed: SeedPolicy::Native { root_word: PlacementSeed::word(&placement) },
            slot_rule: native.slot_rule,
            effect_id: id as i32 + 1,
            camera_position,
            ..Default::default()
        }).map_err(|e| e.0)?;
        Ok(Some(Self {
            entity: effect.entity.clone(), mount, instance, plans, renderers,
            catch_up: native.catch_up, reported: false,
        }))
    }

    pub(super) fn sample(&mut self, seconds: f32, view: &[f32; 16]) -> Result<Vec<WorldPointLight>, String> {
        let model_view = Mat4::from_cols_array(view) * self.mount;
        let eye = model_view.inverse().transform_point3(Vec3::ZERO).to_array();
        if !seconds.is_finite() || !eye.iter().all(|n| n.is_finite()) {
            return Err(format!("{}: invalid cinematic clock or camera", self.entity));
        }
        self.instance.cfg.camera_position = eye;
        self.instance.set_view(ViewInput { view: model_view.to_cols_array() });
        let target = (placement_frame(f64::from(seconds), 0.0) as u64).saturating_add(1);
        let limit = target.min(self.instance.frame.saturating_add(self.catch_up as u64));
        while self.instance.frame < limit {
            self.instance.tick_frame(1.0 / 60.0).map_err(|e| e.0)?;
        }

        let samples = light_samples(&self.instance, &self.plans, &self.renderers, &self.mount.to_cols_array());
        let mut lights = MapLightSources::default();
        let (admitted, _, _) = admit(&mut lights, &self.entity, &samples);
        if admitted > 0 && !self.reported {
            self.reported = true;
            println!("906 cinematic ambient Act 3 candle {} first light frame {}: {admitted} original geometry-light point(s)", self.entity, self.instance.frame);
        }
        Ok(lights.points)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candle_source_matches_only_the_installed_light_program() {
        assert!(is_source("data\\hd\\vfx\\particles\\env\\common\\generic\\VFX_Candle_Light_Lrg.particles"));
        assert!(!is_source("data/hd/vfx/particles/env/ui/vfx_character_select_act1_fire.particles"));
    }

    #[test]
    #[ignore = "requires installed cinematic scene and particle program"]
    fn installed_act3_candle_submits_only_original_points() {
        use super::super::source::SceneSource;
        use d2r_render::map_lights::{LightOwner, pack};

        gamefiles::init_from_env().unwrap().expect("installed game source");
        let root = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").expect("source root"));
        let source = SceneSource::load(&root, 3).unwrap();
        let (view, _) = source.viewpoint.camera((1920, 1080));
        for act in [1, 2, 4, 5] {
            assert!(Candle::load(&root, act, &source.effects, source.viewpoint.eye).unwrap().is_none());
        }
        let candle = Candle::load(&root, 3, &source.effects, source.viewpoint.eye).unwrap();
        if std::env::var("D2R_CINEMATIC_AMBIENT").as_deref() == Ok("0") {
            assert!(candle.is_none());
            return;
        }
        let mut candle = candle.expect("original Act III candle");
        assert_eq!(candle.mount.w_axis.truncate().to_array(), [-129.158_94, 14.755_29, -291.497_6]);
        candle.sample(0.0, &view).unwrap();
        candle.sample(0.001, &view).unwrap();
        assert_eq!(candle.instance.frame, 1);
        let mut first = None;
        for frame in 1..241 {
            let points = candle.sample(frame as f32 / 60.0, &view).unwrap();
            if points.is_empty() { continue }
            assert_eq!(points.len(), 1);
            let raw = light_samples(&candle.instance, &candle.plans, &candle.renderers, &candle.mount.to_cols_array());
            assert_eq!(raw.len(), 1);
            assert_eq!(points[0].owner, LightOwner::Particle);
            assert_eq!(Some(points[0].record), raw[0].record());
            assert_eq!(pack(&points, None, &view).unwrap().points(), 1);
            if first.is_none() {
                println!("Act III candle tick {} source sample {:?}", candle.instance.frame, raw[0]);
                first = Some(raw[0].clone());
            }
        }
        assert!(first.is_some(), "the source provided no visible light samples in four seconds");
    }
}
