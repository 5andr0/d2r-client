//! Duriel's monster branch of Smite. The A2 sequence owns contact; the HD timeline owns the swing.
use super::effect_preview::{DT, Live, Program};
use super::skull::{PreviewTarget, fx::PreviewFrame};
use super::{
    MONSEQ_TXT, MONSTATS, MONSTATS2_TXT, Read, SKILLS_TXT, cell, find,
    installed_skill_clip, tsv_rows,
};
use d2r_render::map_particles::cast::AFTER_RANGE_CAP_S;
use d2r_render::{
    map_actor::ActorSet,
    map_monster_missile::{Tables, owner_stats},
    map_particles::{
        Catalogue, ParticleDraw, M4, ParticleStreamer,
        cast::{CasterPlan, int, new_instance},
        castapi::{
            diabclip::clip_plan,
            diabskills::{ANIMDATA, read_animdata, event_tick},
        },
        diablo::heading_quat,
        particle_gpu::{ParticleGpuStats, MapParticlesGpu, PreviewSources},
    },
    map_player_hit::{chance_to_hit, roll_to_hit},
    map_units::{D2Seed, HD_PER_SUBTILE, apply_ratio, in_melee_range},
};
use std::{path::Path, sync::Arc};

#[path = "bestiary_duriel/freeze.rs"]
pub(in crate::bestiary_view) mod freeze;
#[path = "bestiary_duriel/charge.rs"]
pub(in crate::bestiary_view) mod charge;
#[path = "bestiary_duriel/jab.rs"]
pub(in crate::bestiary_view) mod jab;

