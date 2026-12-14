//! Andariel's two installed stationary monster skills, including Lilith's shared rig.
use super::effect_preview::{Live, MissileFlight, Program, Sim};
use super::skull::{
    PreviewTarget, SkullFlight,
    fx::{PreviewFrame, SkullCue},
};
use super::{MONSEQ_TXT, MONSTATS, Read, SKILLS_TXT, cell, find, installed_state_machine, json_of, tsv_rows};
use d2r_game::{
    missile_collision::{MissileRow, cell_of, q16_to_world, world_to_q16},
    skills::Tsv,
};
use d2r_render::{
    andariel::{
        ANDARIEL_ENTITY, BOLT, SPRAY_SEQ, SPRAY, event_schedule, mode_clips, sequence,
    },
    map_actor::ActorSet,
    map_monster_missile::{plan_key, spray_offset},
    map_particles::{
        Catalogue, M4, ParticleStreamer,
        cast::{Creation, MISSILES_JSON, MISSILES_TXT, MissilePlan, missile_unit_plan},
        castapi::{
            diabskills::{ANIMDATA, read_animdata},
            monfx::ClipEvent,
        },
        particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources},
        mat,
    },
};
use std::{collections::BTreeMap, path::Path, sync::Arc};

pub(in crate::bestiary_view) fn slot(monster: &str, id: u16) -> Option<u8> {
    match (monster, id) {
        ("andariel" | "uberandariel", 164) => Some(1),
        ("andariel" | "uberandariel", 201) => Some(2),
        _ => None,
    }
}

pub(in crate::bestiary_view) struct Cast {
    pub clip: String,
    pub name: &'static str,
    duration: f32,
    launches: Vec<(u32, f32)>,
    row: MissileRow,
    flight: MissilePlan,
    flash: Option<(ClipEvent, usize, f32)>,
}

impl Cast {
    pub(in crate::bestiary_view) fn load(
        read: Read<'_>,
        monster: &str,
        id: u16,
        selected: u8,
        entity: &str,
        actor: &ActorSet,
    ) -> Result<Self, String> {
        if slot(monster, id) != Some(selected) || entity != ANDARIEL_ENTITY {
            return Err(format!("invalid {monster} Andariel slot or rig"));
        }
        let spray = id == 164;
        let (name, mode, clip_mode, cof) = if spray {
            (SPRAY, SPRAY_SEQ, "skill 164", "ANSCHTH")
        } else {
            (BOLT, "A1", "A1", "ANA1HTH")
        };
        let monsters = tsv_rows(&read(MONSTATS)?);
        let owner = find(&monsters, "Id", monster).ok_or("missing Andariel monster row")?;
        if cell(owner, &format!("Skill{selected}")) != name || cell(owner, &format!("Sk{selected}mode")) != mode {
            return Err(format!("{monster}: installed {name} slot differs"));
        }
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let skill = find(&skills, "skill", name).ok_or("missing Andariel skill row")?;
        let missile = cell(skill, if spray { "cltmissilea" } else { "cltmissile" });
        if cell(skill, "*Id") != id.to_string()
            || missile.is_empty()
            || missile != cell(skill, if spray { "srvmissilea" } else { "srvmissile" })
            || (cell(skill, "srvdofunc"), cell(skill, "cltdofunc")) != if spray { ("88", "48") } else { ("", "") }
        {
            return Err(format!("{name}: unsupported installed missile dispatch"));
        }
        let bytes = read(MISSILES_TXT)?;
        let row = MissileRow::find(&Tsv::parse(&bytes), missile).ok_or("missing Andariel missile")?;
        let missile_rows = tsv_rows(&bytes);
        let original = find(&missile_rows, "Missile", missile).ok_or("missing missile render source")?;
        let flight = missile_unit_plan(
            read,
            &json_of(read, MISSILES_JSON)?,
            original,
            plan_key(row.id),
            name,
            Creation::Single,
            0,
        )?;
        let states = json_of(read, &installed_state_machine(read, entity)?)?;
        let clip = mode_clips(&states)
            .into_iter()
            .find(|(mode, _, _)| mode == clip_mode)
            .ok_or_else(|| format!("{name}: missing Andariel state {clip_mode}"))?
            .2;
        let duration = actor.duration(&clip).map_err(|e| e.to_string())?;
        let anim = read_animdata(&read(ANIMDATA)?, cof)?;
        let (launches, flash) = if spray {
            let bytes = read(MONSEQ_TXT)?;
            let seq = sequence(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?, mode)
                .ok_or("missing Andariel spray sequence")?;
            let launches =
                event_schedule(&seq, anim.frames as u32, duration).ok_or("incompatible spray sequence clock")?;
            let timelines = json_of(read, "data/hd/character/enemy/andariel/animation/combined.timelines")?;
            (launches, Some(super::shaman::cast_flash(&timelines, &clip, actor)?))
        } else {
            let [(frame, _)] = anim.events.as_slice() else {
                return Err("ambiguous Andariel attack action".into());
            };
            (
                vec![(*frame as u32, duration * *frame as f32 / anim.frames as f32)],
                None,
            )
        };
        if launches.is_empty() { return Err("Andariel skill has no release frames".into()); }
        Ok(Self {
            clip,
            name,
            duration,
            launches,
            row,
            flight,
            flash,
        })
    }

