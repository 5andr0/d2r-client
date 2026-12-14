//! Original mounted flash and caster-centred Frost Nova ring for one selection.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use glam::Vec3;
use d2r_particles::pvm::set::root_word_policy;
use d2r_render::map_particles::{Catalogue, ParticleDraw, M4, ParticleStreamer, mat};
use d2r_render::map_particles::cast::AFTER_RANGE_CAP_S;
use d2r_render::map_particles::diablo::{RING_X, heading_quat};
use d2r_render::map_particles::particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources};


use super::FrostNovaCast;
use super::super::effect_preview::{HZ, Live, Program, Sim, captured_extent, ring_pose};
use super::super::skull::fx::PreviewFrame;

pub(in crate::bestiary_view) struct FrostNovaResources {
    flash: Program,
    ring: Program,
    sources: Arc<PreviewSources>,
    ring_extent: [f32; 3],
    flash_extent: [f32; 3],
}

impl FrostNovaResources {
    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &FrostNovaCast) -> Result<Self, String> {
        let load = |phase, key, sim, duration: f32| {
            let frames = (f64::from(duration + AFTER_RANGE_CAP_S) * HZ).ceil() as usize + 1;
            Program::load_with_capture_frames(repo, "bestiary-frost-nova", "Frost Nova", phase, key, sim, frames)
        };
        let flash = load("flash", &cast.flash.program, Sim::NativeFlash {
            active_s: cast.flash_life_s,
            root_word: root_word_policy(&cast.flash.program, 0),
        }, cast.flash_life_s)?;
        let ring = load("ring", &cast.ring.program, Sim::NativeRing {
            range_frames: cast.ring.range_frames,
            offset: cast.ring.offset,
            distances: cast.distances.clone().into(),
            root_word: root_word_policy(&cast.ring.program, 0),
        }, cast.ring.range_s())?;
        let effects = [&flash, &ring].into_iter()
            .map(|program| (program.effect.effect.key.clone(), program.effect.effect.clone()))
            .collect();
        let sources = PreviewSources::prepare(repo, Arc::new(Catalogue { effects }))
            .map_err(|error| error.to_string())?;
        let ring_extent = captured_extent(&ring)?;
        let flash_extent = captured_extent(&flash)?;
        Ok(Self { flash, ring, sources: Arc::new(sources), ring_extent, flash_extent })
    }

    pub(in crate::bestiary_view) fn sources(&self) -> &Arc<PreviewSources> {
        &self.sources
    }

    /// Horizontal radius and minimum/maximum Y from the original cast origin.
    pub(in crate::bestiary_view) fn ring_extent(&self) -> [f32; 3] { self.ring_extent }

    /// Horizontal radius and minimum/maximum Y in original socket-local space.
    pub(in crate::bestiary_view) fn flash_extent(&self) -> [f32; 3] { self.flash_extent }
}

struct Ring {
    cycle: u64,
    born: f64,
    at: [f32; 3],
    rays: Vec<([f32; 3], Live)>,
    stopped: bool,
}

const RAYS: u64 = RING_X.len() as u64;
const DRAW_STRIDE: u64 = RAYS + 1;

struct Playback {
    pub(in crate::bestiary_view) repeat: super::super::cast_repeat::CastRepeat,
    serial: u64,
    cycle: Option<u64>,
    flashed: bool,
    launched: bool,
    flashes: Vec<(u64, Live)>,
    rings: Vec<Ring>,
    stream: ParticleStreamer,
}

impl Playback {
    fn new(res: &FrostNovaResources, serial: u64) -> Result<Self, String> {
        let stream = ParticleStreamer::new(res.sources.catalogue().clone(), BTreeMap::new())
            .map_err(|error| error.to_string())?;
        Ok(Self { repeat: Default::default(), serial, cycle: None, flashed: false, launched: false,
            flashes: Vec::new(), rings: Vec::new(), stream })
    }