pub(in crate::bestiary_view) fn supports(monster: &str, skill: u16, slot: u8) -> bool {
    matches!(monster, "duriel" | "uberduriel") && (skill, slot) == (97, 3)
}
pub(in crate::bestiary_view) struct Cast {
    pub clip: String,
    charge: Option<charge::Source>,
    duration: f32,
    idle: f32,
    period: f64,
    contact: f64,
    overlay_duration: f32,
    overlay: CasterPlan,
    melee: Melee,
    impacts: Vec<String>,
    pub sources: Arc<PreviewSources>,
    program: Program,
}
impl Cast {
    pub(in crate::bestiary_view) fn load(
        repo: &Path,
        read: Read<'_>,
        monster: &str,
        slot: u8,
        entity: &str,
        actor: &ActorSet,
    ) -> Result<Self, String> {
        if charge::supports(monster, 107, slot) {
            return charge::Source::load_cast(repo, read, monster, entity, actor);
        }
        let monsters = read(MONSTATS)?;
        let rows = tsv_rows(&monsters);
        let m = find(&rows, "Id", monster).ok_or("missing Duriel")?;
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let skill = find(&skills, "skill", cell(m, "Skill3")).ok_or("missing Smite")?;
        if !supports(monster, 97, slot)
            || cell(skill, "*Id") != "97"
            || cell(skill, "srvdofunc") != "150"
            || cell(m, "Sk3mode") != "seq_durielsmite"
            || cell(skill, "calc2").trim_matches('"') != "min(ln12,250)"
        {
            return Err("unsupported Duriel Smite source".into());
        }
        let rank = int(m, "Sk3lvl")
            .filter(|n| *n > 0)
            .ok_or("invalid Smite rank")?;
        let stun = (int(skill, "Param1").ok_or("Smite stun base")?
            + (rank - 1) * int(skill, "Param2").ok_or("Smite stun increment")?)
        .min(250) as f32
            / 25.;
        let sequence = tsv_rows(&read(MONSEQ_TXT)?);
        let seq: Vec<_> = sequence
            .iter()
            .filter(|r| cell(r, "sequence") == cell(m, "Sk3mode"))
            .collect();
        let actions: Vec<_> = seq
            .iter()
            .enumerate()
            .filter(|(_, r)| cell(r, "event") == "1")
            .map(|(i, _)| i)
            .collect();
        let [action] = actions.as_slice() else {
            return Err("expected one Duriel Smite contact".into());
        };
        if !seq
            .iter()
            .enumerate()
            .all(|(i, r)| cell(r, "mode") == "A2" && int(r, "frame") == Some(i as i32))
        {
            return Err("unexpected Duriel Smite sequence".into());
        }
        let anim = read_animdata(&read(ANIMDATA)?, &format!("{}A2HTH", cell(m, "Code")))?;
        let contact =
            f64::from(event_tick(*action as u32, anim.speed).ok_or("Smite speed")?) / 25.;
        let clip = installed_skill_clip(read, entity, 97, "A2")?;
        let duration = actor.duration(&clip).map_err(|e| e.to_string())?;
        let idle = actor.duration("neutral").map_err(|e| e.to_string())?;
        if clip != "attack2" || f64::from(duration) <= contact || idle <= 0. {
            return Err("Duriel Smite clip unavailable".into());
        }
        let melee = Melee::load(read, &monsters, m, monster, Attack::Smite)?;
        let states = tsv_rows(&read("data/global/excel/states.txt")?);
        let stun_row = find(&states, "state", "stunned").ok_or("missing stunned state")?;
        let overlays = tsv_rows(&read("data/global/excel/overlay.txt")?);
        let overlay = d2r_render::classfx::named_overlay(
            read,
            cell(stun_row, "overlay1"),
            &overlays,
        )?;
        let pack = clip_plan(97, "Duriel Smite stunned target", &overlay.program, 1.);
        let program = Program::load_gameplay_missile(repo, "bestiary-duriel", "stun", &pack)?;
        let sources = sources(repo, &program)?;
        // Original resolved 0x65 hit class supplies the two contact layers, independent of the A2 timeline.
        let impacts = impact_names(
            read,
            d2r_render::classfx::paladin_might::SMITE_HIT_CLASS.into(),
        )?;
        // Showcase repeat allows the original attack, an idle clip and target state expiry.
        let period =
            f64::from(duration + idle).max(contact + f64::from(stun + AFTER_RANGE_CAP_S + DT));
        Ok(Self {
            clip,
            charge: None,
            duration,
            idle,
            period,
            contact,
            overlay_duration: stun,
            overlay,
            melee,
            impacts,
            sources,
            program,
        })
    }
    pub(in crate::bestiary_view) fn pose(&self, elapsed: f64) -> (&str, f32) {
        let phase = elapsed.rem_euclid(self.period) as f32;
        if phase < self.duration {
            (&self.clip, phase)
        } else {
            ("neutral", (phase - self.duration) % self.idle)
        }
    }
    pub(in crate::bestiary_view) fn label(&self) -> &'static str {
        if self.charge.is_some() {
            "Duriel Charge"
        } else {
            "Duriel Smite"
        }
    }
    pub(in crate::bestiary_view) fn route(
        &self,
        start: [f32; 3],
        goal: [f32; 3],
        size: u8,
    ) -> Option<Arc<charge::Route>> {
        self.charge
            .as_ref()
            .map(|source| source.route(&self.melee, start, goal, size))
    }
    pub(in crate::bestiary_view) fn moving_pose(
        &self,
        route: &charge::Route,
        elapsed: f64,
    ) -> (&str, f32, [f32; 3]) {
        self.charge
            .as_ref()
            .expect("Charge route")
            .sample(self, route, elapsed)
    }
    pub(in crate::bestiary_view) fn distance(&self) -> f32 {
        if self.charge.is_some() {
            super::DEFAULT_TARGET_HD
        } else {
            self.melee.distance()
        }
    }
}

fn sources(repo: &Path, program: &Program) -> Result<Arc<PreviewSources>, String> {
    let effect = program.effect.effect.clone();
    let catalogue = Catalogue {
        effects: [(effect.key.clone(), effect)].into_iter().collect(),
    };
    Ok(Arc::new(
        PreviewSources::prepare(repo, Arc::new(catalogue)).map_err(|e| e.to_string())?,
    ))
}