    fn path(&self, frame: u32, world: &M4, receiver: PreviewTarget) -> Result<SkullFlight, String> {
        let origin = [world[12], world[13], world[14]];
        let [x, _, z] = receiver.position_hd;
        let aim = if self.name == SPRAY {
            let offset = spray_offset(
                cell_of(world_to_q16(origin[0], origin[2])),
                cell_of(world_to_q16(x, z)),
                frame as i32,
            );
            let [dx, dz] = q16_to_world(offset.map(|v| v << 16));
            [origin[0] + dx, origin[2] + dz]
        } else {
            [x, z]
        };
        // Gameplay monster_missile places the missile at the unit with the
        // entity's authored offset. The spray timeline names a joint absent from this rig.
        SkullFlight::open_receiver(&self.row, origin, aim, receiver)
    }
}

pub(in crate::bestiary_view) struct Resources {
    flight: Program,
    flash: Option<Program>,
    pub sources: Arc<PreviewSources>,
}
impl Resources {
    pub(in crate::bestiary_view) fn load(repo: &Path, cast: &Cast) -> Result<Self, String> {
        use d2r_particles::pvm::set::root_word_policy;
        let flight = Program::load_in(
            repo,
            "bestiary-andariel",
            cast.name,
            "flight",
            &cast.flight.program,
            if cast.name == BOLT {
                Sim::source_view_missile(&cast.flight)
            } else {
                Sim::native_missile(&cast.flight)
            },
        )?;
        let flash = cast
            .flash
            .as_ref()
            .map(|(event, _, life)| {
                Program::load_in(
                    repo,
                    "bestiary-andariel",
                    cast.name,
                    "cast",
                    &event.program,
                    Sim::AndarielFlash {
                        active_s: *life,
                        root_word: root_word_policy(&event.program, 0),
                    },
                )
            })
            .transpose()?;
        let effects = std::iter::once(&flight)
            .chain(flash.iter())
            .map(|p| (p.effect.effect.key.clone(), p.effect.effect.clone()))
            .collect();
        let sources =
            PreviewSources::prepare(repo, Arc::new(Catalogue { effects })).map_err(|e| e.to_string())?;
        Ok(Self {
            flight,
            flash,
            sources: Arc::new(sources),
        })
    }
}

