//! Bestiary projectile playback for Succubus, Knight and Imp casts.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use d2r_render::map_actor::ActorSet;
use d2r_render::map_particles::{Catalogue, M4, ParticleStreamer};
use d2r_render::map_particles::cast::{AFTER_RANGE_CAP_S, CasterPlan, MissilePlan};
use d2r_render::map_particles::particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources};

use super::{ProjectileCast, ProjectileSource};
use super::super::effect_preview::{HZ, Live, MissileFlight, MissileImpact, Program, Sim};
use super::super::skull::{PreviewAim, PreviewTarget, SkullFlight, SkullPlayback, fx::{PreviewFrame, SkullCue, release_at}};

pub(in crate::bestiary_view) struct ProjectileResources {
    flight: Program,
    impact: Program,
    overlay: Option<Program>,
    sources: Arc<PreviewSources>,
}

impl ProjectileResources {
    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &ProjectileCast) -> Result<Self, String> {
        let (flight, impact) = load_programs(repo, cast)?;
        let overlay = match &cast.source {
            ProjectileSource::Bolt { imp_cast: Some(imp), .. } => Some(Program::load_gameplay_overlay(
                repo, "bestiary-imp-fireball", &imp.overlay, cast.duration)?),
            _ => None,
        };
        let effects = [&flight, &impact].into_iter().chain(overlay.iter())
            .map(|program| (program.effect.effect.key.clone(), program.effect.effect.clone()))
            .collect();
        let sources = PreviewSources::prepare(repo, Arc::new(Catalogue { effects }))
            .map_err(|error| error.to_string())?;
        Ok(Self { flight, impact, overlay, sources: Arc::new(sources) })
    }

    pub(in crate::bestiary_view) fn sources(&self) -> &Arc<PreviewSources> {
        &self.sources
    }
}

fn load_programs(repo: &Path, cast: &ProjectileCast) -> Result<(Program, Program), String> {
    let (cache, label, impact_sim) = match cast.source {
        ProjectileSource::Bolt { imp_cast: Some(_), .. } => return Ok((
            Program::load_gameplay_missile(repo, "bestiary-imp-fireball", "flight", cast.flight())?,
            Program::load_gameplay_missile(repo, "bestiary-imp-fireball", "impact", cast.impact())?,
        )),
        ProjectileSource::Bolt { .. } => ("bestiary-succubus", "Succubus Bolt", Sim::MissileImpact {
            range_frames: cast.impact().range_frames,
            offset: cast.impact().offset,
        }),
        ProjectileSource::Spirit { .. } => ("bestiary-knight-spirit", "MonBoneSpirit", Sim::native_missile(cast.impact())),
    };
    let load = |phase: &str, plan: &MissilePlan, sim| {
        // Size both the full source Range and the gameplay after-Range run-out.
        let frames = (f64::from(plan.range_s() + AFTER_RANGE_CAP_S) * HZ).ceil() as usize + 1;
        Program::load_with_capture_frames(repo, cache, label, phase, &plan.program, sim, frames)
    };
    let flight = load("flight", cast.flight(), Sim::native_missile(cast.flight()))?;
    let impact = load("impact", cast.impact(), impact_sim)?;
    Ok((flight, impact))
}

/// Imp Fireball flight on open ground. CollideType 6 tests missile barriers only, so neither the
/// host showcase wall's purpose (a burst at contact; ClientCol 0 gives none) nor a receiver unit
/// applies: the flight runs its source Range and AlwaysExplode dispatches the burst and hit cue.
/// The shared unit probe does not test the CollideType mask, so the receiver passed is inert.
pub(super) fn imp_trace(row: &d2r_game::missile_collision::MissileRow, origin: [f32; 3], aim: PreviewAim) -> Result<SkullFlight, String> {
    let inert = PreviewTarget { position_hd: [aim.target[0], origin[1], aim.target[1]], size: 1,
        alive: false, hostile: false, attackable: false };
    SkullFlight::open_receiver(row, origin, aim.target, inert)
}

/// Draw slots of the caster overlays count down from here; flights and impacts use `cycle * 2 + 1` and `+ 2`.
const OVERLAY_INSTANCE: u64 = u64::MAX;

