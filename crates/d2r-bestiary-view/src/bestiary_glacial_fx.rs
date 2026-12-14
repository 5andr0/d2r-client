//! Preview-owned playback of the installed Glacial Spike cast and missile programs.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use d2r_render::map_particles::{Catalogue, ParticleDraw, M4, ParticleStreamer, mat};
use d2r_render::map_particles::diablo::heading_quat;
use d2r_render::map_particles::particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources};

use super::GlacialCast;
use super::super::effect_preview::{Live, MissileFlight as Flight, MissileImpact as Impact, Program, Sim};
use super::super::skull::{PreviewAim, SkullFlight, SkullPlayback, fx::{PreviewFrame, SkullCue}};

#[path = "bestiary_glacial_bounds.rs"]
mod bounds;

pub(in crate::bestiary_view) struct GlacialResources {
    flash: Program,
    flight: Program,
    impact: Program,
    sources: Arc<PreviewSources>,
    centre_bounds: Result<bounds::CentreBounds, String>,
}

type ProgramSpec<'a> = (&'static str, &'a str, Sim);

fn program_specs(cast: &GlacialCast) -> [ProgramSpec<'_>; 3] {
    let flash = match cast.flash_life_s {
        Some(active_s) => Sim::Flash { active_s },
        None => Sim::NativeFlash { active_s: f32::INFINITY,
            root_word: d2r_particles::pvm::set::root_word_policy(&cast.flash.program, 0) },
    };
    [
        ("flash", &cast.flash.program, flash),
        ("flight", &cast.flight.program, Sim::native_missile(&cast.flight)),
        // The original centre is a stationary missile, using the gameplay constructor profile.
        ("impact", &cast.impact.program, Sim::native_missile(&cast.impact)),
    ]
}

fn load_program(repo: &Path, (phase, key, sim): ProgramSpec<'_>) -> Result<Program, String> {
    Program::load_in(repo, "bestiary-glacial", "Glacial Spike", phase, key, sim)
}

impl GlacialResources {
    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &GlacialCast) -> Result<Self, String> {
        let [flash, flight, impact] = program_specs(cast);
        // Each phase has a separate prepared key and original program. Overlap
        // the read/bind work on the selection worker, preserving phase order.
        let programs = std::thread::scope(|scope| {
            let flash = scope.spawn(|| load_program(repo, flash));
            let flight = scope.spawn(|| load_program(repo, flight));
            let impact = load_program(repo, impact);
            let flash = flash.join().map_err(|_| "Glacial flash preparation stopped");
            let flight = flight.join().map_err(|_| "Glacial flight preparation stopped");
            Ok::<_, String>([flash??, flight??, impact?])
        })?;
        Self::build(repo, programs)
    }

    fn build(repo: &Path, [flash, flight, impact]: [Program; 3]) -> Result<Self, String> {
        let effects = [&flash, &flight, &impact].into_iter()
            .map(|program| (program.effect.effect.key.clone(), program.effect.effect.clone()))
            .collect();
        let sources = PreviewSources::prepare(repo, Arc::new(Catalogue { effects }))
            .map_err(|error| error.to_string())?;
        let centre_bounds = bounds::CentreBounds::load(&impact);
        Ok(Self { flash, flight, impact, sources: Arc::new(sources), centre_bounds })
    }

    pub(in crate::bestiary_view) fn sources(&self) -> &Arc<PreviewSources> { &self.sources }

    pub(in crate::bestiary_view) fn framing_points(&self, cast: &GlacialCast, origin: [f32; 3],
        center: [f32; 2], target: [f32; 2], floor: f32) -> Result<Vec<[f32; 3]>, String>
    {
        let flight = SkullPlayback::new(0, center, target, &cast.row)?.trace(&cast.row, origin)?;
        if cast.impact_at(&flight.hit).is_none() { return Err("Glacial Spike trajectory has no authored centre".into()); }
        self.centre_bounds.as_ref().map_err(Clone::clone)?.points(flight.impact, flight.heading(), floor)
    }
}

struct Flash { live: Live, cycle: u64 }