struct Playback {
    repeat: super::cast_repeat::CastRepeat,
    stream: ParticleStreamer,
    previous: Option<f64>,
    flights: Vec<MissileFlight>,
    flashes: Vec<(Live, u64)>,
}
impl Playback {
    fn new(res: &Resources) -> Result<Self, String> {
        let stream = ParticleStreamer::new(res.sources.catalogue().clone(), BTreeMap::new()).map_err(|e| e.to_string())?;
        Ok(Self {
            stream,
            previous: None,
            repeat: Default::default(),
            flights: Vec::new(),
            flashes: Vec::new(),
        })
    }
    fn advance(
        &mut self,
        cast: &Cast,
        res: &Resources,
        actor: &ActorSet,
        world: &M4,
        elapsed: f64,
        target: PreviewTarget,
        camera: &M4,
        mut cue: impl FnMut(SkullCue<'_>),
    ) -> Result<Vec<d2r_render::map_particles::ParticleDraw>, String> {
        if !elapsed.is_finite() || elapsed < 0. || self.previous.is_some_and(|p| p > elapsed) {
            return Err("invalid Andariel clock".into());
        }
        let prev = self.previous.unwrap_or(-1.);
        let (cycle, start) = self.repeat.begin(elapsed, cast.duration);
        self.stream.instances.clear();
        let mut draws = Vec::new();
        {
            if let (Some((flash, _, _)), Some(program)) = (&cast.flash, &res.flash) {
                let born = start + f64::from(flash.time);
                if prev < born && born <= elapsed {
                    self.flashes.push((Live::new_native(program, born, cycle)?, cycle));
                }
            }
            for (index, &(frame, time)) in cast.launches.iter().enumerate() {
                let born = start + f64::from(time);
                if born <= prev || born > elapsed {
                    continue;
                }
                let token = cycle * cast.launches.len() as u64 + index as u64;
                let path = cast.path(frame, world, target)?;
                let live = Live::new_native(&res.flight, born, token)?;
                let flight = MissileFlight {
                    live,
                    path,
                    cycle: token,
                    contacted: false,
                };
                if elapsed < flight.contact_time() && !cast.row.travel_sound.is_empty() {
                    cue(SkullCue::Launch {
                        cycle: token,
                        name: &cast.row.travel_sound,
                        at: flight.position(&cast.flight, 0.),
                    });
                }
                self.flights.push(flight);
            }
        }
        self.previous = Some(elapsed);
        let mut hits = Vec::new();
        for flight in &mut self.flights {
            let contact = flight.contact_time();
            flight.tick(&cast.flight, &res.flight, elapsed, camera)?;
            if !flight.retired(elapsed) {
                flight.live.draw(
                    &res.flight,
                    2 * flight.cycle + 1,
                    flight.path.start(),
                    &mut self.stream,
                    &mut draws,
                )?;
            }
            let at = flight.position(&cast.flight, elapsed - flight.live.born);
            if elapsed < contact {
                cue(SkullCue::Follow {
                    cycle: flight.cycle,
                    at,
                });
            } else if !flight.contacted {
                flight.contacted = true;
                hits.push((contact, flight.cycle, at, flight.path.hits_receiver()));
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (time, cycle, at, hit) in hits {
            cue(SkullCue::Contact {
                cycle,
                hit_sound: None,
                at,
                receiver_hit: hit.then_some(time),
            });
        }
        self.flights.retain(|f| !f.retired(elapsed));
        if let (Some((event, joint, life)), Some(program)) = (&cast.flash, &res.flash) {
            let anchor = [world[12], world[13], world[14]];
            for (live, cycle) in &mut self.flashes {
                let mut error = None;
                live.tick(
                    program,
                    elapsed.min(
                        live.born
                            + f64::from(*life)
                            + f64::from(d2r_render::map_particles::cast::AFTER_RANGE_CAP_S),
                    ),
                    anchor,
                    camera,
                    |inst, age| {
                        let time = (event.time + age as f32).min(cast.duration - 0.0001);
                        match actor.pose_matrices(&cast.clip, time) {
                            Ok(pose) => {
                                let socket = mat(&pose.world[*joint], world);
                                let (_, rotation, translation) =
                                    glam::Mat4::from_cols_array(&socket).to_scale_rotation_translation();
                                inst.set_owner_pose(
                                    std::array::from_fn(|i| translation[i] - anchor[i]),
                                    rotation.to_array(),
                                );
                            }
                            Err(e) => error = Some(e.to_string()),
                        }
                        if age >= f64::from(*life) && !inst.is_stopped() {
                            inst.stop_effect();
                        }
                    },
                )?;
                if let Some(e) = error {
                    return Err(e);
                }
                live.draw(program, 2 * (*cycle + 1), anchor, &mut self.stream, &mut draws)?;
            }
            self.flashes.retain(|(l, _)| {
                elapsed < l.born + f64::from(*life)
                    || (!event.hard_kill
                        && !l.unoccupied()
                        && elapsed
                            < l.born
                                + f64::from(*life)
                                + f64::from(d2r_render::map_particles::cast::AFTER_RANGE_CAP_S))
            });
        }
        if cast.launches.iter().all(|(_, launch)| elapsed >= start + f64::from(*launch)) && self.flights.iter().all(|f| f.contacted && f.finished(elapsed)) {
            self.repeat.finish(elapsed);
        }
        Ok(draws)
    }
}

pub(in crate::bestiary_view) struct Preview {
    gpu: MapParticlesGpu,
    playback: Playback,
    lights: d2r_render::map_lights::MapLightSources,
    donor: Option<String>,
}
impl Preview {
    pub(in crate::bestiary_view) fn repeat(&self) -> super::cast_repeat::CastRepeat { self.playback.repeat }

    pub(in crate::bestiary_view) fn new(res: &Resources, gpu: MapParticlesGpu) -> Result<Self, String> {
        Ok(Self {
            gpu,
            playback: Playback::new(res)?,
            lights: Default::default(),
            donor: None,
        })
    }
    pub(in crate::bestiary_view) fn stage(
        &mut self,
        cast: &Cast,
        res: &Resources,
        actor: &ActorSet,
        world: &M4,
        elapsed: f64,
        view: &PreviewFrame<'_>,
        cue: impl FnMut(SkullCue<'_>),
    ) -> Result<ParticleGpuStats, String> {
        let camera = &view.authored.view;
        let draws = self.playback.advance(
            cast,
            res,
            actor,
            world,
            elapsed,
            view.cast_target(),
            camera,
            cue,
        )?;
        if d2r_render::map_particle_lights::cast_lights_enabled() {
            use d2r_render::map_particles::translate;
            let flight_effect = res.flight.effect.as_ref();
            let flights = self.playback.flights.iter().map(|f| {
                (
                    flight_effect.effect.key.as_str(),
                    flight_effect,
                    &f.live.inst,
                    translate(f.path.start()),
                )
            });
            let flashes = self.playback.flashes.iter().filter_map(|(f, _)| {
                let effect = res.flash.as_ref()?.effect.as_ref();
                Some((
                    effect.effect.key.as_str(),
                    effect,
                    &f.inst,
                    translate([world[12], world[13], world[14]]),
                ))
            });
            d2r_render::map_particle_lights::cast_lights(
                flights.chain(flashes),
                &mut self.lights,
                (elapsed * 60.) as u64,
            );
        } else {
            self.lights.points.clear();
        }
        if self.gpu.lit() {
            let light = view.lighting.as_ref().ok_or("Andariel particle lighting absent")?;
            if self.donor.as_deref() != Some(light.donor) {
                let [a, b] = (*light.images).clone();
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
                camera,
                &view.authored.projection,
            )
            .map_err(|e| e.to_string())?;
        drop(self.gpu.take_released());
        Ok(stats)
    }
    pub(in crate::bestiary_view) fn world_lights(&self) -> &[d2r_render::map_lights::WorldPointLight] {
        &self.lights.points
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

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_ui::bestiary::Bestiary;

    #[test]
    #[ignore = "uses installed Andariel actor, ordinary picker and original render packets"]
    fn installed_andariel_picker_flights_and_draws_spray() {
        check(1, 164, 32, 9);
    }
    #[test]
    #[ignore = "uses installed Andariel actor, ordinary picker and original render packets"]
    fn installed_andariel_picker_flights_and_draws_bolt() {
        check(2, 201, 203, 1);
    }

    // Use the original mesh vertices and the per-draw instance matrix consumed by its vertex shader.
    // Position alone cannot detect an inverted HalfPill on an otherwise correct missile trajectory.
    fn check_spray_shell(cast: &Cast, res: &Resources, target: PreviewTarget, read: Read<'_>) {
        use glam::{Mat4, Vec3};
        use d2r_render::map_particles::{export_frame_at, live_skull::enabled};

        let word = |bytes: &[u8], at| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let effect = &res.flight.effect;
        let mesh = effect.configs.iter().position(|r| r.layer == 4 && r.mesh).unwrap();
        let plane = effect.configs.iter().position(|r| r.layer == 2 && r.plane5).unwrap();
        let vb = &effect.effect.geometry[mesh].0;
        let source = read("data/hd/vfx/meshes/fx_mesh_halfpill_01_lod0.model").unwrap();
        let model = d2r_assets::model::read_model(&mut d2r_assets::gr2::Reader::new(&source).unwrap()).unwrap();
        let original = model.meshes.iter().find(|m| m.name == "alembic1").unwrap();
        assert_eq!(vb.len(), original.vertices.len() * 76);
        for (packed, vertex) in vb.chunks_exact(76).zip(&original.vertices) {
            assert_eq!(std::array::from_fn(|i| word(packed, i * 4)), vertex.position);
            assert_eq!(std::array::from_fn(|i| word(packed, 16 + i * 4)), vertex.normal);
            assert_eq!(std::array::from_fn(|i| word(packed, 44 + i * 4)), vertex.uv);
        }
        for program in std::iter::once(&res.flight).chain(res.flash.iter()) {
            let lights = d2r_render::map_particle_lights::light_renderers(
                &program.effect.program, &program.effect.plans).unwrap();
            assert!(lights.is_empty(), "installed spray flight and cast light renderer census");
        }
        let vertices = || vb.chunks_exact(76);
        let nose = vertices().max_by(|a, b| word(a, 8).total_cmp(&word(b, 8))).unwrap();
        let tail = vertices().min_by(|a, b| word(a, 8).total_cmp(&word(b, 8))).unwrap();
        assert!(word(nose, 8) > 12. && word(tail, 8) < -78.);
        assert!(word(nose, 48) < 0.02 && word(tail, 48) > 0.99);
        let identity = Mat4::IDENTITY.to_cols_array();
        for aim in [[20., 0., 35.], [-20., 0., 35.], [20., 0., -35.], [-20., 0., -35.]] {
            for (index, &(frame, _)) in cast.launches.iter().enumerate() {
                let path = cast.path(frame, &identity, PreviewTarget { position_hd: aim, ..target }).unwrap();
                let mut flight = MissileFlight {
                    live: Live::new_native(&res.flight, 0., index as u64).unwrap(),
                    path,
                    cycle: index as u64,
                    contacted: false,
                };
                for age in [0.16, 0.24, 0.32] {
                    let movement = Vec3::from(flight.position(&cast.flight, age))
                        - Vec3::from(flight.position(&cast.flight, age - 0.08));
                    let travel = movement.normalize();
                    flight.tick(&cast.flight, &res.flight, age, &identity).unwrap();
                    let packets = effect.frames(&flight.live.inst).unwrap();
                    assert!(enabled(&packets[mesh]) && enabled(&packets[plane]));
                    let axes = &packets[plane].side["source-plane5.d12"];
                    assert!(Vec3::new(word(axes, 0), word(axes, 4), word(axes, 8)).dot(travel) < -0.99);
                    let (_, stream) = export_frame_at(&effect.effect.records[mesh], &packets[mesh],
                        &identity, &identity, &identity, [1920, 1080]).unwrap();
                    let model = Mat4::from_cols_array(&std::array::from_fn(|i| word(&stream[..], i * 4)));
                    let along = |v: &[u8]| model.transform_point3(Vec3::new(word(v, 0), word(v, 4), word(v, 8))).dot(travel);
                    assert!(along(nose) > along(tail) + 1., "aim {aim:?}, ray {frame}, age {age}");
                }
            }
        }
    }

    fn check(slot: u8, id: u16, missile: i32, expected: usize) {
        let repo = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let game = d2r_assets::gamefiles::require();
        let mut picker = Bestiary::default();
        picker.reader = Some(Arc::new(move |path| {
            game.read(path).map_err(|e| format!("{path}: {e}"))
        }));
        picker.set_preview_skill_filter(crate::bestiary_view::supported_skill);
        picker.wait_loaded().unwrap();
        let read = picker.reader.clone().unwrap();
        let hd = json_of(&*read, "data/hd/character/monsters.json").unwrap();
        let actor =
            crate::bestiary_view::load_preview_actor(&repo, "andariel", None, None, &wgpu::Limits::default()).unwrap();
        let world = glam::Mat4::IDENTITY.to_cols_array();
        let target = PreviewTarget {
            position_hd: [0., 0., 14.],
            size: 2,
            alive: true,
            hostile: true,
            attackable: true,
        };
        for monster in ["andariel", "uberandariel"] {
            assert_eq!(hd[monster], "andariel");
            assert!(picker.select_by_name(monster));

            assert!(picker.pick_skill(slot));
            let cast = Cast::load(&*read, monster, id, slot, &actor.entity_path, &actor.set).unwrap();
            let res = Resources::load(&repo, &cast).unwrap();
            if slot == 1 { check_spray_shell(&cast, &res, target, &*read); }
            assert_eq!(cast.row.id, missile);
            assert_eq!(cast.launches.len(), expected);
            let mut hits = 0;
            let mut playback = Playback::new(&res).unwrap();
            let mut drawn = [0; 2];
            let mut contacts = Vec::new();
            let mut starts = Vec::new();
            for (n, &(frame, time)) in cast.launches.iter().enumerate() {
                assert!(time >= 0. && time < cast.duration);
                let path = cast.path(frame, &world, target).unwrap();
                hits += usize::from(path.hits_receiver());
                if slot == 1 {
                    assert_eq!(frame, 4 + n as u32);
                    assert_eq!(
                        path.tracked_position(cast.flight.offset, cast.flight.track_transition, 0.),
                        cast.flight.offset
                    );
                }
            }
            assert!(hits > 0 && (slot == 2 || hits < expected));
            for step in 0..900 {
                let elapsed = step as f64 / 30.;
                if playback.repeat.sample(elapsed, cast.duration).0 >= 2 { break; }
                let draws = playback
                    .advance(
                        &cast,
                        &res,
                        &actor.set,
                        &world,
                        elapsed,
                        target,
                        &world,
                        |cue| match cue {
                            SkullCue::Contact {
                                receiver_hit: Some(at), ..
                            } => contacts.push(at),
                            SkullCue::Launch { cycle, name, .. } => {
                                assert_eq!(name, cast.row.travel_sound);
                                starts.push(cycle);
                            }
                            _ => {}
                        },
                    )
                    .unwrap();
                for draw in draws {
                    drawn[(draw.instance % 2) as usize] += 1;
                }
            }
            assert!(drawn[1] > 0 && (slot != 1 || drawn[0] > 0));
            assert_eq!(contacts.len(), 2 * hits);
            assert_eq!(starts.len(), 2 * expected);
            assert!(contacts.windows(2).all(|a| a[1] >= a[0]));
            drop(playback);
            let fresh = Playback::new(&res).unwrap();
            assert!(fresh.flights.is_empty() && fresh.flashes.is_empty() && fresh.previous.is_none());
            if let Some((event, _, _)) = &cast.flash {
                let timeline =
                    json_of(&*read, "data/hd/character/enemy/andariel/animation/combined.timelines").unwrap();
                let marker = d2r_render::map_particles::cast::clip_release(&timeline, &cast.clip).unwrap();
                assert_eq!(marker.bone, "L_weapon_attach");
                assert!(
                    !actor
                        .set
                        .bone_names()
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(&marker.bone))
                );
                assert_eq!(event.bone, "arm_elbow_00_L_JNT");
                assert!(res.flash.is_some());
            }
            println!(
                "Andariel picker {monster} slot {slot} skill {id} {} missile {} effect {} rays {expected} hits {hits} two-loop draw packets (cast/flight) {drawn:?}",
                cast.clip, cast.row.id, cast.flight.program
            );
            assert!(!picker.pick_skill(3));
        }
    }
}
