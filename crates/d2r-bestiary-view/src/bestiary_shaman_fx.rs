//! Source programs and preview-local playback for the Shaman flash, flight and explosion.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use d2r_render::map_actor::ActorSet;
use d2r_render::map_particles::{Catalogue, M4, ParticleStreamer, mat};
use d2r_render::map_particles::diablo::heading_quat;
use d2r_render::map_particles::particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources};

use super::{IMPACT, ShamanCast};
use super::super::effect_preview::{CAPTURE_FRAMES, DT, Live, Program, Sim};
use super::super::skull::{PreviewAim, SkullFlight, SkullPlayback, SkullSpawn, fx::{PreviewFrame, SkullCue}};

#[path = "bestiary_shaman_bounds.rs"]
mod bounds;

pub(in crate::bestiary_view) struct ShamanResources {
    flash: Program,
    flight: Program,
    impact: Program,
    sources: PreviewSources,
    bounds: Result<bounds::SourceBounds, String>,
}

impl ShamanResources {
    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &ShamanCast, actor: &ActorSet) -> Result<Self, String> {
        let flash = Program::load(repo, "flash", &cast.flash.program, Sim::Flash { active_s: cast.flash_life_s })?;
        let flight = Program::load(repo, "flight", &cast.flight.program, Sim::native_missile(&cast.flight))?;
        let impact = Program::load(repo, "impact", &cast.impact.program,
            Sim::Impact { active_s: cast.impact.range_frames / 25.0, offset: cast.impact.offset })?;
        let effects = [&flash, &flight, &impact].into_iter().map(|p| (p.effect.effect.key.clone(), p.effect.effect.clone())).collect();
        let started = std::time::Instant::now();
        let sources = PreviewSources::prepare(repo, Arc::new(Catalogue { effects })).map_err(|e| e.to_string())?;
        println!("906 bestiary Shaman source pairs prepared in {:.0} ms on the skill loader", started.elapsed().as_secs_f64() * 1e3);
        let bounds = bounds::SourceBounds::load(cast, actor, &flash, &flight, &impact);
        Ok(Self { flash, flight, impact, sources, bounds })
    }

    pub(in crate::bestiary_view) fn framing_points(&self, cast: &ShamanCast, world: &M4, center: [f32; 2], target: [f32; 2]) -> Result<Vec<[f32; 3]>, String> {
        self.bounds.as_ref().map_err(Clone::clone)?.points(cast, world, center, target)
    }
}

struct Contact { live: Live, at: [f32; 3], dir: [f32; 3], id: u64 }

pub(in crate::bestiary_view) struct ShamanPreview {
    pub(in crate::bestiary_view) repeat: super::super::cast_repeat::CastRepeat,
    playback: SkullPlayback,
    gpu: MapParticlesGpu,
    stream: ParticleStreamer,
    extent: [u32; 2],
    donor: Option<String>,
    cycle: Option<u64>,
    flash: Option<Live>,
    flash_spawned: bool,
    flight: Option<Live>,
    impacts: Vec<Contact>,
}