    fn advance(&mut self, cast: &FrostNovaCast, res: &FrostNovaResources, world: &M4, bones: &[M4],
        heading: [f32; 2], elapsed: f64, view: &M4,
        mut one_shot: impl FnMut(&str, [f32; 3])) -> Result<Vec<ParticleDraw>, String>
    {
        if !elapsed.is_finite() || elapsed < 0.0 {
            return Err("invalid Frost Nova playback time".into());
        }
        let serial = self.serial;
        let (cycle, start) = self.repeat.begin(elapsed, cast.duration);
        let origin = [world[12], world[13], world[14]];
        if self.cycle != Some(cycle) {
            self.cycle = Some(cycle);
            self.flashed = false;
            self.launched = false;
            one_shot(&cast.start_sound, origin);
        }

        let flash_time = start + f64::from(cast.flash.time);
        if !self.flashed && elapsed >= flash_time {
            self.flashes.push((cycle, Live::new_native(&res.flash, flash_time, cycle)?));
            self.flashed = true;
        }
        let launch = start + f64::from(cast.launch_s);
        if !self.launched && elapsed >= launch {
            let rays = cast.directions().enumerate().map(|(index, dir)| {
                Ok((dir, Live::new_native(&res.ring, launch, cycle * RAYS + index as u64)?))
            }).collect::<Result<Vec<_>, String>>()?;
            println!("906 bestiary FrostNova ring launch serial={serial} cycle={cycle} missile={} rays={} at={origin:?}", cast.row.id, rays.len());
            self.rings.push(Ring { cycle, born: launch, at: origin, rays, stopped: false });
            self.launched = true;
            one_shot(&cast.row.travel_sound, origin);
        }

        let mut draws = Vec::new();
        self.stream.instances.clear();
        let flash_life = f64::from(cast.flash_life_s);
        self.flashes.retain(|(_, flash)| elapsed < flash.born + flash_life + f64::from(AFTER_RANGE_CAP_S));
        if !self.flashes.is_empty() {
            let bone = bones.get(cast.flash_joint).ok_or("Frost Nova flash joint has no current pose")?;
            let socket = mat(bone, world);
            let anchor = [socket[12], socket[13], socket[14]];
            let heading = heading_quat([heading[0], 0.0, heading[1]]);
            for (cycle, flash) in &mut self.flashes {
                flash.tick(&res.flash, elapsed, anchor, view, |inst, age| {
                    inst.set_owner_pose([0.0; 3], heading);
                    inst.set_effect_running(age < flash_life);
                })?;
                let stopped = elapsed >= flash.born + flash_life;
                if !(stopped && (cast.flash.hard_kill || flash.unoccupied()))
                    && let Some(records) = flash.draw(&res.flash, *cycle * DRAW_STRIDE + DRAW_STRIDE, anchor, &mut self.stream, &mut draws)?
                {
                    println!("906 bestiary FrostNova flash serial={serial} cycle={cycle} joint={} at={anchor:?} records={records}", cast.flash.bone);
                }
            }
            self.flashes.retain(|(_, flash)| elapsed < flash.born + flash_life || !(cast.flash.hard_kill || flash.unoccupied()));
        }

        let ring_life = f64::from(cast.row.range) / 25.0;
        for ring in &mut self.rings {
            let cycle = ring.cycle;
            let mut first_draws = 0;
            for (index, (dir, live)) in ring.rays.iter_mut().enumerate() {
                if live.inst.stopped_and_drained() { continue; }
                live.tick(&res.ring, elapsed, ring.at, view, |inst, age| {
                    ring_pose(inst, &cast.distances, cast.ring.offset, *dir, age);
                })?;
                let id = cycle * DRAW_STRIDE + index as u64 + 1;
                if live.draw(&res.ring, id, ring.at, &mut self.stream, &mut draws)?.is_some() {
                    first_draws += 1;
                }
            }
            if first_draws != 0 {
                println!("906 bestiary FrostNova ring draw serial={serial} cycle={cycle} new_rays={first_draws}");
            }
            if !ring.stopped && ring.rays.iter().all(|(_, live)| live.inst.is_stopped()) {
                ring.stopped = true;
                println!("906 bestiary FrostNova ring soft stop serial={serial} cycle={cycle} tick={} radius_hd={}",
                    cast.row.range, cast.distances.last().copied().unwrap_or_default());
            }
        }
        self.rings.retain(|ring| elapsed < ring.born + ring_life || ring.rays.iter().any(|(_, live)| !live.inst.stopped_and_drained()));
        if self.launched && self.rings.is_empty() {
            self.repeat.finish(elapsed);
        }
        Ok(draws)
    }
}

