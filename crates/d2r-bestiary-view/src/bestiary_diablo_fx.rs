//! The preview owns clocks, contacts, sounds and spawned objects. Immutable gameplay programs can be shared.
use super::super::skull::fx::PreviewFrame;
use super::*;
use d2r_assets::prepared::{self, Inputs, Outputs, Preparer};
use d2r_render::map_particles::default_mesh::PRISON_DEBRIS;
use d2r_game::{
    missile_collision::{UnitQuery, cell_of, world_to_q16},
    missile_unit_hit::{AlwaysHit, MissileUnitState, TargetUnit, UnitContact, UnitRef, UnitType},
};
use d2r_render::{
    map_particles::{
        Catalogue, ParticleDraw, ParticleEffect, ParticleStreamer, cast as castfx,
        particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources},
        hitend::path_cells,
        native_particles::NativeEffect,
    },
    prepared::{Diablo, packaging},
};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::Arc,
};

/// The plan, the flight velocity, and whether the program bakes Shape samples ([`castfx::bakes_shape_samples`]).
struct Package<'a>(&'a MissilePlan, Option<[f32; 3]>, bool);
impl Preparer for Package<'_> {
    fn kind(&self) -> String {
        format!("bestiary-diablo-{}", &prepared::sha256_hex(&self.params())[..16])
    }
    fn version(&self) -> u32 {
        // +1: shape_frame Shape samples in the graph's Y-up frame (Diablogeddon explosion
        // vfx_exp_arrow_explode_armageddon); only programs with a Shape sampler move, so other keys stay as they were.
        let base = if self.0.program.eq_ignore_ascii_case(PRISON_DEBRIS) { 2 } else { 1 };
        base + u32::from(self.2)
    }
    fn params(&self) -> Vec<u8> {
        let mut params = match self.1 {
            Some(velocity) => serde_json::to_vec(&(self.0, velocity)).unwrap(),
            None => serde_json::to_vec(self.0).unwrap(),
        };
        params.extend_from_slice(castfx::missile_pack_params(&self.0.program).as_bytes()); // Switch token, empty for unaffected programs
        params.extend_from_slice(format!("{}{}{}", packaging::pack_params(), d2r_particles::pvm::bind::shape_frame_tag(), if castfx::variant_seeds() == castfx::VARIANT_SEEDS { String::new() } else { format!(" variants{}", castfx::variant_seeds()) }).as_bytes()); // The pack-time switches the cast entry names (empty by default)
        params
    }
    fn label(&self) -> String {
        self.0.program.clone()
    }
    fn prepare(&self, input: &Inputs, out: &mut Outputs) -> d2r_assets::Result<()> {
        let session = packaging::Session::new(input, "bestiary-diablo")?;
        let spec = castfx::missile_pack_spec(self.0);
        let mut opt = castfx::missile_pack_options(
            &spec,
            self.0,
            packaging::PackOptions {
                soft_all_records: true,
                painted_meshes: true,
                axial_quads: true,
                default_mesh_adapter: true,
                prison_debris_surface: true,
                variant_seeds: castfx::variant_seeds(),
                ..Default::default()
            },
        );
        if let Some(velocity) = self.1 {
            opt.host = Some(packaging::SimulationHost(Arc::new(packaging::EffectFlight {
                sim: spec.sim.clone(),
                velocity,
                q: ring::heading_quat(velocity),
                range_s: Some(self.0.range_s()),
            })));
        }
        packaging::pack_with(&session, &spec, &opt, out)?;
        session.write_textures(out)
    }
}

pub(in crate::bestiary_view) struct DiabloResources {
    sources: Arc<PreviewSources>,
    programs: BTreeMap<String, Arc<NativeEffect>>,
    pulse: Option<crate::bestiary_view::fx::TimelineObject>,
}
impl DiabloResources {
    pub(in crate::bestiary_view) fn sources(&self) -> &Arc<PreviewSources> {
        &self.sources
    }
    pub(super) fn program_keys(&self) -> Vec<String> {
        self.sources.catalogue().effects.keys().cloned().collect()
    }

