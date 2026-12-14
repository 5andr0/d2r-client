//! Duriel's assigned right-skill aura. Selection begins at classic game frame zero.
use super::*;
use d2r_render::map_particles::translate;
use d2r_render::{
    map_cold as color, map_lights::MapLightSources, map_standard::StandardProgram,
};

pub(in crate::bestiary_view) fn supports(id: &str, skill: u16, slot: u8) -> bool {
    matches!(id, "duriel" | "uberduriel") && (skill, slot) == (365, 4)
}
struct Overlay {
    plan: CasterPlan,
    program: Program,
}
pub(in crate::bestiary_view) struct Tint {
    pub shader: Arc<StandardProgram>,
    pub channels: Vec<u8>,
}
pub(in crate::bestiary_view) struct Cast {
    pub sources: Arc<PreviewSources>,
    owner: Overlay,
    application: Overlay,
    application_life: f64,
    sounds: [String; 2],
    period: u64,
    radius: i32,
    slow: i32,
    susceptible: bool,
    tint: Tint,
}
impl Cast {
    pub(in crate::bestiary_view) fn load(
        repo: &Path,
        read: Read<'_>,
        monster: &str,
        entity: &str,
        rig: &ActorSet,
    ) -> Result<Self, String> {
        let rows = tsv_rows(&read(MONSTATS)?);
        let m = find(&rows, "Id", monster).ok_or("missing aura owner")?;
        let target = find(&rows, "Id", "skeleton1").ok_or("missing Skeleton")?;
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let s = find(&skills, "skill", cell(m, "Skill4")).ok_or("missing MonHolyFreeze")?;
        if !supports(monster, 365, 4)
            || cell(m, "AI") != "Duriel"
            || cell(m, "Sk4mode") != "NU"
            || int(s, "*Id") != Some(365)
            || int(s, "srvdofunc") != Some(81)
            || int(s, "aurafilter") != Some(303747)
            || cell(s, "aurarangecalc") != "ln12"
            || cell(s, "aurastat3") != "other_animrate"
            || cell(s, "aurastatcalc3") != "-dm34"
        {
            return Err("unsupported monster Holy Freeze source".into());
        }
        // AI assigns aip1 as the right skill. Stock uses Normal and the Pandemonium encounter uses Hell.
        let uber = monster == "uberduriel";
        let rank = int(m, if uber { "aip1(H)" } else { "aip1" })
            .filter(|n| *n > 0)
            .ok_or("missing Duriel aura rank")?;
        let param = |n| int(s, &format!("Param{n}")).ok_or("missing aura formula parameter");
        let radius = param(1)? + (rank - 1) * param(2)?;
        let slow = param(3)? + (param(4)? - param(3)?) * (110 * rank / (rank + 6)) / 100;
        let period = int(s, "perdelay")
            .ok_or("missing Holy Freeze periodic rate")?
            .max(5) as u64;
        let susceptible = int(target, if uber { "coldeffect(H)" } else { "coldeffect" })
            .ok_or("missing Skeleton cold effectiveness")?
            < 0
            && int(target, "primeevil") != Some(1);
        // The skill-specific clip exists, but AI equips the right skill without issuing an A2 attack.
        let skill_clip = installed_skill_clip(read, entity, 365, "NU")?;
        rig.duration(&skill_clip)
            .and_then(|_| rig.duration("neutral"))
            .map_err(|e| e.to_string())?;
        let states = read("data/global/excel/states.txt")?;
        let data = tsv_rows(&states);
        let self_state = find(&data, "state", cell(s, "aurastate")).ok_or("missing owner state")?;
        let recipient =
            find(&data, "state", cell(s, "auratargetstate")).ok_or("missing recipient state")?;
        if cell(recipient, "overlay1") != "null" {
            return Err("unsupported persistent receiver overlay".into());
        }
        let overlays = tsv_rows(&read("data/global/excel/overlay.txt")?);
        let load_plan = |row: &_, field: &str| {
            d2r_render::classfx::named_overlay(read, cell(row, field), &overlays)
        };
        let owner = load_plan(self_state, "overlay1")?;
        let app = load_plan(recipient, "castoverlay")?;
        let application_life =
            super::super::overlay_clock::overlay_clock(read, &app.overlay)?.owner_seconds();
        let prepare = |plan: CasterPlan, phase, active_s| -> Result<Overlay, String> {
            let sim = super::super::effect_preview::Sim::NativeFlash {
                active_s,
                root_word: d2r_particles::pvm::set::root_word_policy(&plan.program, 0),
            };
            let program = Program::load_with_capture_frames(
                repo, "bestiary-monholyfreeze", "MonHolyFreeze", phase, &plan.program, sim, 600,
            )?;
            Ok(Overlay { plan, program })
        };
        // Size the persistent state with its emitter running throughout the capture.
        let owner = prepare(owner, "owner", f32::MAX)?;
        let application = prepare(app, "application", application_life)?;
        let effects = [&owner, &application]
            .into_iter()
            .map(|overlay| {
                let e = overlay.program.effect.effect.clone();
                (e.key.clone(), e)
            })
            .collect();
        let sources = Arc::new(
            PreviewSources::prepare(repo, Arc::new(Catalogue { effects }))
                .map_err(|e| e.to_string())?,
        );
        let shift = color::state_colour(
            std::str::from_utf8(&states).map_err(|e| e.to_string())?,
            cell(recipient, "state"),
        )?
        .ok_or("missing receiver palette")?
        .1;
        let (block, _) = color::transform_block(&read(color::TRANSFORMS_JSON)?, shift)?;
        let tint = Tint {
            channels: color::composed(&block)?,
            shader: crate::bestiary_view::boss_appearance::variant_program(read)?,
        };
        Ok(Self {
            sources,
            owner,
            application,
            application_life: f64::from(application_life),
            period,
            radius,
            slow,
            susceptible,
            tint,
            sounds: [
                cell(self_state, "onsound").to_string(),
                cell(recipient, "onsound").to_string(),
            ],
        })
    }
    fn accepts(&self, start: [f32; 3], target: PreviewTarget) -> bool {
        let cell = |p: [f32; 3]| d2r_game::path::cell_of([p[0], p[2]]);
        let [a, b] = cell(start);
        let [x, y] = cell(target.position_hd);
        let d = [i64::from(a) - i64::from(x), i64::from(b) - i64::from(y)];
        // The preview's scimitar Skeleton is placed on the same clear floor as the caster.
        self.susceptible
            && target.hostile
            && target.alive
            && target.attackable
            && d[0] * d[0] + d[1] * d[1] <= i64::from(self.radius).pow(2)
    }
}