pub(in crate::bestiary_view) struct GlacialPreview {
    playback: Playback,
    gpu: MapParticlesGpu,
    donor: Option<String>,
}

struct Playback {
    repeat: super::super::cast_repeat::CastRepeat,
    serial: u64,
    stream: ParticleStreamer,
    current_cycle: Option<u64>,
    flash_started: bool,
    launch_cycle: Option<u64>,
    flash: Option<Flash>,
    flights: Vec<Flight>,
    impacts: Vec<Impact>,
}

impl Playback {
    fn new(resources: &GlacialResources, serial: u64) -> Result<Self, String> {
        let stream = ParticleStreamer::new(resources.sources.catalogue().clone(), BTreeMap::new())
            .map_err(|error| error.to_string())?;
        Ok(Self { repeat: Default::default(), serial, stream, current_cycle: None, flash_started: false,
            launch_cycle: None, flash: None, flights: Vec::new(), impacts: Vec::new() })
    }

    fn advance(&mut self, cast: &GlacialCast, res: &GlacialResources, world: &M4,
        bones: &[M4], elapsed: f64, camera: &M4, target: Option<super::super::skull::PreviewTarget>,
        mut sound: impl FnMut(SkullCue<'_>), mut cast_sound: impl FnMut(&str, [f32; 3])) -> Result<Vec<ParticleDraw>, String>
    {
        if !elapsed.is_finite() || elapsed < 0.0 {
            return Err("invalid Glacial Spike playback time".into());
        }
        let heading = PreviewAim::actor_forward(world)?;
        let serial = self.serial;
        let (cycle, cycle_start) = self.repeat.begin(elapsed, cast.duration);
        let origin = [world[12], world[13], world[14]];
        self.stream.instances.clear();
        let mut draws = Vec::new();

        if self.current_cycle != Some(cycle) {
            self.current_cycle = Some(cycle);
            self.flash_started = false;
            if let Some(name) = &cast.start_sound { cast_sound(name, origin); }
        }
        let flash_at = cycle_start + f64::from(cast.flash.time);
        if elapsed >= flash_at && !self.flash_started {
            self.flash_started = true;
            let live = if cast.flash_life_s.is_some() { Live::new(&res.flash, flash_at)? }
                else { Live::new_native(&res.flash, flash_at, cycle)? };
            self.flash = Some(Flash { live, cycle });
        }
        if let Some(flash) = &mut self.flash {
            let bone = bones.get(cast.flash_joint).ok_or("Glacial Spike flash joint has no current pose")?;
            let socket = mat(bone, world);
            let anchor = [socket[12], socket[13], socket[14]];
            flash.live.tick(&res.flash, elapsed, anchor, camera, |inst, age| {
                inst.set_owner_pose([0.0; 3], heading_quat([heading[0], 0.0, heading[1]]));
                if let Some(life) = cast.flash_life_s { inst.set_effect_running(age < f64::from(life)); }
            })?;
            let age = elapsed - flash.live.born;
            if cast.flash_life_s.is_some_and(|life| age >= f64::from(life) && (cast.flash.hard_kill || flash.live.unoccupied())) {
                self.flash = None;
            } else if let Some(count) = flash.live.draw(&res.flash, 1, anchor, &mut self.stream, &mut draws)? {
                println!("906 bestiary Glacial flash serial={serial} cycle={} joint={} at={anchor:?} records={count}", flash.cycle, cast.flash.bone);
            }
        }

        let launch_at = cycle_start + f64::from(cast.launch_s);
        if elapsed >= launch_at && self.launch_cycle != Some(cycle) {
            self.launch_cycle = Some(cycle);
            let aim = PreviewAim::from_actor_world(world, super::super::DEFAULT_TARGET_HD)?.with_receiver(target)?;
            let path = SkullFlight::trace_aim(&cast.row, origin, aim)?;
            let flight = Flight { live: Live::new_native(&res.flight, launch_at, cycle)?, path, cycle, contacted: false };
            let at = flight.position(&cast.flight, 0.0);
            println!("906 bestiary Glacial launch serial={serial} cycle={cycle} missile={} at={at:?}", cast.row.id);
            if !cast.row.travel_sound.is_empty() && elapsed < flight.contact_time() {
                sound(SkullCue::Launch { cycle, name: &cast.row.travel_sound, at });
            }
            self.flights.push(flight);
        }
        for flight in &mut self.flights {
            let stopped = flight.live.inst.is_stopped();
            flight.tick(&cast.flight, &res.flight, elapsed, camera)?;
            let cycle = flight.cycle;
            if !stopped && flight.live.inst.is_stopped() {
                println!("906 bestiary Glacial flight soft stop serial={serial} cycle={cycle} vm_frame={}", flight.live.inst.frame);
            }
            if !flight.retired(elapsed)
                && let Some(count) = flight.live.draw(&res.flight, cycle * 2 + 2, flight.path.start(), &mut self.stream, &mut draws)?
            {
                let at = flight.position(&cast.flight, elapsed - flight.live.born);
                println!("906 bestiary Glacial flight draw serial={serial} cycle={cycle} records={count} vm_frame={} at={at:?}", flight.live.inst.frame);
            }
            if elapsed < flight.contact_time() {
                sound(SkullCue::Follow { cycle, at: flight.position(&cast.flight, elapsed - flight.live.born) });
            } else if !flight.contacted {
                flight.contacted = true;
                let centre = cast.impact_at(&flight.path.hit);
                let at = flight.path.tracked_position(centre.map_or(cast.flight.offset, |part| part.offset), None, flight.path.contact.time_s());
                sound(SkullCue::Contact { cycle, hit_sound: flight.path.hit.hit_sound.as_deref(), at,
                    receiver_hit: flight.path.hits_receiver().then(|| flight.contact_time()) });
                if centre.is_some() {
                    self.impacts.push(Impact { live: Live::new_native(&res.impact, flight.contact_time(), cycle)?,
                        at: flight.path.impact, dir: flight.path.heading(), cycle });
                }
                println!("906 bestiary Glacial contact serial={serial} cycle={cycle} tick={} reason={:?} at={at:?} centre={:?}",
                    flight.path.contact.tick, flight.path.contact.end, centre.map(|part| &part.missile));
            }
        }
        self.flights.retain(|flight| !flight.retired(elapsed));
        for impact in &mut self.impacts {
            impact.tick(&cast.impact, &res.impact, elapsed, camera)?;
            if let Some(count) = impact.live.draw(&res.impact, impact.cycle * 2 + 3, impact.at, &mut self.stream, &mut draws)? {
                println!("906 bestiary Glacial impact draw serial={serial} cycle={} records={count} vm_frame={} at={:?}",
                    impact.cycle, impact.live.inst.frame, impact.at);
            }
        }
        self.impacts.retain(|impact| !impact.retired(&cast.impact, elapsed));
        if self.launch_cycle == Some(cycle)
            && self.flights.iter().all(|f| f.contacted && f.finished(elapsed))
            && self.impacts.iter().all(|h| h.finished(&cast.impact, elapsed)) {
            self.repeat.finish(elapsed);
        }
        Ok(draws)
    }
}

impl GlacialPreview {
    pub(in crate::bestiary_view) fn new(_cast: &GlacialCast, resources: &GlacialResources, serial: u64, _center: [f32; 2], _target: [f32; 2], gpu: MapParticlesGpu) -> Result<Self, String> {
        Ok(Self { playback: Playback::new(resources, serial)?, gpu, donor: None })
    }

    pub(in crate::bestiary_view) fn repeat(&self) -> super::super::cast_repeat::CastRepeat { self.playback.repeat }

    pub(in crate::bestiary_view) fn stage(&mut self, cast: &GlacialCast, res: &GlacialResources, world: &M4,
        bones: &[M4], _heading: [f32; 2], elapsed: f64, view: &PreviewFrame<'_>,
        sound: impl FnMut(SkullCue<'_>), cast_sound: impl FnMut(&str, [f32; 3])) -> Result<ParticleGpuStats, String>
    {
        let camera = &view.authored.view;
        let draws = self.playback.advance(cast, res, world, bones, elapsed, camera, view.target, sound, cast_sound)?;
        if self.gpu.lit() {
            let light = view.lighting.as_ref().ok_or("missing original Glacial Spike particle lighting")?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = (*light.images).clone();
                self.gpu.set_lit_images(a, b).map_err(|error| error.to_string())?;
                self.donor = Some(light.donor.into());
            }
            self.gpu.set_environment(view.queue, light.bank, light.lights).map_err(|error| error.to_string())?;
        }
        let stats = self.gpu.update(view.device, view.queue, &self.playback.stream, &draws, camera, &view.authored.projection)
            .map_err(|error| error.to_string())?;
        drop(self.gpu.take_released());
        Ok(stats)
    }

    pub(in crate::bestiary_view) fn encode(&self, enc: &mut wgpu::CommandEncoder, view: &PreviewFrame<'_>,
        stats: &mut ParticleGpuStats) -> Result<Option<wgpu::TextureView>, String>
    {
        self.gpu.encode(enc, view.hdr, view.hdr_view, view.depth, None, stats).map_err(|error| error.to_string())?;
        Ok(self.gpu.preview_transmission())
    }
}

#[cfg(test)]
mod tests {
    use glam::{Mat4, Vec3};
    use d2r_render::map_particles::live_skull::enabled;

    use super::*;
    use crate::bestiary_view::skills::effect_preview::HZ;

    #[test]
    #[ignore = "requires the installed Glacial Spike source and existing prepared entries"]
    fn installed_glacial_first_preparation_parity() {
        use std::time::Instant;

        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let root = std::env::var_os("D2R_ROOT").expect("repository with installed capture inputs");
        let repo = Path::new(&root);
        let actor = crate::bestiary_view::load_preview_actor(repo, "summoner", None, None, &wgpu::Limits::default()).unwrap();
        let start = Instant::now();
        let cast = GlacialCast::load(&read, "summoner", 55, &actor.entity_path, &actor.set).unwrap();
        println!("BE1 Glacial cold cast source ms={:.3}", start.elapsed().as_secs_f64() * 1000.0);

        let mut arms = [Vec::new(), Vec::new()];
        let mut check = [None, None];
        // A fresh source result on every sample and the same installed,
        // prepared disk cache on both arms. Alternate the order.
        for case in 0..8 {
            for arm in [case % 2, 1 - case % 2] {
                let start = Instant::now();
                let resources = if arm == 0 {
                    let [flash, flight, impact] = program_specs(&cast);
                    let mut last = start;
                    let mut load = |spec: ProgramSpec<'_>| {
                        let phase = spec.0;
                        let program = load_program(repo, spec).unwrap();
                        let elapsed = last.elapsed().as_secs_f64() * 1000.0;
                        last = Instant::now();
                        println!("BE1 Glacial sequential phase={phase} case={case} ms={elapsed:.3}");
                        program
                    };
                    let programs = [load(flash), load(flight), load(impact)];
                    let resources = GlacialResources::build(repo, programs).unwrap();
                    println!("BE1 Glacial sequential phase=assemble case={case} ms={:.3}",
                        last.elapsed().as_secs_f64() * 1000.0);
                    resources
                } else {
                    GlacialResources::load(repo, &cast).unwrap()
                };
                let ms = start.elapsed().as_secs_f64() * 1000.0;
                arms[arm].push(ms);
                println!("BE1 Glacial prepared case={case} parallel={} ms={ms:.3}", arm == 1);
                if case == 7 {
                    check[arm] = Some(parity_signature(&cast, &resources));
                }
            }
        }
        assert_eq!(check[0], check[1]);
        println!("BE1 Glacial source/output parity {}", check[1].as_ref().unwrap());
        println!("BE1 Glacial CPU sample {}", serde_json::json!({
            "sequential_ms": arms[0], "parallel_ms": arms[1],
        }));
    }

    fn parity_signature(cast: &GlacialCast, resources: &GlacialResources) -> serde_json::Value {
        let actor_origin = [0.0; 3];
        let bounds = resources.framing_points(cast, actor_origin, [0.0; 2], [0.0, 30.0], 0.).unwrap();
        let view = Mat4::look_at_rh(Vec3::new(16., 19., -27.), Vec3::ZERO, Vec3::Y).to_cols_array();
        let digest = d2r_assets::prepared::sha256_hex;
        let mut texture_digests = BTreeMap::new();
        let programs = [&resources.flash, &resources.flight, &resources.impact].map(|program| {
            let effect = &program.effect.effect;
            for path in effect.textures.iter().flatten() {
                texture_digests.entry(path.clone())
                    .or_insert_with(|| digest(&std::fs::read(path).unwrap()));
            }
            let records: Vec<_> = effect.records.iter().zip(&effect.geometry).map(|(record, (vb, ib))| {
                serde_json::json!({
                    "part": record.part, "frames": record.frames, "vs": record.vs.2, "ps": record.ps.2,
                    "geometry": [digest(vb), digest(ib)],
                    "files": record.files.iter().map(|(name, bytes)| (name, digest(bytes))).collect::<BTreeMap<_, _>>(),
                })
            }).collect();

            let mut live = Live::new_native(program, 0., 0).unwrap();
            let mut packets = Vec::new();
            let mut visible = 0;
            for frame in 0..=100 {
                let time = (f64::from(frame) + 0.001) / HZ;
                live.tick(program, time, [3., 9., 2.], &view, |inst, age| program.sim.pose(inst, age as f32)).unwrap();
                for packet in program.effect.frames(&live.inst).unwrap() {
                    visible += usize::from(enabled(&packet));
                    packets.extend_from_slice(&packet.sample);
                    for (name, layer) in packet.side {
                        packets.extend_from_slice(name.as_bytes());
                        packets.extend_from_slice(&layer);
                    }
                }
            }
            assert!(visible > 0, "{} never produced a visible output", effect.key);
            serde_json::json!({
                "program": effect.key, "records": records.len(),
                "source_sha256": digest(&serde_json::to_vec(&records).unwrap()),
                "live_packets_sha256": digest(&packets), "visible_packets": visible,
            })
        });
        serde_json::json!({
            "programs": programs, "bounds": bounds, "texture_paths": texture_digests.len(),
            "textures_sha256": digest(&serde_json::to_vec(&texture_digests).unwrap()),
        })
    }

    fn max_self_id(live: &Live) -> u64 {
        live.inst.pools.iter().flat_map(|pool| &pool.particles)
            .map(|particle| particle.self_id).max().unwrap_or(0)
    }

    fn visible(program: &Program, live: &Live) -> usize {
        program.effect.frames(&live.inst).unwrap().iter().filter(|frame| enabled(frame)).count()
    }

    #[test]
    #[ignore = "requires the original installed Glacial Spike actor and render packets"]
    fn installed_glacial_preview_render_packets_and_soft_stop() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        let repo = Path::new(&repo);
        let mut observed_births_after_stop = false;
        for (monster, hd, skill, target, eye) in [
            ("summoner", "summoner", 55, [0.0, 30.0], Vec3::new(16.0, 19.0, -27.0)),
            ("fallenshaman6", "fallenshaman1", 348, [-24.0, 18.0], Vec3::new(-12.0, 21.0, 27.0)),
        ] {
            let actor = crate::bestiary_view::load_preview_actor(repo, hd, None, None, &wgpu::Limits::default()).unwrap();
            let cast = GlacialCast::load(&read, monster, skill, &actor.entity_path, &actor.set).unwrap();
            let res = GlacialResources::load(repo, &cast).unwrap();
            let smoke = res.impact.effect.configs.iter().filter(|r| r.layer == 6).collect::<Vec<_>>();
            assert_eq!(smoke.len(), 15, "original center SmokeRing records");
            let gameplay_atlas = d2r_render::map_particles::castapi::state::atlas_screen_aligned(&cast.impact.program);
            assert!(smoke.iter().all(|r| r.mode == 0 && r.atlas.is_some() && r.screen_aligned == gameplay_atlas));
            let chunks = res.flight.effect.configs.iter().filter(|r| r.layer == 25).collect::<Vec<_>>();
            assert_eq!(chunks.len(), 3, "original projectile chunk records");
            assert!(chunks.iter().all(|r| r.mesh && r.default_mesh));
            let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y).to_cols_array();
            let trajectory = SkullPlayback::new(1, [0.0; 2], target, &cast.row).unwrap();
            let path = trajectory.trace(&cast.row, [0.0; 3]).unwrap();
            assert!(cast.impact_at(&path.hit).is_some());
            let points = res.framing_points(&cast, [0.0; 3], [0.0; 2], target, 0.).unwrap();
            assert_eq!(points.len(), 8);
            assert!(points.iter().all(|p| p[1] >= 0. && p.iter().all(|x| x.is_finite())));
            assert!(points.iter().any(|p| p[1] > 8.));
            let mut flight = Flight { live: Live::new_native(&res.flight, 0.0, u64::from(monster == "fallenshaman6")).unwrap(),
                path, cycle: 0, contacted: false };
            let mut flash = Live::new(&res.flash, 0.0).unwrap();
            let mut impact = Impact { live: Live::new_native(&res.impact, flight.contact_time(), 0).unwrap(),
                at: flight.path.impact, dir: flight.path.heading(), cycle: 0 };
            let mut peaks = [0; 4];
            let mut before_stop_id = 0;
            let mut last_id = 0;
            let mut stop_frame = None;
            let end = impact.retire_at(&cast.impact).max(flight.retire_at());
            for frame in 0..=(end * HZ).ceil() as usize {
                let time = (frame as f64 + 0.001) / HZ;
                flash.tick(&res.flash, time, [3.0, 9.0, 2.0], &view, |inst, age| res.flash.sim.pose(inst, age as f32)).unwrap();
                peaks[0] = peaks[0].max(visible(&res.flash, &flash));
                if !flight.retired(time) {
                    flight.tick(&cast.flight, &res.flight, time, &view).unwrap();
                }
                let after_stop = flight.live.inst.is_stopped();
                let flight_visible = visible(&res.flight, &flight.live);
                let bucket = if after_stop { 2 } else { 1 };
                peaks[bucket] = peaks[bucket].max(flight_visible);
                last_id = last_id.max(max_self_id(&flight.live));
                if after_stop {
                    stop_frame.get_or_insert(flight.live.inst.frame);
                } else {
                    before_stop_id = last_id;
                }
                if time >= flight.contact_time() && !impact.retired(&cast.impact, time) {
                    impact.tick(&cast.impact, &res.impact, time, &view).unwrap();
                    peaks[3] = peaks[3].max(visible(&res.impact, &impact.live));
                }
            }
            let live_at_retirement = [&flight.live, &impact.live].map(|live| {
                (0..live.inst.pools.len()).map(|layer| live.inst.alive(layer)).sum::<usize>()
            });
            println!("BE5 {monster} Glacial original records [flash, flight, soft tail, centre]={peaks:?} post-stop-id-span={} tick={} live_at_retirement={live_at_retirement:?}",
                last_id - before_stop_id, flight.path.contact.tick);
            assert!([peaks[0], peaks[1], peaks[3]].into_iter().all(|count| count > 0),
                "{monster} live flash, flight and centre peaks {peaks:?}");
            assert!(flight.live.inst.frame > stop_frame.unwrap(), "{monster} stopped flight no longer ticked");
            observed_births_after_stop |= last_id > before_stop_id;
            assert!(impact.live.inst.is_stopped());
            assert!(flight.retired(end) && impact.retired(&cast.impact, end));
            assert_eq!([visible(&res.flight, &flight.live), visible(&res.impact, &impact.live)], [0, 0]);
            assert!([&flash, &flight.live, &impact.live].iter().all(|live| !live.inst.cfg.allow_reference_stubs));
        }
        assert!(observed_births_after_stop, "neither original flight fixture ticked post-stop births");
    }