    pub(super) fn pulse_peak(&self, cast: &DiabloCast, actor: &ActorSet, world: &M4) -> Result<usize, String> {
        let (Route::VampireWall(_, Some(spec)), Some(source)) = (&cast.route, &self.pulse) else { return Ok(0) };
        let mut stream = ParticleStreamer::new(self.sources.catalogue().clone(), BTreeMap::new()).map_err(|e| e.to_string())?;
        let mut pulse = None;
        let mut peak = 0;
        for frame in 0..=(spec.event.duration * 60.).ceil() as usize {
            let at = frame as f64 / 60.;
            let pose = actor.pose_matrices(cast.clip(), at as f32).map_err(|e| e.to_string())?;
            let mut draws = Vec::new();
            vampire_firewall::Pulse::stage(&mut pulse, &spec.event, source, 0., at, &pose.skin, world,
                &glam::Mat4::IDENTITY.to_cols_array(), &mut stream, &mut draws)?;
            peak = peak.max(draws.len());
        }
        Ok(peak)
    }

    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &DiabloCast, actor: &ActorSet) -> Result<Self, String> {
        let pulse = match &cast.route {
            Route::VampireWall(_, Some(spec)) => Some(crate::bestiary_view::fx::TimelineObject::load(
                repo, actor, &spec.event.program, &spec.model)?),
            _ => None,
        };
        let mut programs = BTreeMap::new();
        let source = repo.join(".local/extracted");
        if packaging::direct::bestiary_direct_pvm_on() {
            let session = packaging::direct::DirectSession::shared(&source).map_err(|e| e.0)?;
            for plan in cast.plan.all() {
                let key = &plan.program;
                if programs.contains_key(key) {
                    continue;
                }
                let shared = !key.eq_ignore_ascii_case(PRISON_DEBRIS);
                let native = if let Some(bound) = shared.then(|| castfx::bound_effect(key)).flatten() {
                    bound
                } else {
                    let effect = if key == ring::FLAME_KEY {
                        let spec = Diablo::specs()
                            .into_iter()
                            .find(|s| s.source.eq_ignore_ascii_case(key))
                            .ok_or_else(|| format!("{key}: missing Diablo spec"))?;
                        packaging::direct::bind_direct_effect_in(
                            &session,
                            &spec,
                            &Diablo::options(),
                            None,
                            "bestiary-diablo",
                        )
                        .map_err(|e| e.0)?
                    } else {
                        let velocity = match &cast.route {
                            Route::Geddon(storm) if key == &cast.plan.program => Some(storm.fall.step.map(|v| v * CLASSIC_HZ)),
                            _ => None,
                        };
                        let spec = castfx::missile_pack_spec(plan);
                        let mut opt = castfx::missile_pack_options(
                            &spec,
                            plan,
                            packaging::PackOptions {
                                soft_all_records: true,
                                painted_meshes: true,
                                axial_quads: true,
                                default_mesh_adapter: true,
                                prison_debris_surface: true,
                                variant_seeds: castfx::variant_seeds(),
                                ..Default::default()
                            },
                        );
                        if let Some(velocity) = velocity {
                            opt.host = Some(packaging::SimulationHost(Arc::new(packaging::EffectFlight {
                                sim: spec.sim.clone(),
                                velocity,
                                q: ring::heading_quat(velocity),
                                range_s: Some(plan.range_s()),
                            })));
                        }
                        packaging::direct::bind_direct_effect_in(
                            &session,
                            &spec,
                            &opt,
                            None,
                            "bestiary-diablo",
                        )
                        .map_err(|e| e.0)?
                    };
                    Arc::new(NativeEffect::load(&source, effect).map_err(|e| e.to_string())?)
                };
                programs.insert(key.clone(), native);
            }
            let catalogue = Arc::new(Catalogue {
                effects: programs.iter().map(|(k, p)| (k.clone(), p.effect.clone()))
                    .chain(pulse.iter().map(|p| (p.effect().key.clone(), p.effect().clone()))).collect(),
            });
            let sources = Arc::new(PreviewSources::prepare(repo, catalogue).map_err(|e| e.to_string())?);
            return Ok(Self { sources, programs, pulse });
        }
        let inputs = prepared::source_or(vec![source.clone()]);
        let cache = prepared::Cache::open(&prepared::default_dir(), prepared::mode()).map_err(|e| e.0)?;
        let registered = prepared::get(castfx::ENTRY);
        let cached = if registered.is_none() {
            cache
                .cached(&castfx::CastSorc(castfx::admitted()), inputs.as_ref())
                .map_err(|e| e.0)?
        } else {
            None
        };
        let existing = registered.or(cached.as_ref());
        let mut keys = BTreeMap::new();
        if let Some(e) = existing {
            let file = e.path("cast-report.json");
            let report: Vec<serde_json::Value> =
                serde_json::from_slice(&std::fs::read(&file).map_err(|err| format!("{}: {err}", file.display()))?)
                    .map_err(|err| err.to_string())?;
            for p in cast.plan.all() {
                keys.insert(p.program.clone(), String::new());
            }
            castfx::report_keys(&report, &mut keys);
        }
        for plan in cast.plan.all() {
            let key = &plan.program;
            if programs.contains_key(key) {
                continue;
            }
            // The shared gameplay cache uses the earlier unlit debris material. Its other
            // programs, including both of the prison cast's hand effects, remain shareable.
            let shared = !key.eq_ignore_ascii_case(PRISON_DEBRIS);
            let native = if let Some(bound) = shared.then(|| castfx::bound_effect(key)).flatten() {
                bound
            } else {
                let (dir, bundle) = if key == ring::FLAME_KEY {
                    let e = cache.ensure(&Diablo, inputs.as_ref()).map_err(|e| e.0)?;
                    (e.dir, "fx-1121flame".to_owned())
                } else if let Some((e, k)) = existing.zip(keys.get(key).filter(|k| shared && !k.is_empty())) {
                    (e.dir.clone(), format!("fx-{k}"))
                } else {
                    let velocity = match &cast.route {
                        Route::Geddon(storm) if key == &cast.plan.program => Some(storm.fall.step.map(|v| v * CLASSIC_HZ)),
                        _ => None,
                    };
                    let shape = inputs.read(key).map_err(|e| e.0)?.is_some_and(|b| castfx::bakes_shape_samples(&b));
                    let e = cache.ensure(&Package(plan, velocity, shape), inputs.as_ref()).map_err(|e| e.0)?;
                    (e.dir, format!("fx-{}", plan.bundle_key()))
                };
                let effect = ParticleEffect::load(key, &dir.join("bundles").join(bundle), &dir).map_err(|e| e.to_string())?;
                Arc::new(NativeEffect::load(&source, effect).map_err(|e| e.to_string())?)
            };
            programs.insert(key.clone(), native);
        }
        let catalogue = Arc::new(Catalogue {
            effects: programs.iter().map(|(k, p)| (k.clone(), p.effect.clone()))
                .chain(pulse.iter().map(|p| (p.effect().key.clone(), p.effect().clone()))).collect(),
        });
        let sources = Arc::new(PreviewSources::prepare(repo, catalogue).map_err(|e| e.to_string())?);
        Ok(Self { sources, programs, pulse })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::bestiary_view) enum DiabloCue {
    OneShot { name: String, at: [f32; 3] },
    TravelStart { token: u64, name: String, at: [f32; 3] },
    TravelEnd { token: u64 },
    Hit,
}