/// One caster overlay instance with the gameplay caster policy (cast `caster_fx_at`):
/// native root word, native slot rule and axes, one effect ID per cast.
fn overlay_instance(program: &Program, plan: &CasterPlan, cycle: u64, born: f64) -> Result<Live, String> {
    use d2r_particles::pvm::{InstanceConfig, SeedPolicy, SlotRule, set::root_word_policy};
    let config = InstanceConfig {
        seed: SeedPolicy::Native { root_word: root_word_policy(&plan.program, cycle) },
        slot_rule: SlotRule::Native, effect_id: 1 + (cycle % 1_000_000) as i32, native_axes: true,
        ..Default::default()
    };
    let inst = d2r_render::map_particles::cast::new_instance(program.effect.program.clone(), config).map_err(|e| e.0)?;
    Ok(Live::from_source_instance(inst, born))
}

/// Ported player caster-overlay rule: owner at the caster root plus the entity offset, facing the cast
/// direction, effect.isRunning for the drawn cast clip, then born particles finish.
#[allow(clippy::too_many_arguments)]
fn tick_overlay(live: &mut Live, program: &Program, plan: &CasterPlan, clip_s: f32, elapsed: f64,
    origin: [f32; 3], forward: [f32; 3], camera: &M4) -> Result<(), String>
{
    let facing = d2r_render::map_particles::diablo::heading_quat(forward);
    live.tick(program, elapsed, origin, camera, |inst, age| {
        inst.set_owner_pose(plan.offset, facing);
        inst.set_effect_running(age < f64::from(clip_s));
    })
}

/// Retire after the stream drains, or at most [`AFTER_RANGE_CAP_S`] after the cast clip (cast cap).
fn overlay_retired(live: &Live, clip_s: f32, elapsed: f64) -> bool {
    let end = live.born + f64::from(clip_s);
    elapsed >= end && (live.unoccupied() || elapsed >= end + f64::from(AFTER_RANGE_CAP_S))
}

pub(in crate::bestiary_view) struct ProjectilePreview {
    pub(in crate::bestiary_view) repeat: super::super::cast_repeat::CastRepeat,
    trajectory: SkullPlayback,
    gpu: MapParticlesGpu,
    stream: ParticleStreamer,
    donor: Option<String>,
    start_cycle: Option<u64>,
    /// One caster overlay per cast cycle; an earlier one finishes on its own clock.
    overlays: Vec<(u64, Live)>,
    launch_cycle: Option<u64>,
    flights: Vec<MissileFlight>,
    impacts: Vec<MissileImpact>,
}

impl ProjectilePreview {
    pub(in crate::bestiary_view) fn new(cast: &ProjectileCast, res: &ProjectileResources, serial: u64,
        center: [f32; 2], target: [f32; 2], gpu: MapParticlesGpu) -> Result<Self, String>
    {
        let trajectory = SkullPlayback::new(serial, center, target, cast.row())?;
        let stream = ParticleStreamer::new(res.sources().catalogue().clone(), BTreeMap::new())
            .map_err(|error| error.to_string())?;
        Ok(Self { repeat: Default::default(), trajectory, gpu, stream, donor: None, start_cycle: None, overlays: Vec::new(), launch_cycle: None,
            flights: Vec::new(), impacts: Vec::new() })
    }

