//! Stationary Diablo casts in the Bestiary. Roots, targets and effects belong to the selection.
use std::{collections::BTreeMap, sync::Arc};

use super::{MONSTATS, SKILLS_TXT, cell, find, installed_state_machine, skull::PreviewTarget};
use d2r_game::{missile_collision::MissileRow, skills::Tsv};
use d2r_render::{
    map_actor::{ActorSet, StepLength},
    map_avatar::{skill_clip, skill_sequence},
    map_particles::{
        M4,
        cast::{
            Creation, MISSILES_JSON, MISSILES_TXT, MissilePlan, Read, Release, int, json_of, tsv_rows,
        },
        castapi::{
            self as api, CastInput, EffectUnit, diabclip as clips, diablight as light, diabprison as prison,
            diabskills as classic, diabwall as storm, firewall as wall,
        },
        diablo::{self as ring, CLASSIC_HZ},
    },
};

#[path = "bestiary_diablo_fx.rs"]
mod fx;
#[doc(hidden)]
pub use fx::baal_checks;
#[path = "bestiary_baal_nova.rs"]
mod baal;
#[path = "bestiary_baal_inferno.rs"]
mod baal_inferno;
#[path = "bestiary_diablogeddon.rs"]
mod geddon;
#[path = "bestiary_vampire_firewall.rs"]
mod vampire_firewall;
use super::channel_loop::{ChannelEdge, ChannelLoop};
pub(in crate::bestiary_view) use fx::{DiabloCue, DiabloPreview, DiabloResources};

pub(in crate::bestiary_view) fn slot(monster: &str, id: u16) -> Option<u8> {
    if baal::supports(monster, id) { return Some(1); }
    if baal_inferno::supports(monster, id) { return Some(2); }
    if let Some(slot) = vampire_firewall::slot(monster, id) { return Some(slot); }
    if !matches!(monster, "diablo" | "diabloclone" | "uberdiablo") {
        return None;
    }
    match id {
        193 => Some(1),
        194 => Some(2),
        195 => Some(3),
        197 => Some(4),
        188 => Some(6),
        199 => Some(7),
        349 if monster != "diablo" => Some(8),
        _ => None,
    }
}

enum Route {
    Hose { clock: ChannelLoop, cadence: u32 },
    Cold { release_hand: [f32; 3] },
    Geddon(geddon::Geddon),
    Ring,
    BaalNova(baal::Nova),
    BaalInferno(baal_inferno::Inferno),
    Storm(storm::DiabWallTables),
    Wall(wall::FireWallTables),
    VampireWall(wall::FireWallTables, Option<vampire_firewall::PulseSpec>),
    Prison(Arc<Vec<prison::PrisonKind>>),
}

pub(in crate::bestiary_view) struct DiabloCast {
    plan: MissilePlan,
    route: Route,
    steps: Vec<clips::Step>,
    timelines: BTreeMap<String, (Vec<clips::ClipFx>, f32)>,
    rows: BTreeMap<String, MissileRow>,
    start_sound: String,
    compounds: BTreeMap<String, i32>,
    release: u32,
    period: u32,
    neutral_s: f32,
    placement_reach_hd: f32,
    placement: std::sync::Mutex<Option<([u32; 8], f32)>>,
}