struct Cycle {
    last_event: f64,
    units: Vec<EffectUnit>,
    prisons: Vec<Arc<prison::PrisonTrack>>,
    cues: Vec<(f64, DiabloCue)>,
}

impl Cycle {
    fn prepare(
        cast: &DiabloCast,
        actor: &ActorSet,
        world: &M4,
        heading: [f32; 2],
        target: &PreviewTarget,
    ) -> Result<Self, String> {
        let (mut units, prisons) = cast.units(actor, world, heading, target)?;
        let mut cues = Vec::new();
        let origin = [world[12], world[13], world[14]];
        if !cast.start_sound.is_empty() {
            cues.push((
                0.,
                DiabloCue::OneShot {
                    name: cast.start_sound.clone(),
                    at: origin,
                },
            ));
        }
        let mut receiver = TargetUnit::monster(1, [0; 2], target.size).at_world(target.position_hd[0], target.position_hd[2]);
        receiver.alive = target.alive;
        receiver.attackable = target.attackable;
        receiver.hostile_to_owner = target.hostile;
        if let Route::BaalInferno(field) = &cast.route {
            cues.extend(field.contacts(origin, target)?.into_iter().map(|tick| (f64::from(tick) / 25., DiabloCue::Hit)));
        }
        // SrvDo100 directly addresses the selected unit. SrvDo104 surrounds it and deals no hit.
        if matches!(cast.route, Route::Cold { .. }) && target.alive && target.hostile && target.attackable
            && cast.touch_socket(world).is_some_and(|p| {
                let hand = cell_of(world_to_q16(p[0], p[2]));
                let feet = cell_of(world_to_q16(target.position_hd[0], target.position_hd[2]));
                d2r_game::missile_unit_hit::footprints_touch(1, hand, target.size, feet)
            }) {
            cues.push((f64::from(cast.release) / 25., DiabloCue::Hit));
        }
        // Probe in game-tick order so NextHit/NextDelay is shared across rays entering the same receiver.
        if let Route::Geddon(g) = &cast.route {
            // The invisible server control applies its area once at expiry. Hit55 is a visual dispatch.
            for u in units.iter().filter(|u| u.program == cast.plan.subs[0].plan.program) {
                let centre = cell_of(world_to_q16(u.anchor[0], u.anchor[2]));
                if !d2r_game::missile_unit_hit::area_damage_targets(
                    centre,
                    g.damage_radius,
                    std::slice::from_ref(&receiver),
                    None,
                )
                .is_empty()
                {
                    cues.push((f64::from(u.delay_s), DiabloCue::Hit));
                }
            }
        }
        let mut probes = BTreeMap::<u32, Vec<(usize, u32)>>::new();
        let mut states = HashMap::new();
        for (i, u) in units.iter().enumerate() {
            if matches!(cast.route, Route::BaalInferno(_)) { continue; }
            if matches!(cast.route, Route::Geddon(_)) && u.program != cast.plan.subs[1].plan.program {
                continue;
            }
            let Some(row) = cast.rows.get(&u.program).filter(|r| r.collide_type != 0) else {
                continue;
            };
            let born = (u.delay_s * CLASSIC_HZ).round() as u32;
            states.insert(
                i,
                MissileUnitState::new(
                    row,
                    Some(UnitRef {
                        kind: UnitType::Monster,
                        id: 0,
                    }),
                ),
            );
            for tick in row.activate.max(1) as u32..=(u.life_s * CLASSIC_HZ).round() as u32 {
                probes.entry(born + tick).or_default().push((i, tick));
            }
        }
        let mut explosions = Vec::new();
        let mut last_hit_sound = BTreeMap::<String, u32>::new();
        for (game_tick, events) in probes {
            for (i, tick) in events {
                let u = &mut units[i];
                let Some(state) = states.get_mut(&i) else {
                    continue;
                };
                let row = &cast.rows[&u.program];
                let at = |t| {
                    let delta = u.motion.path(t).0;
                    std::array::from_fn::<_, 3, _>(|j| u.anchor[j] + delta[j])
                };
                let before = at((tick - 1) as f32 / CLASSIC_HZ);
                let now = at(tick as f32 / CLASSIC_HZ);
                let current = cell_of(world_to_q16(now[0], now[2]));
                let mut cells = path_cells(cell_of(world_to_q16(before[0], before[2])), now);
                if cells.is_empty() {
                    cells.push(current);
                }
                let mut contact = UnitContact::new(row, std::slice::from_mut(&mut receiver), state.owner, AlwaysHit);
                contact.state = state.clone();
                contact.frame0 = u64::from(game_tick - tick);
                contact.frames_left = row.range - tick as i32;
                for cell in cells {
                    if contact
                        .probe(UnitQuery {
                            tick,
                            cell,
                            size: row.size,
                            mode_mask: row.move_test_mask(),
                        })
                        .is_some()
                    {
                        break;
                    }
                }
                *state = contact.state;
                if let Some(hit) = contact.outcomes.last() {
                    if hit.damage {
                        cues.push((f64::from(game_tick) / 25., DiabloCue::Hit));
                        if !row.hit_sound.is_empty()
                            && last_hit_sound
                                .get(&row.hit_sound)
                                .is_none_or(|&last| game_tick > last + cast.sound_compound(&row.hit_sound).max(0) as u32)
                        {
                            last_hit_sound.insert(row.hit_sound.clone(), game_tick);
                            cues.push((
                                f64::from(game_tick) / 25.,
                                DiabloCue::OneShot {
                                    name: row.hit_sound.clone(),
                                    at: now,
                                },
                            ));
                        }
                    }
                    if hit.removed {
                        if let Route::BaalNova(nova) = &cast.route {
                            if let Some(unit) = nova.contact(row, u, now, game_tick) { explosions.push(unit); }
                        }
                        u.life_s = tick as f32 / CLASSIC_HZ;
                        u.running_for_life = true;
                        states.remove(&i);
                    }
                }
            }
        }
        units.extend(explosions);
        let mut travel = BTreeMap::<String, Vec<(f64, f64, [f32; 3])>>::new();
        for u in &units {
            if let Some(row) = cast.rows.get(&u.program).filter(|r| !r.travel_sound.is_empty()) {
                let start = f64::from(u.delay_s);
                travel
                    .entry(row.travel_sound.clone())
                    .or_default()
                    .push((start, start + f64::from(u.life_s), u.anchor));
            }
        }
        let mut spans = Vec::new();
        for (name, mut voices) in travel {
            voices.sort_by(|a, b| a.0.total_cmp(&b.0));
            let compound = cast.sound_compound(&name);
            let mut merged = Vec::<(f64, f64, [f32; 3])>::new();
            for (start, end, at) in voices {
                if let Some(last) = merged.last_mut()
                    && start <= last.1
                    && (compound < 0 || (compound > 0 && start - last.0 <= f64::from(compound) / 25.))
                {
                    last.1 = last.1.max(end);
                } else {
                    merged.push((start, end, at));
                }
            }
            spans.extend(merged.into_iter().map(|(s, e, p)| (s, e, p, name.clone())));
        }
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (token, (start, end, at, name)) in spans.into_iter().enumerate() {
            cues.push((
                start,
                DiabloCue::TravelStart {
                    token: token as u64,
                    name,
                    at,
                },
            ));
            cues.push((end, DiabloCue::TravelEnd { token: token as u64 }));
        }
        cues.sort_by(|a, b| a.0.total_cmp(&b.0));
        let last_event = units.iter().map(|unit| f64::from(unit.delay_s))
            .chain(cues.iter().map(|(at, _)| *at)).fold(0., f64::max);
        Ok(Self { units, prisons, cues, last_event })
    }
}