    pub(in crate::bestiary_view) fn stage(&mut self, cast: &ProjectileCast, res: &ProjectileResources,
        actor: &ActorSet, world: &M4, elapsed: f64, view: &PreviewFrame<'_>,
        mut sound: impl FnMut(SkullCue<'_>), mut start_sound: impl FnMut(&str, [f32; 3])) -> Result<ParticleGpuStats, String>
    {
        if !elapsed.is_finite() || elapsed < 0.0 {
            return Err("invalid projectile playback time".into());
        }
        let serial = self.trajectory.serial();
        let (cycle, cycle_start) = self.repeat.begin(elapsed, cast.duration);
        let launch_at = cycle_start + f64::from(cast.launch_s);
        let origin = [world[12], world[13], world[14]];
        let name = cast.name();
        let camera = &view.authored.view;
        self.stream.instances.clear();
        let mut draws = Vec::new();

        if self.start_cycle != Some(cycle) {
            self.start_cycle = Some(cycle);
            if let (ProjectileSource::Bolt { imp_cast: Some(imp), .. }, Some(program)) = (&cast.source, &res.overlay) {
                start_sound(&imp.sound, origin);
                println!("906 bestiary {name} cast start serial={serial} cycle={cycle} sound={} overlay={} program={}",
                    imp.sound, imp.overlay.overlay, imp.overlay.program);
                self.overlays.push((cycle, overlay_instance(program, &imp.overlay, cycle, cycle_start)?));
            }
            if let ProjectileSource::Spirit { source, .. } = &cast.source {
                start_sound(&source.start_sound, origin);
            }
        }
        if let (Some(program), ProjectileSource::Bolt { imp_cast: Some(imp), .. }) = (&res.overlay, &cast.source) {
            let [x, z] = PreviewAim::actor_forward(world)?;
            for (owner, live) in &mut self.overlays {
                tick_overlay(live, program, &imp.overlay, cast.duration, elapsed, origin, [x, 0.0, z], camera)?;
                if overlay_retired(live, cast.duration, elapsed) {
                    println!("906 bestiary {name} overlay retired serial={serial} cycle={owner} vm_frame={}", live.inst.frame);
                } else if let Some(count) = live.draw(program, OVERLAY_INSTANCE - *owner % 1_000_000, origin, &mut self.stream, &mut draws)? {
                    println!("906 bestiary {name} overlay draw serial={serial} cycle={owner} records={count} vm_frame={}", live.inst.frame);
                }
            }
            self.overlays.retain(|(_, live)| !overlay_retired(live, cast.duration, elapsed));
        }
        if elapsed >= launch_at && self.launch_cycle != Some(cycle) {
            self.launch_cycle = Some(cycle);
            let aim = PreviewAim::from_actor_world(world, super::super::DEFAULT_TARGET_HD)?.with_receiver(view.target)?;
            let path = match &cast.source {
                ProjectileSource::Bolt { row, imp_cast: Some(_), .. } => imp_trace(row, origin, aim)?,
                ProjectileSource::Bolt { row, .. } => SkullFlight::trace_aim(row, origin, aim)?,
                ProjectileSource::Spirit { source, release } => {
                    let spawn = release_at(&cast.clip, release, actor, world)?;
                    println!("906 bestiary {name} release serial={serial} cycle={cycle} joint={:?} at={:?}", release.bone, spawn.release);
                    // No TrackReleasePoint on this missile. Original release timing and
                    // socket are distinct from the missile's unit-relative VFX offset.
                    SkullFlight::trace_spirit(source, spawn.origin, aim)?
                }
            };
            let live = Live::new_native(&res.flight, launch_at, cycle)?;
            let flight = MissileFlight { live, path, cycle, contacted: false };
            let at = flight.position(cast.flight(), 0.0);
            println!("906 bestiary {name} launch serial={serial} cycle={cycle} missile={} at={at:?}", cast.row().id);
            if !cast.row().travel_sound.is_empty() && elapsed < flight.contact_time() {
                sound(SkullCue::Launch { cycle, name: &cast.row().travel_sound, at });
            }
            self.flights.push(flight);
        }
        for flight in &mut self.flights {
            let cycle = flight.cycle;
            let stopped = flight.live.inst.is_stopped();
            flight.tick(cast.flight(), &res.flight, elapsed, camera)?;
            if !stopped && flight.live.inst.is_stopped() {
                println!("906 bestiary {name} flight soft stop serial={serial} cycle={cycle} vm_frame={}", flight.live.inst.frame);
            }
            if !flight.retired(elapsed)
                && let Some(count) = flight.live.draw(&res.flight, cycle * 2 + 1, flight.path.start(), &mut self.stream, &mut draws)?
            {
                let at = flight.position(cast.flight(), elapsed - flight.live.born);
                println!("906 bestiary {name} flight draw serial={serial} cycle={cycle} records={count} vm_frame={} at={at:?}", flight.live.inst.frame);
            }
            if elapsed < flight.contact_time() {
                sound(SkullCue::Follow { cycle, at: flight.position(cast.flight(), elapsed - flight.live.born) });
            } else if !flight.contacted {
                flight.contacted = true;
                let burst = flight.path.hit.explosion.as_ref().filter(|child| child.name == cast.impact().missile);
                let offset = if burst.is_some() { cast.impact().offset } else { cast.flight().offset };
                let at = flight.path.tracked_position(offset, None, flight.path.contact.time_s());
                sound(SkullCue::Contact { cycle, hit_sound: flight.path.hit.hit_sound.as_deref(), at,
                    receiver_hit: flight.path.hits_receiver().then(|| flight.contact_time()) });
                if burst.is_some() {
                    let born = flight.contact_time();
                    let live = match cast.source {
                        ProjectileSource::Bolt { imp_cast: Some(_), .. } => Live::new_native(&res.impact, born, cycle)?,
                        ProjectileSource::Bolt { .. } => Live::new(&res.impact, born)?,
                        ProjectileSource::Spirit { .. } => Live::new_native(&res.impact, born, cycle)?,
                    };
                    let dir = flight.path.heading_at(flight.path.contact.time_s());
                    self.impacts.push(MissileImpact { live, at: flight.path.impact, dir, cycle });
                }
                println!("906 bestiary {name} contact serial={serial} cycle={cycle} tick={} reason={:?} at={at:?} burst={:?}",
                    flight.path.contact.tick, flight.path.contact.end, burst.map(|child| &child.name));
            }
        }
        self.flights.retain(|flight| !flight.retired(elapsed));
        for impact in &mut self.impacts {
            impact.tick(cast.impact(), &res.impact, elapsed, camera)?;
            if let Some(count) = impact.live.draw(&res.impact, impact.cycle * 2 + 2, impact.at, &mut self.stream, &mut draws)? {
                println!("906 bestiary {name} impact draw serial={serial} cycle={} records={count} vm_frame={} at={:?}",
                    impact.cycle, impact.live.inst.frame, impact.at);
            }
        }
        self.impacts.retain(|impact| !impact.retired(cast.impact(), elapsed));
        if self.launch_cycle == Some(cycle)
            && self.flights.iter().all(|f| f.contacted && f.finished(elapsed))
            && self.impacts.iter().all(|h| h.finished(cast.impact(), elapsed)) {
            self.repeat.finish(elapsed);
        }
        if self.gpu.lit() {
            let light = view.lighting.as_ref().ok_or("missing original projectile particle lighting")?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = (*light.images).clone();
                self.gpu.set_lit_images(a, b).map_err(|error| error.to_string())?;
                self.donor = Some(light.donor.into());
            }
            self.gpu.set_environment(view.queue, light.bank, light.lights).map_err(|error| error.to_string())?;
        }
        let stats = self.gpu.update(view.device, view.queue, &self.stream, &draws, camera, &view.authored.projection)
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
    use super::super::ID;

    fn visible(program: &Program, live: &Live) -> usize {
        program.effect.frames(&live.inst).unwrap().iter().filter(|frame| enabled(frame)).count()
    }

    #[test]
    #[ignore = "requires original installed Knight actors, flight and impact resources"]
    fn installed_knight_bone_spirit_flight_and_contact() {
        use d2r_render::map_particles::castapi::{bone_spirit::KNIGHT_BONE_SPIRIT, diabclip::OBJFX_SIDE};
        use super::super::{KNIGHTS, MONSTATS, cell, tsv_rows};
        use super::super::super::skull::PreviewTarget;

        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let found: Vec<_> = tsv_rows(&read(MONSTATS).unwrap()).into_iter().flat_map(|row| {
            (1..=8).filter_map(move |slot| (cell(&row, &format!("Skill{slot}")) == "MonBoneSpirit")
                .then(|| (cell(&row, "Id").to_owned(), slot)))
        }).collect();
        assert_eq!(found, KNIGHTS.map(|name| (name.to_owned(), 3)));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        let mut programs = None;
        for (sequence, monster) in KNIGHTS.into_iter().enumerate() {
            let hd = if monster == "doomknight2" { "doomknight2" } else { "doomknight3" };
            let actor = crate::bestiary_view::load_preview_actor(repo, hd, None, None, &wgpu::Limits::default()).unwrap();
            let cast = ProjectileCast::load(&read, monster, KNIGHT_BONE_SPIRIT as u16, &actor.entity_path, &actor.set).unwrap();
            let ProjectileSource::Spirit { source, release } = &cast.source else { panic!("expected original spirit route") };
            assert_eq!((cast.slot, cast.clip.as_str(), source.row.id, release.bone.as_str()), (3, "skill1", 329, "R_weapon_attach"));
            let world = Mat4::from_rotation_y(sequence as f32 * 0.7).to_cols_array();
            let spawn = release_at(&cast.clip, release, &actor.set, &world).unwrap();
            let hit_point = [14.0 * world[8], 0.0, 14.0 * world[10]];
            let target = PreviewTarget { position_hd: hit_point, size: 2, alive: true, attackable: true, hostile: true };
            let aim = PreviewAim::from_actor_world(&world, 30.0).unwrap().with_receiver(Some(target)).unwrap();
            let path = SkullFlight::trace_spirit(source, spawn.origin, aim).unwrap();
            assert!(path.hits_receiver(), "{monster}: {:?}", path.contact);
            assert_eq!(path.hit.client_hit_func, Some(13));
            assert_eq!(path.hit.explosion.as_ref().unwrap().name, "bonespiritexplode");
            assert_eq!(path.hit.hit_sound.as_deref(), Some("paladin_holybolt_impact_1"));
            assert_eq!(cast.flight().offset, [0.0, 4.5, 0.0]);
            let (flight_program, impact_program) = programs.get_or_insert_with(|| load_programs(repo, &cast).unwrap());
            let mut flight = MissileFlight { live: Live::new_native(flight_program, f64::from(cast.launch_s), sequence as u64).unwrap(),
                path, cycle: 0, contacted: false };
            let born = flight.contact_time();
            let mut impact = MissileImpact { live: Live::new_native(impact_program, born, sequence as u64).unwrap(),
                at: flight.path.impact, dir: flight.path.heading_at(flight.path.contact.time_s()), cycle: 0 };
            let end = flight.retire_at().max(impact.retire_at(cast.impact()));
            let view = Mat4::look_at_rh(Vec3::new(18.0, 24.0, -24.0), Vec3::ZERO, Vec3::Y).to_cols_array();
            let mut first_mesh = None;
            let mut animated = false;
            let mut child_visible = false;
            for frame in 0..=(end * HZ).ceil() as u64 {
                let time = (frame as f64 + 0.001) / HZ;
                if time >= f64::from(cast.launch_s) && !flight.retired(time) {
                    flight.tick(cast.flight(), flight_program, time, &view).unwrap();
                    let packets = flight_program.effect.frames(&flight.live.inst).unwrap();
                    if let Some(mesh) = packets.iter().filter(|p| enabled(p)).find_map(|p| p.side.get(OBJFX_SIDE)) {
                        let first = first_mesh.get_or_insert_with(|| mesh.clone());
                        animated |= *first != *mesh;
                    }
                }
                if time >= born && !impact.retired(cast.impact(), time) {
                    impact.tick(cast.impact(), impact_program, time, &view).unwrap();
                    child_visible |= visible(impact_program, &impact.live) > 0;
                }
            }
            assert!(animated && child_visible, "{monster}: original mesh and impact packets");
            assert!(flight.retired(end) && impact.retired(cast.impact(), end));
            println!("BE5 {monster} Bone Spirit launch={} posed_socket={:?} contact={:?} child=327", cast.launch_s, spawn.release, flight.path.contact);
        }
    }

    /// Packed draw packets of one overlay run, hashed per update, plus the visible-record peaks
    /// while the cast clip runs and after it.
    fn overlay_run(program: &Program, plan: &CasterPlan, clip_s: f32, cycle: u64, forward: [f32; 3]) -> (Vec<u64>, [usize; 2], f64) {
        use std::hash::{Hash, Hasher};
        let view = Mat4::look_at_rh(Vec3::new(18.0, 24.0, -24.0), Vec3::ZERO, Vec3::Y).to_cols_array();
        let mut live = overlay_instance(program, plan, cycle, 0.0).unwrap();
        let (mut hashes, mut peaks) = (Vec::new(), [0; 2]);
        let mut frame = 0u64;
        loop {
            let time = (frame as f64 + 0.001) / HZ;
            tick_overlay(&mut live, program, plan, clip_s, time, [0.0; 3], forward, &view).unwrap();
            if overlay_retired(&live, clip_s, time) {
                return (hashes, peaks, time);
            }
            let packets = program.effect.frames(&live.inst).unwrap();
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            for packet in packets.iter().filter(|p| enabled(p)) {
                packet.sample.hash(&mut hash);
            }
            hashes.push(hash.finish());
            let bucket = usize::from(time >= f64::from(clip_s));
            peaks[bucket] = peaks[bucket].max(visible(program, &live));
            frame += 1;
            assert!(time < f64::from(clip_s + AFTER_RANGE_CAP_S) + 1.0, "overlay never retired");
        }
    }

    #[test]
    #[ignore = "requires installed Imp actor, packed fire_cast_2, impfireball and impfireballexplode resources"]
    fn installed_imp_fireball_overlay_flight_and_hit() {
        use super::super::{IMP_FIREBALL, IMPS};
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        let actor = crate::bestiary_view::load_preview_actor(repo, "imp1", None, None, &wgpu::Limits::default()).unwrap();
        let cast = ProjectileCast::load(&read, IMPS[0], IMP_FIREBALL, &actor.entity_path, &actor.set).unwrap();
        let ProjectileSource::Bolt { imp_cast: Some(imp), .. } = &cast.source else { panic!("expected the Imp cast sources") };
        let res = ProjectileResources::load(repo, &cast).unwrap();
        let overlay = res.overlay.as_ref().unwrap();
        // The overlay pack is the gameplay caster pack: every program carries original draw records.
        assert!(!overlay.effect.configs.is_empty() && !res.flight.effect.configs.is_empty() && !res.impact.effect.configs.is_empty());
        assert_eq!(res.sources().catalogue().effects.len(), 3);

        let forward = [0.0, 0.0, 1.0];
        let (first, peaks, retired_at) = overlay_run(overlay, &imp.overlay, cast.duration, 0, forward);
        let (again, _, retired_again) = overlay_run(overlay, &imp.overlay, cast.duration, 0, forward);
        let (next, _, _) = overlay_run(overlay, &imp.overlay, cast.duration, 1, forward);
        assert!(peaks[0] > 0, "overlay draws during the cast clip: {peaks:?}");
        assert!(retired_at >= f64::from(cast.duration) && retired_at <= f64::from(cast.duration + AFTER_RANGE_CAP_S) + 1.0 / HZ);
        assert_eq!((first.clone(), retired_at), (again, retired_again), "same cycle = same packets");
        assert_ne!(first, next, "each cast draws its own native seed");
        // CPU fact, not a requirement: the installed fire_cast_2 visible packets do not depend on owner yaw.
        let turned = overlay_run(overlay, &imp.overlay, cast.duration, 0, [1.0, 0.0, 0.0]).0;
        let empty = *first.first().unwrap();
        let visible_updates = first.iter().filter(|hash| **hash != empty).count();
        println!("BE5 imp1 fire_cast_2 yaw-invariant visible packets={} visible updates={visible_updates}", first == turned);

        // Flight and child explosion on the native seed path, both retiring.
        let view = Mat4::look_at_rh(Vec3::new(18.0, 24.0, -24.0), Vec3::ZERO, Vec3::Y).to_cols_array();
        for (sequence, yaw) in [0.0f32, 2.4].into_iter().enumerate() {
            let world = Mat4::from_rotation_y(yaw).to_cols_array();
            let path = imp_trace(cast.row(), [0.0; 3], PreviewAim::from_actor_world(&world, 30.0).unwrap()).unwrap();
            let target = yaw;
            assert_eq!(path.hit.explosion.as_ref().unwrap().name, "impfireballexplode");
            let mut flight = MissileFlight { live: Live::new_native(&res.flight, f64::from(cast.launch_s), sequence as u64).unwrap(),
                path, cycle: 0, contacted: false };
            let born = flight.contact_time();
            let mut impact = MissileImpact { live: Live::new_native(&res.impact, born, sequence as u64).unwrap(),
                at: flight.path.impact, dir: flight.path.heading_at(flight.path.contact.time_s()), cycle: 0 };
            let end = flight.retire_at().max(impact.retire_at(cast.impact()));
            let mut peaks = [0; 2];
            for frame in 0..=(end * HZ).ceil() as u64 {
                let time = (frame as f64 + 0.001) / HZ;
                if time >= f64::from(cast.launch_s) && !flight.retired(time) {
                    flight.tick(cast.flight(), &res.flight, time, &view).unwrap();
                    peaks[0] = peaks[0].max(visible(&res.flight, &flight.live));
                }
                if time >= born && !impact.retired(cast.impact(), time) {
                    impact.tick(cast.impact(), &res.impact, time, &view).unwrap();
                    peaks[1] = peaks[1].max(visible(&res.impact, &impact.live));
                }
            }
            assert!(peaks[0] > 0 && peaks[1] > 0, "flight and impact records {peaks:?}");
            assert!(flight.retired(end) && impact.retired(cast.impact(), end));
            println!("BE5 imp1 Imp Fireball target={target:?} contact={:?} flight/impact peaks={peaks:?}", flight.path.contact);
        }
        println!("BE5 imp1 Imp Fireball overlay {} peaks [clip, tail]={peaks:?} retired={retired_at:.4} clip={:.4} updates={}",
            imp.overlay.program, cast.duration, first.len());
    }

    #[test]
    #[ignore = "requires original installed SuccubusBolt flight and teeth impact render packets"]
    fn installed_succubus_render_packets() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        let mut programs = None;
        for (sequence, (hd, target)) in [("succubus1", [0.0, 30.0]), ("succubuswitch1", [-18.0, 24.0])].into_iter().enumerate() {
            let actor = crate::bestiary_view::load_preview_actor(repo, hd, None, None, &wgpu::Limits::default()).unwrap();
            let cast = ProjectileCast::load(&read, hd, ID, &actor.entity_path, &actor.set).unwrap();
            let (flight_program, impact_program) = programs.get_or_insert_with(|| load_programs(repo, &cast).unwrap());
            let trajectory = SkullPlayback::new(1, [0.0; 2], target, cast.row()).unwrap();
            let path = trajectory.trace(cast.row(), [0.0; 3]).unwrap();
            let mut flight = MissileFlight {
                live: Live::new_native(flight_program, 0.0, sequence as u64).unwrap(),
                path, cycle: 0, contacted: false,
            };
            let mut impact = MissileImpact { live: Live::new(impact_program, flight.contact_time()).unwrap(),
                at: flight.path.impact, dir: flight.path.heading(), cycle: 0 };
            let end = impact.retire_at(cast.impact()).max(flight.retire_at());
            let mut peaks = [0; 3];
            for frame in 0..=(end * HZ).ceil() as u64 {
                let time = (frame as f64 + 0.001) / HZ;
                let angle = (frame % 8) as f32 * std::f32::consts::FRAC_PI_4;
                let eye = Vec3::new(30.0 * angle.sin(), 14.0 + (frame % 3) as f32 * 9.0, 30.0 * angle.cos());
                let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y).to_cols_array();
                if !flight.retired(time) {
                    flight.tick(cast.flight(), flight_program, time, &view).unwrap();
                    let bucket = usize::from(flight.live.inst.is_stopped());
                    peaks[bucket] = peaks[bucket].max(visible(flight_program, &flight.live));
                }
                if time >= flight.contact_time() && !impact.retired(cast.impact(), time) {
                    impact.tick(cast.impact(), impact_program, time, &view).unwrap();
                    peaks[2] = peaks[2].max(visible(impact_program, &impact.live));
                }
            }
            assert!(peaks[0] > 0 && peaks[2] > 0, "{hd} original records {peaks:?}");
            assert!(flight.live.inst.is_stopped() && impact.live.inst.is_stopped());
            assert!(flight.retired(end) && impact.retired(cast.impact(), end));
            println!("BE5 {hd} rendered record peaks [flight, soft tail, impact]={peaks:?} capacities [{}, {}] contact tick={}",
                flight_program.effect.configs.len(), impact_program.effect.configs.len(), flight.path.contact.tick);
        }
    }
}