impl DiabloCast {
    pub(in crate::bestiary_view) fn load(
        read: Read,
        monster: &str,
        id: u16,
        entity: &str,
        actor: &ActorSet,
    ) -> Result<Self, String> {
        if baal::supports(monster, id) { return baal::load(read, monster, entity, actor); }
        if baal_inferno::supports(monster, id) { return baal_inferno::load(read, monster, entity, actor); }
        if vampire_firewall::slot(monster, id).is_some() { return vampire_firewall::load(read, monster, entity, actor); }
        let slot = slot(monster, id).ok_or("no stationary Diablo slot")?;
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let monsters = tsv_rows(&read(MONSTATS)?);
        let profile = find(&monsters, "Id", monster).ok_or("missing Diablo family monstats")?;
        let name = cell(profile, &format!("Skill{slot}"));
        let mode = cell(profile, &format!("Sk{slot}mode"));
        let level = int(profile, &format!("Sk{slot}lvl")).ok_or("missing Diablo slot level")?;
        let skill = find(&skills, "skill", name)
            .filter(|r| int(r, "*Id") == Some(i32::from(id)))
            .ok_or_else(|| format!("{monster} slot {slot} skill identity differs from {id}"))?;
        let states = json_of(read, &installed_state_machine(read, entity)?)?;
        let (_, clip) = skill_clip(&states, u32::from(id), mode)?;
        let source = json_of(read, clips::TIMELINES)?;
        let cof = classic::diablo_cof(mode).ok_or("no Diablo action mode")?;
        let animdata = read(classic::ANIMDATA)?;
        let release = if monster == "diablo" && id == 195 {
            d2r_render::map_avatar::diablo_timing::stock_fire_nova_client_tick(&animdata, mode)?
        } else {
            let anim = classic::read_animdata(&animdata, &cof)?;
            anim.events.first()
                .and_then(|(frame, _)| classic::event_tick(*frame, anim.speed))
                .ok_or_else(|| format!("{cof} has no release"))?
        };
        let missile_bytes = read(MISSILES_TXT)?;
        let missiles = Tsv::parse(&missile_bytes);
        let hose = MissileRow::find(&missiles, "diablight").ok_or("missing original DiabLight reach")?;
        let slowest = hose.vel + light::CLIENT_VEL_JITTER.iter().copied().min().unwrap_or(0);
        let placement_reach_hd = ring::classic_subtiles_per_frame(slowest) * wall::WORLD_PER_SUBTILE * hose.range as f32;
        let clip_s = actor.duration(&clip).map_err(|e| e.to_string())?;
        let mut steps = vec![clips::Step {
            clip: clip.clone(),
            start: 0.,
            length: clip_s,
            clip_s,
        }];
        let mut period = (clip_s * CLASSIC_HZ).ceil() as u32;
        let skill_id = u32::from(id);
        let avatar_plan = || api::plan_of(read, skill_id);
        let (route, plan) = match id {
            193 => {
                let (timing, _) = light::tables(read)?;
                let plan = avatar_plan()?;
                let (seq, _) = skill_sequence(&states, &source, skill, skill_id, &clip)?.ok_or("no DiabLight loop")?;
                let [opening, holding] = seq.as_slice() else {
                    return Err("unexpected Diablo hose steps".into());
                };
                let StepLength::Seconds(cut) = opening.length else {
                    return Err("no clip transition time".into());
                };
                let loop_s = actor.duration(&holding.clip).map_err(|e| e.to_string())?;
                let clock = ChannelLoop::new();
                let stop = clock
                    .transitions(None, u64::MAX)
                    .find(|(_, e)| *e == ChannelEdge::Release)
                    .unwrap()
                    .0 as u32
                    + release;
                period = clock.transitions(None, u64::MAX).nth(2).unwrap().0 as u32;
                steps[0].length = cut;
                steps.push(clips::Step {
                    clip: holding.clip.clone(),
                    start: cut,
                    length: stop as f32 / CLASSIC_HZ - cut,
                    clip_s: loop_s,
                });
                (
                    Route::Hose {
                        clock,
                        cadence: timing.every,
                    },
                    plan,
                )
            }
            194 => {
                let (events, _) = clips::clip_fx(&source, &clip)?;
                let hand = events.iter().find(|e| e.kind == "SpawnVFX").ok_or("missing cold hand event")?;
                let bone = actor.bone_index(&hand.bone).ok_or("missing cold hand socket")?;
                let pose = actor.pose_matrices(&clip, release as f32 / CLASSIC_HZ).map_err(|e| e.to_string())?;
                let socket = &pose.world[bone];
                (Route::Cold { release_hand: [socket[12], socket[13], socket[14]] }, avatar_plan()?)
            }
            195 => {
                if int(skill, "srvdofunc") != Some(22) {
                    return Err("unexpected DiabFire creation".into());
                }
                let missile = cell(skill, "srvmissilea");
                let row = MissileRow::find(&missiles, missile).ok_or("no DiabFire missile row")?;
                let (entity, program, offset) = wall::source_program(read, &json_of(read, MISSILES_JSON)?, missile, name)?;
                if program != ring::FLAME_KEY {
                    return Err(format!("unexpected DiabFire program {program}"));
                }
                let mut plan = clips::clip_plan(skill_id, name, &program, clip_s);
                plan.creation = Creation::Ring;
                plan.missile = missile.into();
                plan.entity = entity;
                plan.offset = offset;
                plan.range_frames = row.range as f32;
                plan.vel = row.vel;
                plan.speed_world_per_s = ring::classic_subtiles_per_frame(row.vel) * 2. * CLASSIC_HZ;
                period = period.max(release + row.range as u32 + 1);
                (Route::Ring, plan)
            }
            197 => {
                let (mut tables, _) = storm::tables(read)?;
                tables.level = level;
                tables.count = storm::count_expr(cell(skill, "calc1"), level)?;
                period = period.max(release + tables.lifetime + tables.flame_range as u32 + 1);
                (Route::Storm(tables), avatar_plan()?)
            }
            188 => {
                let (tables, _) = wall::tables(read, skill_id, name)?;
                period = period.max(release + tables.maker_range as u32 + tables.flame_range as u32 + 1);
                (Route::Wall(tables), avatar_plan()?)
            }
            199 => {
                let plan = avatar_plan()?;
                (Route::Prison(prison::prison_kinds(read)?), plan)
            }
            349 => {
                let (storm, plan) = geddon::Geddon::load(read, skill, level, &clip)?;
                let last_tail = plan.subs[..2].iter().map(|s| s.plan.range_frames as u32).max().unwrap();
                period = period.max(release + storm.duration + plan.range_frames as u32 + last_tail);
                (Route::Geddon(storm), plan)
            }
            _ => unreachable!(),
        };
        let timelines = steps
            .iter()
            .map(|s| Ok((s.clip.clone(), clips::clip_fx(&source, &s.clip)?)))
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        let rows: BTreeMap<String, MissileRow> = plan
            .all()
            .into_iter()
            .filter_map(|p| MissileRow::find(&missiles, &p.missile).map(|r| (p.program.clone(), r)))
            .collect();
        let sounds = Tsv::parse(&read("data/global/excel/sounds.txt")?);
        let mut compounds = BTreeMap::new();
        for reference in rows
            .values()
            .flat_map(|r| [&r.travel_sound, &r.hit_sound])
            .filter(|s| !s.is_empty())
        {
            let sound = sounds
                .rows
                .iter()
                .find(|r| sounds.get(r, "Sound").eq_ignore_ascii_case(reference))
                .ok_or_else(|| format!("missing original sound {reference}"))?;
            compounds.insert(reference.clone(), sounds.get(sound, "Compound").parse().unwrap_or(0));
        }
        Ok(Self {
            route,
            steps,
            timelines,
            plan,
            rows,
            compounds,
            start_sound: cell(skill, "stsound").into(),
            release,
            period,
            neutral_s: actor.duration("neutral").map_err(|e| e.to_string())?,
            placement_reach_hd,
            placement: Default::default(),
        })
    }