    #[test]
    #[ignore = "requires the original installed Summoner staff, spike and impact programs"]
    fn installed_summoner_glacial_staff_and_centre_profiles() {
        use crate::bestiary_view::skills::skull::PreviewTarget;
        use d2r_render::map_particles::cast::missile_instance_config;
        use d2r_particles::pvm::{EffectInstance, runtime::ViewInput, set::root_word_policy};

        let storage = d2r_assets::gamefiles::require();
        let read = |key: &str| storage.read(key).map_err(|error| format!("{key}: {error}"));
        let root = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&root);
        let actor = crate::bestiary_view::load_preview_actor(repo, "summoner", None, None, &wgpu::Limits::default()).unwrap();
        let cast = GlacialCast::load(&read, "summoner", 55, &actor.entity_path, &actor.set).unwrap();
        assert_eq!(cast.flash.duration, 0.0);
        assert!(cast.flash_life_s.is_none() && cast.flight.track_transition.is_none());
        let res = GlacialResources::load(repo, &cast).unwrap();
        let mut old_new = [Vec::new(), Vec::new()];
        let mut farthest = [0.0f32; 2];
        for (run, yaw) in [-0.72f32, 1.26].into_iter().enumerate() {
            let world = (Mat4::from_rotation_y(yaw) * Mat4::from_cols_array(&actor.world0)).to_cols_array();
            let aim = PreviewAim::from_actor_world(&world, 30.0).unwrap();
            let forward = aim.forward;
            let target = PreviewTarget { position_hd: [forward[0] * 14.0, 0.0, forward[1] * 14.0], size: 2,
                alive: true, hostile: true, attackable: true };
            let path = SkullFlight::trace_aim(&cast.row, [0.0; 3], aim.with_receiver(Some(target)).unwrap()).unwrap();
            assert!(path.hits_receiver());
            let heading = path.heading();
            assert!(heading[0] * forward[0] + heading[2] * forward[1] > 0.995);
            let flash_pose = actor.set.pose_matrices(cast.clip(), cast.launch_s).unwrap();
            let socket = mat(&flash_pose.world[cast.flash_joint], &world);
            assert!((socket[13] - cast.flight.offset[1]).abs() > 0.5);
            assert_eq!(path.tracked_position(cast.flight.offset, None, 0.0)[1], 4.0);

            let root_word = root_word_policy(&cast.impact.program, run as u64);
            let cfg = missile_instance_config(root_word, run as u64, cast.impact.range_frames);
            let mut gameplay = EffectInstance::new(res.impact.effect.program.clone(), cfg).unwrap();
            let mut impact = Impact { live: Live::new_native(&res.impact, 0., run as u64).unwrap(), at: [0.; 3], dir: heading, cycle: 0 };
            let mut native_flash = Live::new_native(&res.flash, 0., run as u64).unwrap();
            let mut reference_cfg = native_flash.inst.cfg.clone();
            reference_cfg.native_axes = false;
            let mut reference_flash = Live::from_source_instance(EffectInstance::new(res.flash.effect.program.clone(), reference_cfg).unwrap(), 0.);
            for frame in 0..=179 {
                let time = (frame as f64 + 0.001) / HZ;
                let eye = Vec3::new((yaw + time as f32).sin() * 24., 11. + 8. * time as f32, (yaw + time as f32).cos() * 24.);
                let view = Mat4::look_at_rh(eye, Vec3::Y * 4., Vec3::Y).to_cols_array();
                let pose = actor.set.pose_matrices(cast.clip(), cast.pose_seconds(time)).unwrap();
                let mount = mat(&pose.world[cast.flash_joint], &world);
                let anchor = [mount[12], mount[13], mount[14]];
                let local_heading = heading_quat([forward[0], 0., forward[1]]);
                for (index, flash) in [&mut reference_flash, &mut native_flash].into_iter().enumerate() {
                    flash.tick(&res.flash, time, anchor, &view, |inst, _| inst.set_owner_pose([0.; 3], local_heading)).unwrap();
                    let rows = res.flash.effect.frames(&flash.inst).unwrap();
                    let active: Vec<_> = rows.iter().filter(|row| enabled(row)).map(|row| row.sample).collect();
                    if !active.is_empty() { farthest[index] = farthest[index].max(time as f32); }
                    if run == 0 { old_new[index].push(active); }
                }
                if frame <= 64 {
                    impact.tick(&cast.impact, &res.impact, time, &view).unwrap();
                    gameplay.set_view(ViewInput { view });
                    gameplay.set_owner_pose(cast.impact.offset, heading_quat(heading));
                    if frame as f32 / 60. >= cast.impact.range_s() { gameplay.stop_effect(); }
                    gameplay.tick_frame(1. / 60.).unwrap();
                    assert_eq!(gameplay.frame, impact.live.inst.frame);
                    let sample = |instance| res.impact.effect.frames(instance).unwrap().into_iter()
                        .map(|frame| (frame.sample, frame.side)).collect::<Vec<_>>();
                    assert_eq!(sample(&gameplay), sample(&impact.live.inst));
                }
            }
            println!("BE5 Summoner unit contact heading={heading:?} tick={} mounted_staff={:?} missile_height={}",
                path.contact.tick, &socket[12..15], cast.flight.offset[1]);
        }
        assert_ne!(old_new[0], old_new[1], "the real staff program must exercise the native axis");
        assert!(farthest[1] > 0., "natural one-shot staff tail {farthest:?}");
        println!("BE5 Summoner staff last draw Z-up/Y-up={farthest:?} and same-seed gameplay centre packets matched at both headings");