impl ShamanPreview {
    pub(in crate::bestiary_view) fn new(repo: &Path, cast: &ShamanCast, res: &ShamanResources, serial: u64,
        center: [f32; 2], target: [f32; 2], view: &PreviewFrame<'_>) -> Result<Self, String>
    {
        let playback = SkullPlayback::new(serial, center, target, &cast.row)?;
        let extent = [view.authored.width, view.authored.height];
        let gpu = MapParticlesGpu::prepare_translated_preview(view.device, view.queue, repo, &res.sources, view.depth,
            &view.authored.projection, extent).map_err(|e| e.to_string())?;
        let stream = ParticleStreamer::new(res.sources.catalogue().clone(), BTreeMap::new()).map_err(|e| e.to_string())?;
        Ok(Self { repeat: Default::default(), playback, gpu, stream, extent, donor: None, cycle: None,
            flash: None, flash_spawned: false, flight: None, impacts: Vec::new() })
    }

    pub(in crate::bestiary_view) fn matches(&self, serial: u64, extent: [u32; 2]) -> bool {
        self.playback.serial() == serial && self.extent == extent
    }

    pub(in crate::bestiary_view) fn stage(&mut self, cast: &ShamanCast, res: &ShamanResources, world: &M4,
        bones: &[M4], _heading: [f32; 2], elapsed: f64, view: &PreviewFrame<'_>, mut sound: impl FnMut(SkullCue<'_>)) -> Result<ParticleGpuStats, String>
    {
        let serial = self.playback.serial();
        let origin = [world[12], world[13], world[14]];
        let aim = PreviewAim::from_actor_world(world, cast.target_hd)?.with_receiver(view.target)?;
        let (cycle, cycle_start) = self.repeat.begin(elapsed, cast.duration);
        let frame = self.playback.update_cycle((cycle, elapsed - cycle_start), cast.launch_s, &cast.row, || {
            Ok((SkullSpawn { origin, release: None }, Some(aim)))
        })?;
        let contact_reached = frame.end.is_some();
        if self.cycle != Some(frame.cycle) {
            self.cycle = Some(frame.cycle);
            self.flash_spawned = false;
            self.flight = None;
        }
        let heading = [aim.forward[0], 0.0, aim.forward[1]];
        self.stream.instances.clear();
        let mut draws = Vec::new();

        if !self.flash_spawned && elapsed >= cycle_start + f64::from(cast.flash.time) {
            self.flash_spawned = true;
            self.flash = Some(Live::new(&res.flash, cycle_start + f64::from(cast.flash.time))?);
        }
        if let Some(flash) = &mut self.flash {
            let bone = bones.get(cast.flash_joint).ok_or("Shaman flash joint has no current pose")?;
            let socket = mat(bone, world);
            let anchor = [socket[12], socket[13], socket[14]];
            flash.tick(&res.flash, elapsed, anchor, &view.authored.view, |inst, t| {
                inst.set_owner_pose([0.0; 3], heading_quat(heading));
                inst.set_effect_running(t < f64::from(cast.flash_life_s));
            })?;
            let stopped = elapsed - flash.born >= f64::from(cast.flash_life_s);
            if stopped && (cast.flash.hard_kill || flash.unoccupied()) {
                self.flash = None;
            } else {
                if let Some(count) = flash.draw(&res.flash, 1, anchor, &mut self.stream, &mut draws)? {
                    println!("906 bestiary Shaman flash serial={serial} cycle={} joint={} at={anchor:?} records={count}", frame.cycle, cast.flash.bone);
                }
            }
        }
        if frame.started && let Some(flight) = frame.flight {
            self.flight = Some(Live::new_native(&res.flight, cycle_start + f64::from(cast.launch_s), frame.cycle)?);
            let at = offset_at(flight, cast.flight.offset, 0.0);
            println!("906 bestiary Shaman launch serial={serial} cycle={} missile={} at={at:?}", frame.cycle, cast.row.id);
            if !cast.row.travel_sound.is_empty() {
                sound(SkullCue::Launch { cycle: frame.cycle, name: &cast.row.travel_sound, at });
            }
        }
        if let Some((live, flight)) = self.flight.as_mut().zip(frame.flight).filter(|_| frame.position.is_some()) {
            let anchor = flight.start();
            live.tick(&res.flight, elapsed, anchor, &view.authored.view, |inst, t| {
                let now = offset_at(flight, cast.flight.offset, t);
                let next = offset_at(flight, cast.flight.offset, t + f64::from(DT));
                inst.set_owner_pose(std::array::from_fn(|i| now[i] - anchor[i]), heading_quat(flight.heading()));
                inst.set_owner_velocity(std::array::from_fn(|i| (next[i] - now[i]) / DT));
            })?;
            if let Some(count) = live.draw(&res.flight, 2, anchor, &mut self.stream, &mut draws)? {
                println!("906 bestiary Shaman flight draw serial={serial} cycle={} records={count} vm_frame={}", frame.cycle, live.inst.frame);
            }
            sound(SkullCue::Follow { cycle: frame.cycle, at: offset_at(flight, cast.flight.offset, frame.age_s) });
        }
        if frame.ended && let Some(flight) = frame.end {
            self.flight = None;
            let at = offset_at(flight, cast.impact.offset, flight.contact.time_s());
            sound(SkullCue::Contact { cycle: frame.cycle, hit_sound: flight.hit.hit_sound.as_deref(), at,
                receiver_hit: frame.receiver_contact_time(elapsed) });
            if flight.hit.explosion.as_ref().is_some_and(|spawn| spawn.name == IMPACT) {
                let born = cycle_start + f64::from(cast.launch_s) + flight.contact.time_s();
                self.impacts.push(Contact { live: Live::new(&res.impact, born)?, at: flight.impact,
                    dir: flight.heading(), id: frame.cycle + 3 });
            }
            println!("906 bestiary Shaman contact serial={serial} cycle={} tick={} reason={:?} at={at:?} source={:?}",
                frame.cycle, flight.contact.tick, flight.contact.end, flight.hit.explosion.as_ref().map(|s| &s.name));
        }
        let impact_life = f64::from(cast.impact.range_frames) / 25.0;
        for impact in &mut self.impacts {
            impact.live.tick(&res.impact, elapsed, impact.at, &view.authored.view, |inst, age| {
                inst.set_owner_pose(cast.impact.offset, heading_quat(impact.dir));
                if age >= impact_life && !inst.is_stopped() { inst.stop_effect(); }
            })?;
            if let Some(count) = impact.live.draw(&res.impact, impact.id, impact.at, &mut self.stream, &mut draws)? {
                println!("906 bestiary Shaman impact draw serial={serial} cycle={} records={count} vm_frame={} at={:?}",
                    impact.id - 3, impact.live.inst.frame, impact.at);
            }
        }
        self.impacts.retain(|p| !p.live.inst.stopped_and_drained());
        if contact_reached && self.impacts.is_empty() { self.repeat.finish(elapsed); }
        if self.gpu.lit() {
            let light = view.lighting.as_ref().ok_or("missing original Shaman particle lighting")?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = (*light.images).clone();
                self.gpu.set_lit_images(a, b).map_err(|e| e.to_string())?;
                self.donor = Some(light.donor.into());
            }
            self.gpu.set_environment(view.queue, light.bank, light.lights).map_err(|e| e.to_string())?;
        }
        let stats = self.gpu.update(view.device, view.queue, &self.stream, &draws, &view.authored.view, &view.authored.projection).map_err(|e| e.to_string())?;
        drop(self.gpu.take_released());
        Ok(stats)
    }

    pub(in crate::bestiary_view) fn encode(&self, enc: &mut wgpu::CommandEncoder, view: &PreviewFrame<'_>, stats: &mut ParticleGpuStats) -> Result<Option<wgpu::TextureView>, String> {
        self.gpu.encode(enc, view.hdr, view.hdr_view, view.depth, None, stats).map_err(|e| e.to_string())?;
        Ok(self.gpu.preview_transmission())
    }
}