#[derive(Default)]
struct Clock {
    now: f64,
    next: u64,
    owner: Option<f64>,
    until: f64,
    application: Option<f64>,
    slowed_seconds: f64,
}
impl Clock {
    fn advance(&mut self, cast: &Cast, now: f64, eligible: bool) -> Result<[bool; 2], String> {
        if !now.is_finite() || now < self.now {
            return Err("nonmonotonic Holy Freeze clock".into());
        }
        let mut entered = [false; 2];
        let mut cursor = self.now;
        self.next = self.next.max(1);
        while self.next as f64 / 25. <= now {
            let pulse = self.next as f64 / 25.;
            self.slowed_seconds += (pulse.min(self.until) - cursor).max(0.);
            cursor = pulse;
            if self.owner.is_none() {
                self.owner = Some(pulse);
                entered[0] = true;
            }
            if eligible {
                if pulse >= self.until {
                    self.application = Some(pulse);
                    entered[1] = true;
                }
                self.until = (self.next + cast.period + 1) as f64 / 25.;
            }
            self.next += cast.period;
        }
        self.slowed_seconds += (now.min(self.until) - cursor).max(0.);
        self.now = now;
        Ok(entered)
    }
}

pub(in crate::bestiary_view) struct Preview {
    pub gpu: MapParticlesGpu,
    clock: Clock,
    owner: Option<Live>,
    application: Option<Live>,
    stream: ParticleStreamer,
    donor: Option<String>,
    lights: MapLightSources,
}
impl Preview {
    pub(in crate::bestiary_view) fn new(
        cast: &Cast,
        gpu: MapParticlesGpu,
    ) -> Result<Self, String> {
        Ok(Self {
            gpu,
            clock: Default::default(),
            owner: None,
            application: None,
            donor: None,
            lights: Default::default(),
            stream: ParticleStreamer::new(cast.sources.catalogue().clone(), Default::default())
                .map_err(|e| e.to_string())?,
        })
    }
    pub(in crate::bestiary_view) fn update<'a>(
        &mut self,
        cast: &'a Cast,
        elapsed: f64,
        start: [f32; 3],
        target: PreviewTarget,
        mut sound: impl FnMut(&str, [f32; 3]),
    ) -> Result<(f64, Option<&'a Tint>), String> {
        let enter = self
            .clock
            .advance(cast, elapsed, cast.accepts(start, target))?;
        for (i, &edge) in enter.iter().enumerate() {
            if edge {
                let (overlay, born, slot, at) = if i == 0 {
                    (&cast.owner, self.clock.owner, &mut self.owner, start)
                } else {
                    (
                        &cast.application,
                        self.clock.application,
                        &mut self.application,
                        target.position_hd,
                    )
                };
                let cfg = d2r_particles::pvm::InstanceConfig {
                    seed: d2r_particles::pvm::SeedPolicy::Native {
                        root_word: d2r_particles::pvm::set::root_word_policy(
                            &overlay.plan.program,
                            self.clock.next,
                        ),
                    },
                    slot_rule: d2r_particles::pvm::SlotRule::Native,
                    native_axes: true,
                    ..Default::default()
                };
                *slot = Some(Live::from_source_instance(
                    new_instance(overlay.program.effect.program.clone(), cfg)
                        .map_err(|e| e.0)?,
                    born.unwrap(),
                ));
                sound(&cast.sounds[i], at);
            }
        }
        let time = elapsed - self.clock.slowed_seconds * f64::from(cast.slow) / 100.;
        Ok((time, (self.clock.until > elapsed).then_some(&cast.tint)))
    }
    pub(in crate::bestiary_view) fn world_lights(
        &self,
    ) -> &[d2r_render::map_lights::WorldPointLight] {
        &self.lights.points
    }
    pub(in crate::bestiary_view) fn stage(
        &mut self,
        cast: &Cast,
        elapsed: f64,
        owner: [f32; 3],
        facing: [f32; 3],
        target_yaw: f32,
        frame: &PreviewFrame<'_>,
    ) -> Result<ParticleGpuStats, String> {
        let target = frame.cast_target().position_hd;
        let a = heading_quat(facing);
        let (s, c) = (target_yaw * 0.5).sin_cos();
        let mut draws = Vec::new();
        self.stream.instances.clear();
        let mut records = [0; 2];
        for (i, overlay, slot, at, q) in [
            (1, &cast.owner, &mut self.owner, owner, a),
            (
                2,
                &cast.application,
                &mut self.application,
                target,
                [0., s, 0., c],
            ),
        ] {
            let Some(live) = slot else { continue };
            let view = if i == 1 {
                d2r_render::classfx::paladin_aura::particle_view(
                    Some(365),
                    &overlay.plan.program,
                    frame.authored.view,
                )
                .view
            } else {
                frame.authored.view
            };
            live.tick(&overlay.program, elapsed, at, &view, |inst, age| {
                inst.set_owner_pose(overlay.plan.offset, q);
                if i == 2 && age >= cast.application_life {
                    inst.stop_effect();
                }
            })?;
            let before = draws.len();
            live.draw(&overlay.program, i, at, &mut self.stream, &mut draws)?;
            records[(i - 1) as usize] = draws.len() - before;
            if i == 2
                && live.inst.is_stopped()
                && (overlay.plan.hard_kill_on_destroy || before == draws.len())
            {
                *slot = None;
            }
        }
        d2r_render::map_particle_lights::cast_lights(
            [
                (&cast.owner, &self.owner, owner),
                (&cast.application, &self.application, target),
            ]
            .into_iter()
            .filter_map(|(o, l, at)| {
                let fx = o.program.effect.as_ref();
                l.as_ref()
                    .map(|l| (fx.effect.key.as_str(), fx, &l.inst, translate(at)))
            }),
            &mut self.lights,
            (elapsed * 60.) as u64,
        );
        if self.gpu.lit() {
            let l = frame
                .lighting
                .as_ref()
                .ok_or("Holy Freeze lighting missing")?;
            if self.donor.as_deref() != Some(l.donor) {
                let [a, b] = l.images.clone();
                self.gpu.set_lit_images(a, b).map_err(|e| e.to_string())?;
                self.donor = Some(l.donor.into());
            }
            self.gpu
                .set_environment(frame.queue, l.bank, l.lights)
                .map_err(|e| e.to_string())?;
        }
        if super::super::super::native_drag_trace() && (elapsed * 60.).round() as u64 % 8 == 0
        {
            println!(
                "906 MonHolyFreeze elapsed={elapsed:.6} next={} owner={} recipient={} owner_records={} application_records={} lights={}",
                self.clock.next,
                self.owner.is_some(),
                elapsed < self.clock.until,
                records[0],
                records[1],
                self.lights.points.len()
            );
        }
        let stats = self
            .gpu
            .update(
                frame.device,
                frame.queue,
                &self.stream,
                &draws,
                &frame.authored.view,
                &frame.authored.projection,
            )
            .map_err(|e| e.to_string())?;
        drop(self.gpu.take_released());
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "installed Duriel entries, HD aura, recipient overlay, original tint and sounds"]
    fn installed_duriel_monholyfreeze_picker_states_and_retirement() {
        let root = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let game = d2r_assets::gamefiles::require();
        let mut picker = d2r_ui::bestiary::Bestiary::default();
        picker.reader = Some(Arc::new(move |p| game.read(p).map_err(|e| e.to_string())));
        picker.set_preview_skill_filter(crate::bestiary_view::supported_skill);
        picker.wait_loaded().unwrap();
        let read = picker.reader.clone().unwrap();
        for (monster, radius, slow) in [("duriel", 10, 42), ("uberduriel", 11, 44)] {
            assert!(picker.select_by_name(monster) && picker.pick_skill(4));
            let dir = &picker.catalogue().unwrap().tables.hd_dirs[monster];
            let rig = crate::bestiary_view::load_preview_actor(
                &root,
                dir,
                None,
                None,
                &wgpu::Limits::default(),
            )
            .unwrap();
            let cast = Cast::load(&root, &*read, monster, &rig.entity_path, &rig.set).unwrap();
            assert_eq!((cast.period, cast.radius, cast.slow), (50, radius, slow));
            assert_eq!(
                cast.sounds,
                ["paladin_aura_holywind", "impact_bluemotize_1"]
            );
            assert_eq!(
                (
                    cast.owner.plan.overlay.as_str(),
                    cast.application.plan.overlay.as_str()
                ),
                ("holyfreeze", "ice_explode")
            );
            let target = PreviewTarget {
                position_hd: [0., 0., radius as f32 * 2.],
                size: 2,
                alive: true,
                attackable: true,
                hostile: true,
            };
            assert!(cast.accepts([0.; 3], target));
            for t in [
                PreviewTarget {
                    position_hd: [0., 0., target.position_hd[2] + 2.],
                    ..target
                },
                PreviewTarget {
                    alive: false,
                    ..target
                },
                PreviewTarget {
                    hostile: false,
                    ..target
                },
                PreviewTarget {
                    attackable: false,
                    ..target
                },
            ] {
                assert!(!cast.accepts([0.; 3], t));
            }
            // Run both original programs past the second pulse with the actual view host.
            let mut streams =
                ParticleStreamer::new(cast.sources.catalogue().clone(), Default::default()).unwrap();
            let mut peaks = [0; 2];
            for (idx, fx) in [&cast.owner, &cast.application].into_iter().enumerate() {
                let cfg = d2r_particles::pvm::InstanceConfig {
                    seed: d2r_particles::pvm::SeedPolicy::Native { root_word: 7 },
                    native_axes: true,
                    slot_rule: d2r_particles::pvm::SlotRule::Native,
                    ..Default::default()
                };
                let inst = new_instance(fx.program.effect.program.clone(), cfg).unwrap();
                let mut live = Live::from_source_instance(inst, 0.);
                let view = glam::Mat4::IDENTITY.to_cols_array();
                let view = d2r_render::classfx::paladin_aura::particle_view(
                    Some(365),
                    &fx.plan.program,
                    view,
                )
                .view;
                let mut final_count = 0;
                for tick in 0..300 {
                    let t = f64::from(tick) / 60.;
                    live.tick(&fx.program, t, target.position_hd, &view, |inst, age| {
                        inst.set_owner_pose(fx.plan.offset, [0., 0., 0., 1.]);
                        if idx == 1 && age >= cast.application_life {
                            inst.stop_effect();
                        }
                    })
                    .unwrap();
                    let mut draws = Vec::new();
                    live.draw(&fx.program, 1, target.position_hd, &mut streams, &mut draws)
                        .unwrap();
                    final_count = draws.len();
                    peaks[idx] = peaks[idx].max(draws.len());
                }
                if idx == 1 {
                    assert_eq!(final_count, 0);
                } else {
                    assert!(final_count > 0);
                }
            }
            assert!(peaks.iter().all(|n| *n > 0));
            println!("{monster} source draw peaks {peaks:?}, receiver transform shift 108");
            let mut c = Clock::default();
            assert_eq!(c.advance(&cast, 0., true).unwrap(), [false; 2]);
            assert_eq!(c.advance(&cast, 0.04, true).unwrap(), [true; 2]);
            assert_eq!(c.until, 2.08);
            assert_eq!(c.advance(&cast, 4.04, true).unwrap(), [false; 2]);
            assert_eq!(c.until, 6.08);
            assert_eq!(c.next, 151);
            assert!((c.slowed_seconds - 4.).abs() < 1e-9);
            assert_eq!(c.advance(&cast, 6.08, false).unwrap(), [false; 2]);
            assert_eq!(c.until, c.now);
            assert_eq!(c.advance(&cast, 8.04, true).unwrap(), [false, true]);
            assert_eq!(Clock::default().owner, None);
            assert!(picker.pick_anim("NU"));
            println!(
                "BE5 {monster} MonHolyFreeze365 radius={radius}, slow={slow}, updates at ticks 1/51/101, owner/receiver activation sounds, target expiry and fresh admission"
            );
        }
    }
}