pub(in crate::bestiary_view) struct FrostNovaPreview {
    playback: Playback,
    gpu: MapParticlesGpu,
    donor: Option<String>,
}

impl FrostNovaPreview {
    pub(in crate::bestiary_view) fn repeat(&self) -> super::super::cast_repeat::CastRepeat { self.playback.repeat }

    pub(in crate::bestiary_view) fn new(res: &FrostNovaResources, serial: u64, gpu: MapParticlesGpu) -> Result<Self, String> {
        Ok(Self { playback: Playback::new(res, serial)?, gpu, donor: None })
    }

    pub(in crate::bestiary_view) fn stage(&mut self, cast: &FrostNovaCast, res: &FrostNovaResources, world: &M4,
        bones: &[M4], heading: [f32; 2], elapsed: f64, view: &PreviewFrame<'_>,
        one_shot: impl FnMut(&str, [f32; 3])) -> Result<ParticleGpuStats, String>
    {
        let draws = self.playback.advance(cast, res, world, bones, heading, elapsed, &view.authored.view, one_shot)?;
        if self.gpu.lit() {
            let light = view.lighting.as_ref().ok_or("missing original Frost Nova particle lighting")?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = (*light.images).clone();
                self.gpu.set_lit_images(a, b).map_err(|error| error.to_string())?;
                self.donor = Some(light.donor.into());
            }
            self.gpu.set_environment(view.queue, light.bank, light.lights).map_err(|error| error.to_string())?;
        }
        let stats = self.gpu.update(view.device, view.queue, &self.playback.stream, &draws, &view.authored.view,
            &view.authored.projection).map_err(|error| error.to_string())?;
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
    use std::collections::BTreeSet;

    use glam::{Mat4, Vec3};

    use super::*;