    /// A presentation distance for outgoing missiles. The hand/mesh offsets are visual sockets;
    /// the gameplay missile starts at the cast root. Keep both the root and the drawn stance in the calculation.
    pub(in crate::bestiary_view) fn receiver_distance(&self, root: [f32; 3], feet: [f32; 3], heading: [f32; 2], size: u8, default_hd: f32) -> f32 {
        use d2r_game::missile_unit_hit::footprints_touch;
        if !matches!(self.route, Route::Hose { .. } | Route::Ring | Route::BaalNova(_) | Route::Storm(_)) { return default_hd; }
        let key = [root[0].to_bits(), root[2].to_bits(), feet[0].to_bits(), feet[2].to_bits(), heading[0].to_bits(), heading[1].to_bits(), u32::from(size), default_hd.to_bits()];
        let mut previous = self.placement.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((saved, distance)) = *previous && saved == key { return distance; }
        let cell = |p: [f32; 3]| wall::cell_of(p).map(i64::from);
        let from = cell(root);
        let unit = wall::WORLD_PER_SUBTILE;
        // Place the target two thirds of the way along the shortest hose so the three travelling
        // casts share a readable opening composition. Keep the full installed projectile range.
        let far = ((self.placement_reach_hd * (2. / 3.)) / unit).floor() as i32;
        let row = &self.rows[&self.plan.program];
        let distance = (1..=far).rev().find_map(|steps| {
            let distance = steps as f32 * unit;
            let target = [feet[0] + distance * heading[0], feet[1], feet[2] + distance * heading[1]];
            let to = cell(target);
            let hit = |at| footprints_touch(row.size, at, size, to);
            let reaches = match &self.route {
                Route::Storm(t) => (0..t.count).any(|i| {
                    let maker = storm::maker(i, from.map(|c| c as i32), to.map(|c| c as i32), t.lifetime, t.maker_vel);
                    storm::children(&maker).iter().any(|(_, p)| hit(p.map(|c| c.div_euclid(65536))))
                }),
                Route::Ring | Route::BaalNova(_) => (0..ring::RING_X.len()).any(|i| {
                    let dir = ring::ring_dir(i);
                    (1..=row.range).any(|tick| {
                        let travel = self.plan.speed_world_per_s * tick as f32 / CLASSIC_HZ;
                        hit(cell([root[0] + travel * dir[0], root[1], root[2] + travel * dir[2]]))
                    })
                }),
                _ => (target[0] - root[0]).hypot(target[2] - root[2]) <= self.placement_reach_hd,
            };
            reaches.then_some(distance)
        }).unwrap_or(default_hd);
        *previous = Some((key, distance));
        distance
    }