fn impact_names(read: Read<'_>, class: i64) -> Result<Vec<String>, String> {
    #[cfg(feature = "map-audio")]
    let impacts = {
        let sounds = tsv_rows(&read("data/global/excel/sounds.txt")?);
        d2r_audio::tables::impact_sounds(class, false)
            .into_iter()
            .flatten()
            .map(|id| {
                find(&sounds, "*Index", &id.to_string())
                    .map(|r| cell(r, "Sound").to_owned())
                    .ok_or("missing Duriel contact sound")
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    #[cfg(not(feature = "map-audio"))]
    let impacts = Vec::new();
    Ok(impacts)
}

enum Attack {
    Smite,
    Jab(i32),
}

struct Melee {
    size: u32,
    reach: u32,
    chance: i32,
}

impl Melee {
    fn body(
        read: Read<'_>,
        m: &std::collections::BTreeMap<String, String>,
    ) -> Result<(u32, u32), String> {
        let ext = tsv_rows(&read(MONSTATS2_TXT)?);
        let body = find(&ext, "Id", cell(m, "MonStatsEx")).ok_or("missing Duriel combat size")?;
        let size = cell(body, "SizeX")
            .parse::<u32>()
            .map_err(|_| "Duriel size")?;
        let reach = cell(body, "MeleeRng")
            .parse::<u32>()
            .map_err(|_| "Duriel reach")?;
        Ok((size, reach))
    }
    fn load(
        read: Read<'_>,
        monsters: &[u8],
        m: &std::collections::BTreeMap<String, String>,
        monster: &str,
        attack: Attack,
    ) -> Result<Self, String> {
        let (size, reach) = Self::body(read, m)?;
        let tables = Tables::parse(
            &[],
            monsters,
            &read("data/global/excel/monlvl.txt")?,
            &read("data/global/excel/difficultylevels.txt")?,
            &[],
        )?;
        let attacker = tables
            .monsters
            .get(monster)
            .ok_or("missing Duriel attacker stats")?;
        let target = tables
            .monsters
            .get("skeleton1")
            .ok_or("missing Duriel receiver stats")?;
        let armor = if target.no_ratio {
            target.armor
        } else {
            apply_ratio(
                target.armor,
                *tables
                    .monlvl_ac
                    .get(target.level as usize)
                    .ok_or("missing Skeleton armor factor")?,
                100,
            )
        };
        let ar = match attack {
            Attack::Smite => owner_stats(&tables, attacker, 1).2,
            Attack::Jab(bonus) => {
                // SrvDo007 updates monster mode 8 (S1) before rolling against defense.
                let raw = int(m, "S1TH").ok_or("missing Duriel S1 attack rating")?;
                let rate = if attacker.no_ratio {
                    raw
                } else {
                    let factor = tables
                        .monlvl
                        .get(attacker.level as usize)
                        .ok_or("missing Duriel attack factor")?
                        .1;
                    apply_ratio(factor, raw, 100)
                };
                // Add the skill bonus directly to the monster's attack rating.
                rate + bonus
            }
        };
        let chance = chance_to_hit(ar, 0, armor, attacker.level, target.level);
        Ok(Self {
            size,
            reach,
            chance,
        })
    }
    fn distance(&self) -> f32 {
        (self.reach + 1) as f32 * HD_PER_SUBTILE
    }
    fn hit(&self, seed: &mut D2Seed, caster: [f32; 3], target: PreviewTarget) -> bool {
        target.alive
            && target.hostile
            && target.attackable
            && self.in_range(caster, target.position_hd, target.size, 0)
            && roll_to_hit(seed, self.chance)
    }
    fn in_range(&self, caster: [f32; 3], destination: [f32; 3], size: u8, bonus: i32) -> bool {
        let cell = |p: [f32; 3]| {
            [
                (p[0] / HD_PER_SUBTILE).floor() as i32,
                (p[2] / HD_PER_SUBTILE).floor() as i32,
            ]
        };
        in_melee_range(
            cell(caster),
            cell(destination),
            self.size,
            u32::from(size),
            self.reach,
            bonus,
        )
    }
}

struct Playback {
    prev: f64,
    seed: D2Seed,
    live: Option<Live>,
    stream: ParticleStreamer,
}
impl Playback {
    fn new(cast: &Cast, serial: u64) -> Result<Self, String> {
        Ok(Self {
            prev: -1.,
            seed: D2Seed::for_unit(serial, 97),
            live: None,
            stream: ParticleStreamer::new(cast.sources.catalogue().clone(), Default::default())
                .map_err(|e| e.to_string())?,
        })
    }
    fn advance(
        &mut self,
        cast: &Cast,
        elapsed: f64,
        caster: [f32; 3],
        target: PreviewTarget,
        route: Option<&charge::Route>,
        facing: [f32; 3],
        view: &M4,
        mut hit: impl FnMut(f64),
    ) -> Result<Vec<ParticleDraw>, String> {
        if !elapsed.is_finite() || elapsed < self.prev {
            return Err("invalid Duriel preview clock".into());
        }
        let mut draws = Vec::new();
        self.stream.instances.clear();
        let approach = route.map_or(0., charge::Route::arrival);
        let period = cast.period + approach;
        for cycle in (self.prev.max(0.) / period) as u64..=(elapsed / period) as u64 {
            let at = cycle as f64 * period + approach + cast.contact;
            if !(self.prev < at && at <= elapsed) {
                continue;
            }
            let landed = match route {
                Some(route) => {
                    route.contact_allowed && target.alive && target.hostile && target.attackable
                }
                None if cast.charge.is_some() => false,
                None => cast.melee.hit(&mut self.seed, caster, target),
            };
            if landed {
                hit(at);
                use d2r_particles::pvm::{
                    InstanceConfig, SeedPolicy, SlotRule, set::root_word_policy,
                };
                let cfg = InstanceConfig {
                    seed: SeedPolicy::Native {
                        root_word: root_word_policy(&cast.overlay.program, cycle),
                    },
                    slot_rule: SlotRule::Native,
                    effect_id: 1 + (cycle % 1_000_000) as i32,
                    native_axes: true,
                    ..Default::default()
                };
                let program = cast.program.effect.program.clone();
                let inst = if cast.program.sim.source_view() {
                    d2r_particles::pvm::EffectInstance::new_with_source_scene_view(program, cfg)
                } else {
                    new_instance(program, cfg)
                }
                .map_err(|e| e.0)?;
                self.live = Some(Live::from_source_instance(inst, at));
            }
        }
        if let Some(live) = &mut self.live {
            let q = heading_quat(facing);
            live.tick(
                &cast.program,
                elapsed,
                target.position_hd,
                view,
                |inst, age| {
                    inst.set_owner_pose(cast.overlay.offset, q);
                    if age >= f64::from(cast.overlay_duration) {
                        inst.stop_effect();
                    }
                },
            )?;
            let stopped = live.inst.is_stopped();
            let tail_age = elapsed - live.born - f64::from(cast.overlay_duration);
            if stopped
                && (cast.overlay.hard_kill_on_destroy || tail_age > f64::from(AFTER_RANGE_CAP_S))
            {
                self.live = None;
            } else {
                live.draw(
                    &cast.program,
                    1,
                    target.position_hd,
                    &mut self.stream,
                    &mut draws,
                )?;
                // Gameplay retires a stopped overlay on its first empty draw. Some
                // particle programs retain non-rendering controller particles.
                if stopped && draws.is_empty() {
                    self.live = None;
                }
            }
        }
        self.prev = elapsed;
        Ok(draws)
    }
}
pub(in crate::bestiary_view) struct Preview {
    pub gpu: MapParticlesGpu,
    play: Playback,
    donor: Option<String>,
}
impl Preview {
    pub(in crate::bestiary_view) fn new(
        cast: &Cast,
        serial: u64,
        gpu: MapParticlesGpu,
    ) -> Result<Self, String> {
        Ok(Self {
            gpu,
            play: Playback::new(cast, serial)?,
            donor: None,
        })
    }
    pub(in crate::bestiary_view) fn stage(
        &mut self,
        cast: &Cast,
        elapsed: f64,
        at: [f32; 3],
        route: Option<&charge::Route>,
        yaw: f32,
        view: &PreviewFrame<'_>,
        mut hit: impl FnMut(f64),
        mut sound: impl FnMut(&str, [f32; 3]),
    ) -> Result<ParticleGpuStats, String> {
        let target = view.cast_target();
        let (s, c) = yaw.sin_cos();
        let draws = self.play.advance(
            cast,
            elapsed,
            at,
            target,
            route,
            [s, 0., c],
            &view.authored.view,
            |t| {
                hit(t);
                if route.is_some() && super::super::native_drag_trace() {
                    println!(
                        "906 Duriel Charge contact at={t:.6} receiver={:?}",
                        target.position_hd
                    );
                }
                for name in &cast.impacts {
                    sound(name, target.position_hd);
                }
            },
        )?;
        if super::super::native_drag_trace() && (elapsed * 60.).round() as u64 % 8 == 0 {
            if route.is_some() {
                println!(
                    "906 Duriel Charge elapsed={elapsed:.6} overlay_records={}",
                    draws.len()
                );
            } else {
                println!(
                    "906 Duriel Smite elapsed={elapsed:.6} stun_records={}",
                    draws.len()
                );
            }
        }
        if self.gpu.lit() {
            let l = view
                .lighting
                .as_ref()
                .ok_or("Duriel skill lighting missing")?;
            if self.donor.as_deref() != Some(l.donor) {
                let [a, b] = l.images.clone();
                self.gpu.set_lit_images(a, b).map_err(|e| e.to_string())?;
                self.donor = Some(l.donor.into());
            }
            self.gpu
                .set_environment(view.queue, l.bank, l.lights)
                .map_err(|e| e.to_string())?;
        }
        let stats = self
            .gpu
            .update(
                view.device,
                view.queue,
                &self.play.stream,
                &draws,
                &view.authored.view,
                &view.authored.projection,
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
    #[ignore = "uses the installed Duriel rigs, ordinary Bestiary picker and stun program"]
    fn installed_duriel_smite_contact_and_return_to_idle() {
        use d2r_ui::bestiary::Bestiary;
        let repo = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let game = d2r_assets::gamefiles::require();
        let mut picker = Bestiary::default();
        picker.reader = Some(Arc::new(move |p| {
            game.read(p).map_err(|e| format!("{p}: {e}"))
        }));
        picker.set_preview_skill_filter(crate::bestiary_view::supported_skill);
        picker.wait_loaded().unwrap();
        let read = picker.reader.clone().unwrap();
        let view = glam::Mat4::IDENTITY.to_cols_array();
        for monster in ["duriel", "uberduriel"] {
            assert!(picker.select_by_name(monster));
            assert!(picker.pick_skill(1));
            assert!(picker.pick_skill(3));
            let hd_dir = &picker.catalogue().unwrap().tables.hd_dirs[monster];
            assert_eq!(hd_dir, "duriel");
            let rig = crate::bestiary_view::load_preview_actor(
                &repo,
                hd_dir,
                None,
                None,
                &wgpu::Limits::default(),
            )
            .unwrap();
            let cast = Cast::load(&repo, &*read, monster, 3, &rig.entity_path, &rig.set).unwrap();
            assert_eq!(
                (cast.contact, cast.overlay_duration, cast.distance()),
                (7. / 25., 45. / 25., 6.)
            );
            let anim = read_animdata(&read(ANIMDATA).unwrap(), "DUA2HTH").unwrap();
            assert_eq!(anim.events, vec![(8, 1)]); // ordinary A2 uses a later marker
            assert_eq!(cast.pose(0.).0, "attack2");
            assert_eq!(cast.pose(f64::from(cast.duration) + 0.1).0, "neutral");
            assert_eq!(cast.pose(cast.period).0, "attack2");
            let target = PreviewTarget {
                position_hd: [0., 0., cast.distance()],
                size: 2,
                alive: true,
                hostile: true,
                attackable: true,
            };
            let mut oracle = D2Seed::for_unit(1, 97);
            let mut seed = oracle;
            let mut hits = 0;
            for _ in 0..100 {
                let expected = roll_to_hit(&mut oracle, cast.melee.chance);
                assert_eq!(cast.melee.hit(&mut seed, [0.; 3], target), expected);
                hits += u32::from(expected);
            }
            assert!((1..100).contains(&hits));
            for t in [
                PreviewTarget {
                    attackable: false,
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
                    position_hd: [0., 0., 100.],
                    ..target
                },
            ] {
                assert!(!cast.melee.hit(&mut seed, [0.; 3], t));
            }
            let mut play = Playback::new(&cast, 1).unwrap();
            let (mut contacts, mut visible) = (Vec::new(), 0);
            for n in 0..=(cast.period * 2. * 60.).ceil() as usize {
                let t = n as f64 / 60.;
                let draw = play
                    .advance(
                        &cast,
                        t,
                        [0.; 3],
                        target,
                        None,
                        [0., 0., -1.],
                        &view,
                        |at| contacts.push(at),
                    )
                    .unwrap();
                visible += draw.len();
                if !draw.is_empty() {
                    assert_eq!(play.stream.instances[&1].key, cast.overlay.program);
                }
                play.advance(
                    &cast,
                    t,
                    [0.; 3],
                    target,
                    None,
                    [0., 0., -1.],
                    &view,
                    |_| panic!("duplicate contact"),
                )
                .unwrap();
                if n == 0 {
                    assert!(play.live.is_none());
                }
            }
            assert!(!contacts.is_empty() && visible > 0);
            assert!(
                contacts
                    .iter()
                    .all(|t| (*t - cast.contact).rem_euclid(cast.period) < 1e-8)
            );
            assert!(play.live.is_none());
            assert!(Playback::new(&cast, 2).unwrap().live.is_none());
            println!(
                "BE5 {monster} Smite97 in slot3 rank7: contact {:?}, hit chance {}, {visible} stun records, returned to neutral",
                contacts, cast.melee.chance
            );
        }
    }
}