pub(in crate::bestiary_view) struct DiabloPreview {
    gpu: MapParticlesGpu,
    donor: Option<String>,
    playback: Playback,
    pulse: Option<vampire_firewall::Pulse>,
    lights: d2r_render::map_lights::MapLightSources,
}

struct Playback {
    repeat: super::super::cast_repeat::CastRepeat,
    stream: ParticleStreamer,
    cycle: Option<Cycle>,
    previous: Option<f64>,
    active: Vec<(f64, castfx::CastFx)>,
    prison_start: Option<f64>,
    trace_repeat: bool,
}
impl DiabloPreview {
    pub(in crate::bestiary_view) fn pose<'a>(&self, cast: &'a DiabloCast, elapsed: f64) -> (&'a str, f32) {
        if cast.completion_driven() {
            let (_, start) = self.playback.repeat.sample(elapsed, cast.steps[0].length);
            cast.local_pose(elapsed - start)
        } else {
            cast.pose(elapsed)
        }
    }

    pub(in crate::bestiary_view) fn new(res: &DiabloResources, _serial: u64, gpu: MapParticlesGpu) -> Result<Self, String> {
        Ok(Self {
            gpu,
            donor: None,
            playback: Playback::new(res)?,
            pulse: None,
            lights: Default::default(),
        })
    }
    pub(in crate::bestiary_view) fn world_lights(&self) -> &[d2r_render::map_lights::WorldPointLight] {
        &self.lights.points
    }

    pub(in crate::bestiary_view) fn prisons(&self) -> &[Arc<prison::PrisonTrack>] {
        self.playback
            .prison_start
            .and(self.playback.cycle.as_ref())
            .map_or(&[], |c| c.prisons.as_slice())
    }
    pub(in crate::bestiary_view) fn prison_age(&self, elapsed: f64) -> f32 {
        self.playback.prison_start.map_or(0., |s| (elapsed - s).max(0.) as f32)
    }

    pub(in crate::bestiary_view) fn stage(
        &mut self,
        cast: &DiabloCast,
        res: &DiabloResources,
        actor: &ActorSet,
        skin: &[M4],
        world: &M4,
        heading: [f32; 2],
        target: &PreviewTarget,
        elapsed: f64,
        view: &PreviewFrame<'_>,
        mut on_cue: impl FnMut(f64, DiabloCue),
    ) -> Result<ParticleGpuStats, String> {
        let mut draws = self.playback.advance(
            cast,
            res,
            actor,
            world,
            heading,
            target,
            elapsed,
            &view.authored.view,
            &mut on_cue,
        )?;
        if let (Route::VampireWall(_, Some(spec)), Some(source)) = (&cast.route, &res.pulse) {
            let (_, start) = self.playback.repeat.sample(elapsed, cast.steps[0].length);
            vampire_firewall::Pulse::stage(&mut self.pulse, &spec.event, source, start, elapsed, skin, world,
                &view.authored.view, &mut self.playback.stream, &mut draws)?;
        }
        if let Route::BaalInferno(field) = &cast.route
            && super::super::super::native_drag_trace() && (elapsed*60.).round() as u64 % 4 == 0 {
            let count = |key: &str| draws.iter().filter(|d| self.playback.stream.instances.get(&d.instance).is_some_and(|u|u.key==key)).count();
            println!("906 Baal Inferno elapsed={elapsed:.6} hand={} flight={}",count(&field.hand.program),count(&cast.plan.program));
        }
        if let Route::BaalNova(nova) = &cast.route
            && super::super::super::native_drag_trace() && (elapsed*60.).round() as u64 % 4 == 0 {
            let count = |key: &str| draws.iter().filter(|d| self.playback.stream.instances.get(&d.instance).is_some_and(|u|u.key==key)).count();
            println!("906 Baal Nova elapsed={elapsed:.6} overlay={} ring={} contact={}",count(&nova.overlay_plan.program),count(&cast.plan.program),count(&nova.impact.program));
        }
        if d2r_render::map_particle_lights::cast_lights_enabled() {
            d2r_render::map_particle_lights::cast_lights(
                self.playback.active.iter().filter_map(|(_, fx)| fx.light_input()), &mut self.lights, (elapsed * 60.) as u64,
            );
        } else {
            self.lights.points.clear();
        }
        if self.gpu.lit() {
            let light = view.lighting.as_ref().ok_or("missing Diablo effect lighting")?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = light.images.clone();
                self.gpu.set_lit_images(a, b).map_err(|e| e.to_string())?;
                self.donor = Some(light.donor.into());
            }
            self.gpu
                .set_environment(view.queue, light.bank, light.lights)
                .map_err(|e| e.to_string())?;
        }
        let stats = self
            .gpu
            .update(
                view.device,
                view.queue,
                &self.playback.stream,
                &draws,
                &view.authored.view,
                &view.authored.projection,
            )
            .map_err(|e| e.to_string())?;
        drop(self.gpu.take_released());
        if matches!(cast.route, Route::Prison(_)) && (elapsed * 60.).round() as u64 % 8 == 0
            && std::env::var_os("D2R_BESTIARY_DIABLO_MATERIAL_TRACE").is_some()
        {
            eprintln!("DiabPrison material frame {elapsed:.6} opaque={} lit={}", stats.opaque_draws, stats.lit_draws);
        }
        Ok(stats)
    }
    pub(in crate::bestiary_view) fn encode(
        &self,
        enc: &mut wgpu::CommandEncoder,
        view: &PreviewFrame<'_>,
        stats: &mut ParticleGpuStats,
    ) -> Result<Option<wgpu::TextureView>, String> {
        self.gpu
            .encode(enc, view.hdr, view.hdr_view, view.depth, None, stats)
            .map_err(|e| e.to_string())?;
        Ok(self.gpu.preview_transmission())
    }
}