    pub(in crate::bestiary_view) fn render_label(&self) -> &'static str {
        match self.route {
            Route::BaalNova(_) => "Baal Nova",
            Route::BaalInferno(_) => "Baal Inferno",
            Route::VampireWall(..) => "VampireFirewall",
            _ => "Diablo skill",
        }
    }

    fn sound_compound(&self, name: &str) -> i32 {
        self.compounds.get(name).copied().unwrap_or(0)
    }

    pub(in crate::bestiary_view) fn touch_socket(&self, world: &M4) -> Option<[f32; 3]> {
        let Route::Cold { release_hand } = &self.route else { return None };
        Some(super::super::transform_point(*release_hand, world))
    }

    pub(in crate::bestiary_view) fn clip(&self) -> &str {
        &self.steps[0].clip
    }

    pub(in crate::bestiary_view) fn pose(&self, elapsed: f64) -> (&str, f32) {
        self.local_pose(elapsed.rem_euclid(f64::from(self.period) / 25.))
    }

    fn completion_driven(&self) -> bool {
        matches!(self.route, Route::Cold { .. } | Route::Ring | Route::Storm(_) | Route::Wall(_) | Route::VampireWall(..) | Route::Geddon(_))
    }

    fn local_pose(&self, local: f64) -> (&str, f32) {
        let t = local as f32;
        for step in &self.steps {
            if t < step.start + step.length {
                return (&step.clip, step.local(t));
            }
        }
        let last = self.steps.last().unwrap();
        ("neutral", (t - last.start - last.length).rem_euclid(self.neutral_s))
    }

    pub(in crate::bestiary_view) fn prison_kinds(&self) -> &[prison::PrisonKind] {
        match &self.route {
            Route::Prison(k) => k.as_slice(),
            _ => &[],
        }
    }

    /// One cast's units toward a receiver six subtile cells ahead.
    pub(in crate::bestiary_view) fn cpu_units(&self, actor: &ActorSet, world: &M4, res: &DiabloResources)
        -> Result<super::super::monster_fx_seam::WallRun, String>
    {
        let heading = super::skull::PreviewAim::actor_forward(world)?;
        let reach = 6. * wall::WORLD_PER_SUBTILE;
        let target = PreviewTarget { position_hd: [world[12] + reach * heading[0], world[13], world[14] + reach * heading[1]],
            size: 2, alive: true, hostile: true, attackable: true };
        let (units, _) = self.units(actor, world, heading, &target)?;
        Ok(super::super::monster_fx_seam::WallRun {
            label: self.render_label().into(),
            clip: self.clip().into(),
            release_s: self.release as f32 / CLASSIC_HZ,
            programs: res.program_keys(),
            pulse_peak: res.pulse_peak(self, actor, world)?,
            flame_life_s: self.plan.range_s(),
            policies: units.iter().flat_map(|u| u.policies.iter().cloned()).collect(),
            units: units.into_iter().map(|u| (u.label, u.program, u.delay_s, u.anchor)).collect(),
        })
    }

    fn units(
        &self,
        actor: &ActorSet,
        world: &M4,
        heading: [f32; 2],
        target: &PreviewTarget,
    ) -> Result<(Vec<EffectUnit>, Vec<Arc<prison::PrisonTrack>>), String> {
        let origin = [world[12], world[13], world[14]];
        let [dx, dz] = [target.position_hd[0] - origin[0], target.position_hd[2] - origin[2]];
        let dist = dx.hypot(dz);
        let facing = if dist > f32::EPSILON {
            [dx / dist, 0., dz / dist]
        } else {
            [heading[0], 0., heading[1]]
        };
        let ctx = CastInput {
            origin,
            target: target.position_hd,
            facing,
            release: Release {
                time: self.release as f32 / CLASSIC_HZ,
                bone: String::new(),
                offset: [0.; 3],
            },
            release_rel: None,
            clip: self.clip().into(),
            clip_s: self.steps[0].clip_s,
            caster: None,
            grid: None,
        };
        let mut prisons = Vec::new();
        let mut units = match &self.route {
            Route::Cold { .. } => vec![],
            Route::BaalInferno(field) => field.units(&self.plan, &ctx, actor, world)?,
            Route::Geddon(storm) => storm.units(&self.plan, &ctx),
            Route::Hose { clock, cadence } => {
                let mut seed = light::Seed::of_cast(&ctx);
                (0..)
                    .step_by(*cadence as usize)
                    .take_while(|&i| clock.sample(i).emitting)
                    .map(|i| {
                        let mut u = light::missile(&self.plan, &ctx, &mut seed);
                        u.delay_s = (self.release as u64 + i) as f32 / CLASSIC_HZ;
                        u
                    })
                    .collect()
            }
            Route::Ring | Route::BaalNova(_) => (0..ring::RING_X.len())
                .map(|i| {
                    let mut u = EffectUnit::missile(&self.plan, &ctx, origin, ring::ring_dir(i), 0.);
                    u.seed = Some(d2r_particles::pvm::set::root_word_policy(&u.program, i as u64));
                    u
                })
                .collect(),
            Route::Storm(t) => storm::spawn_diab_wall(&self.plan, &ctx, t),
            Route::VampireWall(t, _) => vampire_firewall::flames(&self.plan, &ctx, t),
            Route::Wall(t) => api::primefirewall::spawn_prime_wall(&self.plan, &ctx, t),
            Route::Prison(_) if !target.alive || !target.attackable => Vec::new(),
            Route::Prison(kinds) => {
                let (units, tracks, notes) = prison::prison_at_target(&self.plan, &ctx, kinds, 1, target.position_hd);
                if tracks.len() != prison::PRISON_FORMATION.len() {
                    return Err(format!("incomplete prison formation: {notes:?}"));
                }
                for note in notes {
                    eprintln!("Bestiary DiabPrison event withheld: {note}");
                }
                prisons = tracks;
                units
            }
        };
        if let Route::BaalNova(nova) = &self.route {
            units.push(nova.overlay(&ctx));
        }
        if self.timelines.values().any(|(events, _)| !events.is_empty()) {
            let capture = clips::capture_actor(
                self.plan.skill,
                actor,
                self.clip(),
                self.steps.clone(),
                *world,
                &self.timelines,
            );
            let (mut mounted, notes) = clips::clip_units_for_actor(&self.plan, &ctx, &self.timelines, Some(&capture));
            if let Some(reason) = notes.iter().find(|n| n.contains("WITHHELD")) {
                return Err(reason.clone());
            }
            if matches!(self.route, Route::VampireWall(..)) {
                for unit in &mut mounted {
                    // A zero-duration wrist event is a one-shot without a scheduled stop.
                    if unit.life_s == 0. && unit.program.eq_ignore_ascii_case(crate::bestiary_view::fx::vampire_cast::PROGRAM) {
                        unit.running_for_life = false;
                    }
                }
            }
            units.extend(mounted);
        }
        Ok((units, prisons))
    }
}