    #[test]
    #[ignore = "requires the original installed Frost Nova renderer records and actor rigs"]
    fn installed_frost_nova_render_packets_and_loops() {
        let game = d2r_assets::gamefiles::require();
        let read = |path: &str| game.read(path).map_err(|error| format!("{path}: {error}"));
        let repo = std::env::var_os("D2R_ROOT").unwrap();
        let repo = Path::new(&repo);
        for (serial, monster, hd, mount) in [(1, "summoner", "summoner", "staff_M_JNT"),
            (2, "izual", "izual", "L_weapon_attach"), (3, "uberizual", "izual", "L_weapon_attach")]
        {
            let actor = crate::bestiary_view::load_preview_actor(repo, hd, None, None, &wgpu::Limits::default()).unwrap();
            let cast = FrostNovaCast::load(&read, monster, &actor.entity_path, &actor.set).unwrap();
            assert_eq!(cast.flash.bone, mount);
            let res = FrostNovaResources::load(repo, &cast).unwrap();
            let mut playback = Playback::new(&res, serial).unwrap();
            let mut first_world = actor.world0;
            first_world[12] += 7.0;
            first_world[14] += 11.0;
            let captured_anchor = [first_world[12], first_world[13], first_world[14]];
            let mut seen = BTreeSet::new();
            let mut cues = Vec::new();
            let mut peak = 0;
            let mut stopped = BTreeSet::new();
            let mut flash_anchor = None;
            for frame in 0..(30. * HZ) as u64 {
                let elapsed = frame as f64 / HZ;
                if playback.repeat.sample(elapsed, cast.duration).0 >= 2 { break; }
                let pose = actor.set.pose_matrices("cast", playback.repeat.pose(elapsed, cast.duration, cast.duration)).unwrap();
                let mut world = first_world;
                if elapsed >= f64::from(cast.launch_s) + 0.08 && playback.cycle == Some(0) && !playback.rings.is_empty() {
                    world[12] += 3.0; // Existing ring keeps its release origin as the socket moves.
                }
                let angle = (frame % 5) as f32 * std::f32::consts::FRAC_PI_4;
                let eye = Vec3::new(24.0 * angle.sin() + 7.0, 16.0 + (frame % 3) as f32, 24.0 * angle.cos() + 11.0);
                let view = Mat4::look_at_rh(eye, Vec3::new(7.0, 0.0, 11.0), Vec3::Y).to_cols_array();
                let draws = playback.advance(&cast, &res, &world, &pose.world, [0.0, 1.0], elapsed, &view,
                    |name, at| cues.push((name.to_owned(), at))).unwrap();
                if let Some(flash) = playback.stream.instances.get(&DRAW_STRIDE) {
                    let expected = mat(&pose.world[cast.flash_joint], &world);
                    assert_eq!(&flash.world[12..15], &expected[12..15]);
                    flash_anchor = Some(expected);
                }
                for ring in &playback.rings {
                    assert_eq!(ring.at, captured_anchor);
                    assert_eq!(ring.rays.len(), RAYS as usize);
                    if ring.stopped { stopped.insert(ring.cycle); }
                }
                peak = peak.max(draws.len());
                seen.extend(draws.into_iter().map(|draw| draw.instance));
            }
            assert!(flash_anchor.is_some());
            assert_eq!(seen, (1..=2 * DRAW_STRIDE).collect());
            assert_eq!(stopped, BTreeSet::from([0, 1]));
            assert_eq!(cues.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
                ["sorceress_cast_cold", "sorceress_frostnova", "sorceress_cast_cold", "sorceress_frostnova"]);
            assert!(cues.iter().all(|(_, at)| *at == captured_anchor));
            let fresh = Playback::new(&res, serial + 100).unwrap();
            assert!(fresh.flashes.is_empty() && fresh.rings.is_empty() && fresh.stream.instances.is_empty());
            if monster == "summoner" {
                for rate in [24.0, 30.0, 60.0, 120.0] {
                    let mut timing = Playback::new(&res, serial).unwrap();
                    let eye = Vec3::new(10.0, 20.0, -26.0);
                    let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y).to_cols_array();
                    let mut first_release = [None; 2];
                    let mut first_packet = [None; 2];
                    let mut starts = [0.; 2];
                    for n in 0..(30. * rate) as u64 {
                        let t = n as f64 / rate;
                        let (cycle, start) = timing.repeat.sample(t, cast.duration);
                        if cycle >= 2 { break; }
                        let cycle = cycle as usize;
                        starts[cycle] = start;
                        let pose = actor.set.pose_matrices("cast", timing.repeat.pose(t, cast.duration, cast.duration)).unwrap();
                        let draws = timing.advance(&cast, &res, &actor.world0, &pose.world, [0.0, 1.0], t, &view,
                            |name, _| if name == cast.row.travel_sound {
                                assert!(first_release[cycle].replace(t).is_none());
                            }).unwrap();
                        if draws.iter().any(|draw| (draw.instance - 1) / DRAW_STRIDE == cycle as u64 && draw.instance % DRAW_STRIDE != 0) {
                            first_packet[cycle].get_or_insert(t);
                        }
                    }
                    for cycle in 0..2 {
                        let scheduled = starts[cycle] + f64::from(cast.launch_s);
                        let release = first_release[cycle].unwrap();
                        let packet = first_packet[cycle].unwrap();
                        assert!(release >= scheduled && release - scheduled < 1.0 / rate + 1e-6);
                        assert!(packet >= release && packet - scheduled < 0.1);
                        println!("BE5 Summoner Frost Nova {rate}Hz cycle={cycle} scheduled={scheduled:.6} sampled={release:.6} first_packet={packet:.6}");
                    }
                }
            }
            println!("BE5 {monster} native-seeded Frost Nova flash slots={} ring slots/ray={} combined packet peak={peak} distinct rays/cycle={RAYS}",
                res.flash.effect.configs.len(), res.ring.effect.configs.len());
            println!("BE5 {monster} source ring extent (radius, min Y, max Y) {:?}; flash socket extent {:?}", res.ring_extent(), res.flash_extent());
        }
    }
}