impl Playback {
    fn new(res: &DiabloResources) -> Result<Self, String> {
        let stream = ParticleStreamer::new(res.sources.catalogue().clone(), BTreeMap::new()).map_err(|e| e.to_string())?;
        Ok(Self {
            stream,
            repeat: Default::default(),
            cycle: None,
            previous: None,
            active: vec![],
            prison_start: None,
            trace_repeat: std::env::var_os("D2R_BESTIARY_REPEAT_TRACE").is_some(),
        })
    }

    fn advance(
        &mut self,
        cast: &DiabloCast,
        res: &DiabloResources,
        actor: &ActorSet,
        world: &M4,
        heading: [f32; 2],
        target: &PreviewTarget,
        elapsed: f64,
        view: &M4,
        mut on_cue: impl FnMut(f64, DiabloCue),
    ) -> Result<Vec<ParticleDraw>, String> {
        if !elapsed.is_finite() || elapsed < 0. || self.previous.is_some_and(|p| elapsed < p) {
            return Err("invalid Diablo preview clock".into());
        }
        let period = f64::from(cast.period) / 25.;
        let (first, last, start) = if cast.completion_driven() {
            let (index, start) = self.repeat.begin(elapsed, cast.steps[0].length);
            if index > 0 && start == elapsed && self.previous != Some(elapsed) { self.cycle = None; }
            (index, index, Some(start))
        } else {
            ((self.previous.unwrap_or(0.) / period).floor() as u64, (elapsed / period).floor() as u64, None)
        };
        if self.cycle.is_none() {
            self.cycle = Some(Cycle::prepare(cast, actor, world, heading, target)?);
        }
        let cycle = self.cycle.as_ref().unwrap();
        let crossed = |s: f64| self.previous.is_none_or(|p| p < s) && s <= elapsed;
        for index in first..=last {
            let start = start.unwrap_or(index as f64 * period);
            if crossed(start + f64::from(cast.release) / 25.) && !cycle.prisons.is_empty() {
                self.prison_start = Some(start + f64::from(cast.release) / 25.);
            }
            for (s, cue) in &cycle.cues {
                if crossed(start + s) {
                    let mut cue = cue.clone();
                    if let DiabloCue::TravelStart { token, .. } | DiabloCue::TravelEnd { token } = &mut cue {
                        *token += index * (cycle.cues.len() as u64 + 1);
                    }
                    on_cue(start + s, cue);
                }
            }
            for u in &cycle.units {
                let born = start + f64::from(u.delay_s);
                if !crossed(born) || elapsed > born + f64::from(u.life_s + castfx::AFTER_RANGE_CAP_S) {
                    continue;
                }
                let mut unit = u.clone();
                unit.delay_s = 0.;
                let release = Release {
                    time: 0.,
                    bone: String::new(),
                    offset: [0.; 3],
                };
                let native = res.programs[&unit.program].clone();
                let mut fx = castfx::CastFx::from_bound_unit(native, unit, &release, None, 0, 1, false)
                    .map_err(|e| e.to_string())?;
                fx.step_at(view, born).map_err(|e| e.to_string())?;
                if self.trace_repeat && matches!(cast.route, Route::Hose { .. } | Route::Ring | Route::BaalInferno(_)) && u.program == cast.plan.program
                {
                    println!("906 Bestiary Diablo missile skill={} cycle={index} born={born:.6} start={start:.6}", cast.plan.skill);
                }
                self.active.push((born, fx));
            }
        }
        self.previous = Some(elapsed);
        self.stream.instances.clear();
        let mut draws = Vec::new();
        for (born, fx) in &mut self.active {
            let due = (((elapsed - *born) as f32 * 60. + 1e-4).floor() as usize) + 1;
            while fx.report.live_ticks < due && !fx.report.finished {
                let before = fx.report.live_ticks;
                fx.step_at(view, elapsed).map_err(|e| e.to_string())?;
                if fx.report.live_ticks == before {
                    break;
                }
            }
            if fx.report.finished {
                continue;
            }
            for (inst, frames) in fx.draw(&self.stream.catalogue).unwrap_or_default() {
                let id = inst.serial;
                self.stream.instances.insert(id, inst);
                draws.extend(frames.into_iter().map(|(record, data)| ParticleDraw {
                    instance: id,
                    record,
                    frame: fx.report.live_ticks,
                    data: Some(data),
                }));
            }
        }
        self.active.retain(|(_, fx)| !fx.report.finished);
        if let Some(start) = start && elapsed >= start + cycle.last_event && self.active.is_empty() {
            self.repeat.finish(elapsed);
        }
        Ok(draws)
    }
}