fn offset_at(flight: &SkullFlight, offset: [f32; 3], age: f64) -> [f32; 3] {
    let pos = flight.position(age).unwrap_or(flight.impact);
    std::array::from_fn(|i| pos[i] + offset[i])
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Vec3};
    use d2r_render::map_particles::live_skull::enabled;
    use super::super::super::effect_preview::HZ;
    use d2r_game::missile_collision::EndKind;

    #[test]
    #[ignore = "requires the installed GameFiles and original render packets"]
    fn installed_shaman_source_phases() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
        let repo = std::env::var_os("D2R_ROOT").expect("set D2R_ROOT to the repository path");
        let repo = Path::new(&repo);
        let actor = crate::bestiary_view::load_preview_actor(repo, "fallenshaman1", None, None, &wgpu::Limits::default()).unwrap();
        for (suffix, skill, missile, speed) in [(1, 160, 22, 8), (2, 160, 23, 10), (3, 160, 24, 12),
            (4, 160, 25, 16), (5, 160, 26, 20), (7, 355, 22, 8), (8, 355, 22, 8)]
        {
            let monster = format!("fallenshaman{suffix}");
            let cast = ShamanCast::load(&read, &monster, skill, &actor.entity_path, &actor.set).unwrap();
            assert_eq!((cast.slot, cast.row.id, cast.row.vel, cast.row.range), (2, missile, speed, 40));
            assert_eq!(cast.flash.bone, "L_weapon_attach");
            assert_eq!(cast.flight.offset, [0.0, 3.0, 0.0]);
            assert_eq!(cast.impact.offset, [0.0, 4.5, 0.0]);
            assert_eq!(cast.impact.range_frames, 11.0);
            assert_eq!(cast.row.travel_sound, "monster_fireball");
            assert!((cast.launch_s / cast.duration - 12.0 / 17.0).abs() < 1.0e-6);
            let mut playback = SkullPlayback::new(1, [0.0, 0.0], [0.0, cast.target_hd], &cast.row).unwrap();
            let spawn = || Ok(SkullSpawn { origin: [0.0; 3], release: None });
            let launch = f64::from(cast.launch_s);
            assert!(playback.update(launch, cast.launch_s, cast.duration, &cast.row, spawn).unwrap().started);
            let frame = playback.update(launch + 1.601, cast.launch_s, cast.duration, &cast.row, spawn).unwrap();
            let end = frame.end.unwrap();
            assert!(frame.ended);
            assert_eq!(end.contact.end.kind(), EndKind::Barrier);
            assert_eq!(end.hit.explosion.as_ref().unwrap().name, IMPACT);
            assert_eq!(end.hit.hit_sound.as_deref(), Some("sorceress_firebolt_impact_1"));
            println!("BE5 {monster} installed cast→{missile}→{IMPACT} tick {}", end.contact.tick);

            let resources = ShamanResources::load(repo, &cast, &actor.set).unwrap();
            for program in [&resources.flash, &resources.flight, &resources.impact] {
                let mut live = Live::new(program, 0.0).unwrap();
                assert!(!live.inst.cfg.allow_reference_stubs);
                let mut peak = 0;
                for k in 0..CAPTURE_FRAMES {
                    let angle = (k % 8) as f32 * std::f32::consts::TAU / 8.0;
                    let eye = Vec3::new(35.0 * angle.sin(), 8.0 + (k % 3) as f32 * 13.0, 35.0 * angle.cos());
                    let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y).to_cols_array();
                    let time = (k as f64 + 0.01) / HZ;
                    live.tick(program, time, [14.0, 0.0, -21.0], &view, |inst, age| program.sim.pose(inst, age as f32))
                        .unwrap_or_else(|e| panic!("{} frame {k}: {e}", program.effect.effect.key));
                    peak = peak.max(program.effect.frames(&live.inst).unwrap().iter().filter(|p| enabled(p)).count());
                }
                assert!(peak > 0, "{} supplied no renderable live records", program.effect.effect.key);
                println!("BE5 {monster} {} rotating live View capacity peak={peak} sourceRecords={}", program.effect.effect.key, program.effect.configs.len());
            }
        }
    }
}