        let aim = PreviewAim::from_actor_world(&actor.world0, 30.0).unwrap();
        let receiver = PreviewTarget {
            position_hd: [aim.center[0] + 14. * aim.forward[0], actor.world0[13], aim.center[1] + 14. * aim.forward[1]], size: 2,
            alive: true, hostile: true, attackable: true };
        let view = Mat4::look_at_rh(Vec3::new(14.0, 18.0, -26.0), Vec3::Y * 4.0, Vec3::Y).to_cols_array();
        for (rate, target) in [(24., None), (30., Some(receiver)), (60., Some(receiver)), (120., None)] {
            let mut play = Playback::new(&res, 17).unwrap();
            let mut release = [None; 2];
            let mut packet = [None; 2];
            let mut impact_seen = [false; 2];
            let mut previous_end = None;
            let mut contacts = Vec::new();
            for frame in 0..(30. * rate) as usize {
                let time = frame as f64 / rate;
                let (cycle, start) = play.repeat.sample(time, cast.duration);
                if cycle == 2 { break; }
                let n = cycle as usize;
                if start == time && n > 0 {
                    assert!(previous_end.is_some_and(|end| time > end && time - end <= 1. / rate + 1e-6));
                    assert!(play.flights.iter().all(|f| f.finished(time)) && play.impacts.iter().all(|h| h.finished(&cast.impact, time)));
                }
                let pose = actor.set.pose_matrices(cast.clip(), play.repeat.pose(time, cast.duration, cast.duration)).unwrap();
                let draws = play.advance(&cast, &res, &actor.world0, &pose.world, time, &view, target, |cue| {
                    if let SkullCue::Contact { cycle, receiver_hit, .. } = cue {
                        assert_eq!(receiver_hit.is_some(), target.is_some(), "receiver collision vs showcase terrain");
                        contacts.push(cycle);
                    }
                }, |_, _| {}).unwrap();
                let scheduled = start + f64::from(cast.launch_s);
                if play.launch_cycle == Some(cycle) && release[n].is_none() {
                    assert!((scheduled..scheduled + 1. / rate + 1e-6).contains(&time));
                    release[n] = Some(time);
                }
                if draws.iter().any(|d| d.instance == 2 * cycle + 2) { packet[n].get_or_insert(time); }
                impact_seen[n] |= play.impacts.iter().any(|h| h.cycle == cycle);
                if play.launch_cycle == Some(cycle) && play.flights.iter().all(|f| f.finished(time)) && play.impacts.iter().all(|h| h.finished(&cast.impact, time)) {
                    previous_end = Some(time);
                }
            }
            assert!(release.iter().all(Option::is_some) && packet.iter().all(Option::is_some));
            assert_eq!(impact_seen, [true; 2]);
            assert_eq!(contacts, [0, 1]);
            println!("Summoner Glacial Spike {rate}Hz receiver={} launches={release:?} first_packets={packet:?} last_group_end={previous_end:?}", target.is_some());
        }
    }
}