#[doc(hidden)]
#[path = "../tests/monster_fx/baal.rs"]
pub mod baal_checks;

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_ui::bestiary::Bestiary;

    fn check_prison_surface(resources: &DiabloResources, read: Read) {
        let debris = &resources.programs[PRISON_DEBRIS];
        let model = debris.program.model();
        let effect = &debris.effect;
        let rock = read("data/hd/vfx/meshes/vfx_lava_rock_small_lod0.model").unwrap();
        let original = d2r_assets::model::read_model(&mut d2r_assets::gr2::Reader::new(&rock).unwrap()).unwrap();
        let raw = &original.meshes[0].raw_vertices;
        assert!(!effect.records.is_empty());
        for (i, record) in effect.records.iter().enumerate() {
            let config = &debris.configs[i];
            let layer = &debris.program.layers[config.layer];
            let cache = model.objects.iter().find(|o| o.uid_string() == layer.source_uid).unwrap();
            let renderer = model.object(cache.links("Renderers")[config.renderer as usize]).unwrap();
            let paths = renderer.links("Properties").into_iter().map(|uid| {
                let p = model.object(uid).unwrap();
                (p.string("PropertyName"), p.string("PropertyValueStr"))
            }).collect::<BTreeMap<_, _>>();
            assert_eq!(record.ps.2, "08b6cba0407d1756986ed986355a6a1978615d22c9e53a82d525eab821d357c6");
            assert_eq!(record.vs.2, "7783132aafbc134db3df4b365fbc1f9fd3faf0757cd205a562e09d05d15c8f3d");
            for (slot, name) in ["Diffuse.DiffuseMap", "Lit.NormalMap", "Lit.RoughMetalMap"].into_iter().enumerate() {
                let bytes = std::fs::read(&effect.textures[i][slot]).unwrap();
                assert_eq!(prepared::sha256_hex(&bytes), prepared::sha256_hex(&read(paths[name]).unwrap()));
                let image = d2r_assets::texture::read_texture(&bytes).unwrap();
                assert_eq!(image.source_format, if slot == 0 { 62 } else { 61 });
                assert!(image.mips.len() >= 8);
            }
            let tangent = &record.files[d2r_render::map_particles::default_mesh::MESH_TANGENTS];
            let vb = &effect.geometry[i].0;
            assert_eq!(tangent.len(), vb.len() / 76 * 16);
            assert_eq!(vb.len() / 76, raw.count() as usize);
            for (j, vertex) in vb.chunks_exact(76).enumerate() {
                let orig = &original.meshes[0].vertices[j];
                for (v, f) in vertex[28..44].chunks_exact(4).zip(raw.attribute(j as u32, "Tangent").unwrap()) {
                    assert_eq!(v, f.to_le_bytes());
                }
                for (v, f) in vertex[44..52].chunks_exact(4).zip(orig.uv) {
                    assert_eq!(v, f.to_le_bytes());
                }
            }
        }
    }

    fn check_prison_debris(kind: &prison::PrisonKind, cycle: &Cycle) {
        use glam::{Mat4, Quat, Vec3};
        let track = cycle.prisons.iter().find(|t| t.monstats == kind.class.monstats).unwrap();
        let units: Vec<_> = cycle
            .units
            .iter()
            .filter(|u| u.label.contains(&kind.class.monstats))
            .collect();
        let events = &kind.class.skill1_fx;
        assert_eq!(units.len(), events.len());
        let mut basis =
            Mat4::from_rotation_translation(Quat::from_rotation_y(37_f32.to_radians()), Vec3::new(5., -2., 9.)).to_cols_array();
        let rotated = events.iter().find(|fx| fx.rotation_degrees == [0., 0., 2.]).unwrap();
        let zero = events.iter().find(|fx| fx.offset == [2., 0., -2.75]).unwrap();
        assert_eq!(rotated.offset, [3., 0., 0.]);
        assert_eq!(zero.rotation_degrees, [0.; 3]);
        let expected = [
            (
                rotated,
                [
                    0.79850137,
                    0.02787198,
                    -0.60134739,
                    0.,
                    -0.00961960,
                    0.99939078,
                    0.03354755,
                    0.,
                    0.60191607,
                    -0.02100304,
                    0.79828304,
                    0.,
                    7.39590645,
                    -2.,
                    7.19455481,
                    1.,
                ],
            ),
            (
                zero,
                [
                    0.79863548,
                    0.,
                    -0.60181504,
                    0.,
                    0.,
                    1.,
                    0.,
                    0.,
                    0.60181504,
                    0.,
                    0.79863548,
                    0.,
                    4.94227982,
                    -2.,
                    5.60012245,
                    1.,
                ],
            ),
        ];
        for (event, reference) in expected {
            let actual = prison::spawn_vfx_transform(&basis, event.offset, event.rotation_degrees);
            assert!(actual.iter().zip(reference).all(|(a, b)| (a - b).abs() < 0.00001));
        }
        for (event, unit) in events.iter().zip(units) {
            assert!(event.attach && event.withheld.is_none());
            let bone = kind.set.bone_index(&event.bone).unwrap();
            for age in [0., 1. / 60., 0.25] {
                let pose = kind.set.pose_matrices("skill1", event.time + age).unwrap();
                basis = d2r_animation::multiply(&pose.world[bone], &track.world);
                let actual = prison::spawn_vfx_transform(&basis, event.offset, event.rotation_degrees);
                let (_, rotation, position) = Mat4::from_cols_array(&actual).to_scale_rotation_translation();
                let follow = Quat::from_array(unit.motion.rotation_at(age).unwrap());
                let offset = Vec3::from_array(unit.motion.path(age).0);
                assert!(position.distance(Vec3::from_array(unit.anchor) + offset) < 0.0001);
                assert!(rotation.normalize().dot(follow).abs() > 0.99999);
            }
        }
    }

    #[test]
    #[ignore = "reads original installed Diablo actors, effects and picker tables"]
    fn installed_diablo_family_batch() {
        let game = d2r_assets::gamefiles::require();
        let read = move |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let receiver = crate::bestiary_view::curse_target::Receiver::load(&repo, &wgpu::Limits::default()).unwrap();
        let mut picker = Bestiary::default();
        picker.reader = Some(Arc::new(read));
        picker.set_preview_skill_filter(crate::bestiary_view::supported_skill);
        picker.wait_loaded().unwrap();
        let read = picker.reader.clone().unwrap();
        let hd = json_of(&*read, "data/hd/character/monsters.json").unwrap();
        let mut failures = Vec::new();
        let mut checked_programs = std::collections::BTreeSet::new();
        for monster in ["diablo", "diabloclone", "uberdiablo"] {
            assert!(picker.select_by_name(monster));
            assert_eq!(hd[monster], "diablo");
            let rig =
                crate::bestiary_view::load_preview_actor(&repo, hd[monster].as_str().unwrap(), None, None, &wgpu::Limits::default())
                    .unwrap();
            let slots = [193, 194, 195, 197, 198, 188, 199, 349];
            for (i, &id) in slots.iter().enumerate() {
                let slot = (i + 1) as u8;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                    if monster == "diablo" && id == 349 {
                        assert!(!picker.pick_skill(slot));
                        return Ok(());
                    }
                    assert!(picker.pick_skill(slot), "ordinary picker {monster} slot {slot}");
                    if id == 198 {
                        let run = super::super::super::DiabRun::load(&*read, monster, &rig.set)?;
                        assert!(run.sample(0., 14.).distance == 0.);
                        return Ok(());
                    }
                    let cast = DiabloCast::load(&*read, monster, id, &rig.entity_path, &rig.set)?;
                    let world = glam::Mat4::IDENTITY.to_cols_array();
                    let distance = cast.receiver_distance([0.; 3], [0.; 3], [0., 1.], 2, 14.);
                    let hand = cast.touch_socket(&world);
                    if matches!(id, 193 | 195 | 197) { assert!(distance > 14., "{monster} {id} distance={distance}"); }
                    let target = PreviewTarget {
                        position_hd: hand.map_or([0., 0., distance], |p| [p[0], 0., p[2]]),
                        size: 2,
                        alive: true,
                        attackable: true,
                        hostile: true,
                    };
                    let cycle = Cycle::prepare(&cast, &rig.set, &world, [0., 1.], &target)?;
                    assert!(!cycle.units.is_empty());
                    if id == 194 {
                        assert!(cycle.units.iter().any(|u| u.program.ends_with("/vfx_diablo_skill2_fx.particles")));
                        assert!(cycle.units.iter().any(|u| u.program.ends_with("/vfx_diablo_skill2_objfx.particles") && u.motion.object_context()));
                        assert!(cycle.units.iter().all(|u| u.missile_frames.is_none()));
                        let outside = PreviewTarget { position_hd: [50., 0., 50.], ..target };
                        let missed = Cycle::prepare(&cast, &rig.set, &world, [0., 1.], &outside)?;
                        assert!(!missed.cues.iter().any(|(_, cue)| matches!(cue, DiabloCue::Hit)));
                    }
                    let mut ends = 0;
                    for c in &cycle.cues {
                        if matches!(c.1, DiabloCue::TravelEnd { .. }) {
                            ends += 1;
                        }
                    }
                    assert_eq!(
                        ends,
                        cycle
                            .cues
                            .iter()
                            .filter(|(_, c)| matches!(c, DiabloCue::TravelStart { .. }))
                            .count()
                    );
                    if id == 199 {
                        assert_eq!(cycle.prisons.len(), 4);
                        let Route::Prison(kinds) = &cast.route else { unreachable!() };
                        check_prison_debris(&kinds[2], &cycle);
                        for kind in kinds.iter() {
                            let count = kind.class.skill1_fx.iter().filter(|event| event.withheld.is_none()).count();
                            assert!(count > 0);
                            assert_eq!(
                                cycle.units.iter().filter(|u| u.label.contains(&kind.class.monstats)).count(),
                                count
                            );
                        }
                        assert!(!cycle.cues.iter().any(|(_, c)| matches!(c, DiabloCue::Hit)));
                    } else if id != 349 {
                        assert!(
                            cycle.cues.iter().any(|(_, c)| matches!(c, DiabloCue::Hit)),
                            "no contact on {monster} {id}"
                        );
                    }
                    if id == 349 {
                        let rock: Vec<_> = cycle.units.iter().filter(|u| u.program == cast.plan.program).collect();
                        assert_eq!(rock.len(), 149);
                        assert_eq!(((rock[0].delay_s * 25.).round() as u32) - cast.release, 8);
                        let explosions: Vec<_> = cycle
                            .units
                            .iter()
                            .filter(|u| u.program == cast.plan.subs[0].plan.program)
                            .collect();
                        assert_eq!(explosions.len(), rock.len());
                        for (r, e) in rock.iter().zip(explosions.iter()) {
                            assert!((e.delay_s - r.delay_s - 1.).abs() < 0.0001);
                            let end = r.motion.path(1.).0;
                            for j in 0..3 {
                                assert!((r.anchor[j] + end[j] - e.anchor[j]).abs() < 0.0001);
                            }
                        }
                        assert!(rock.iter().any(|u| u.anchor[0] != rock[0].anchor[0]));
                    }
                    if id == 197 {
                        let Route::Storm(storm) = &cast.route else { unreachable!() };
                        assert_eq!(storm.count, if monster == "diablo" { 3 } else { 2 });
                    }
                    if id == 193 || id == 199 || cycle.units.iter().any(|u| !checked_programs.contains(&u.program)) {
                        let resource = DiabloResources::load(&repo, &cast, &rig.set)?;
                        if id == 199 {
                            check_prison_surface(&resource, &*read);
                        }
                        if id == 349 {
                            let rock = &resource.programs[&cast.plan.program].effect;
                            let mut controls = 0;
                            for (i, r) in rock.records.iter().enumerate() {
                                if !r.files.contains_key(d2r_render::map_particles::default_mesh::SIDECAR) {
                                    continue;
                                }
                                controls += 1;
                                assert_eq!(r.ps.2, "83729bd83cf53698fc7f90789e5fe7a5623c8a131b809f0cd257c3ca6f3d9ab9");
                                assert!(!r.files.contains_key(d2r_render::map_particles::default_mesh::MESH_TANGENTS));
                                assert!(rock.geometry[i].0.chunks_exact(76).all(|v| v[28..44] == [0; 16]));
                            }
                            assert!(controls > 0, "installed Diablogeddon Default_Mesh control");
                        }
                        for unit in &cycle.units {
                            let prison_socket = monster == "diablo" && id == 199 && unit.label.contains("boneprison3");
                            if !checked_programs.insert(unit.program.clone()) && !prison_socket {
                                continue;
                            }
                            let mut sample = unit.clone();
                            sample.delay_s = 0.;
                            let release = Release {
                                time: 0.,
                                bone: String::new(),
                                offset: [0.; 3],
                            };
                            let native = resource
                                .programs
                                .get(&sample.program)
                                .ok_or_else(|| format!("unbound {}", sample.program))?;
                            let mut fx =
                                castfx::CastFx::from_bound_unit(native.clone(), sample, &release, None, 0, 1, false)
                                    .map_err(|e| e.to_string())?;
                            let mut drew = false;
                            for frame in 0..120 {
                                fx.step_at(&world, f64::from(frame) / 60.).map_err(|e| e.to_string())?;
                                if fx
                                    .draw(resource.sources.catalogue())
                                    .is_some_and(|groups| groups.iter().any(|(_, packets)| !packets.is_empty()))
                                {
                                    drew = true;
                                    break;
                                }
                                if fx.report.finished {
                                    break;
                                }
                            }
                            if !drew {
                                failures.push(format!(
                                    "{monster} {id} original program produced no CPU draw packets: {}",
                                    unit.program
                                ));
                            }
                        }
                        if id != 193 {
                            return Ok(());
                        }
                        let counts: Vec<_> = resource.programs.values().map(Arc::strong_count).collect();
                        let mut play = Playback::new(&resource)?;
                        let mut launches = 0;
                        let mut stops = 0;
                        let mut reaction = crate::bestiary_view::curse_target::HitReaction::default();
                        let mut accepted = Vec::new();
                        let mut contacts = 0;
                        let period = f64::from(cast.period) / 25.;
                        let mut drew = false;
                        for elapsed in [
                            0.,
                            0.39,
                            1.,
                            5.351,
                            5.365,
                            6.99,
                            period,
                            period + 0.39,
                            period + 5.6,
                            period * 2. - 0.001,
                            period * 2. + 0.45,
                        ] {
                            let draws = play.advance(
                                &cast,
                                &resource,
                                &rig.set,
                                &world,
                                [0., 1.],
                                &target,
                                elapsed,
                                &world,
                                |at, cue| match cue {
                                    DiabloCue::Hit => {
                                        contacts += 1;
                                        let before = reaction;
                                        reaction.contact(at, receiver.hit_duration);
                                        if before != reaction { accepted.push(at); }
                                    }
                                    DiabloCue::TravelStart { .. } => launches += 1,
                                    DiabloCue::TravelEnd { .. } => stops += 1,
                                    _ => {}
                                },
                            )?;
                            drew |= !draws.is_empty();
                            let mut lights = d2r_render::map_lights::MapLightSources::default();
                            d2r_render::map_particle_lights::cast_lights(
                                play.active.iter().filter_map(|(_, fx)| fx.light_input()), &mut lights, 1,
                            );
                            if elapsed == 1. {
                                assert!(lights.points.iter().any(|p| p.label.contains("lightning_hands_loop")), "missing original hose hand light");
                            }
                            if elapsed == 6.99 {
                                assert!(lights.points.is_empty(), "unreleased lights at the end of the hose tail: {:?}", lights.points);
                            }
                        }
                        assert!(drew && launches == 3 && stops == 2);
                        assert!(contacts > accepted.len() && accepted.len() >= 2);
                        assert!(accepted.windows(2).all(|p| p[1] >= p[0] + receiver.hit_duration));
                        let early = Arc::downgrade(resource.programs.get(&cast.plan.program).unwrap());
                        drop(play);
                        assert_eq!(resource.programs.values().map(Arc::strong_count).collect::<Vec<_>>(), counts);
                        assert!(early.upgrade().is_some());
                    }
                    Ok(())
                }));
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => failures.push(format!("{monster} {id}: {e}")),
                    Err(_) => failures.push(format!("{monster} {id}: assertion failed")),
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
