//! Installed Mephisto Blizzard field. Use the gameplay selector, child effects and server footprints.
use super::{
    Cast, ParticleDraw, M4, MissilePlan, MissileRow, PreviewTarget, Program, Resources, SkullCue,
    ParticleStreamer,
};
use d2r_game::missile_collision::{cell_of, world_to_q16};
use d2r_game::skills::Tsv;
use d2r_render::map_particles::{
    cast::{AFTER_RANGE_CAP_S, CastFx, Read, Release},
    castapi::{CastInput, EffectUnit, blizzard as source, units::Target},
};
use std::path::Path;

pub(super) struct Blizzard {
    pub(super) source: source::BlizzardPlan,
    pub(super) overlay: d2r_render::map_particles::cast::CasterPlan,
    pub(super) overlay_clock: OverlayClock,
    alternate: MissilePlan,
    impact_sound: String,
    travel_sound: String,
}
impl Blizzard {
    pub(super) fn load(read: Read<'_>, missiles: &Tsv) -> Result<Self, String> {
        let source = source::blizzard_plan(read)?;
        let overlay = source.caster.clone().ok_or("missing Blizzard caster overlay")?;
        let overlay_clock = overlay_clock(read, &overlay.overlay)?;
        let first = source.children.first().ok_or("Blizzard has no child")?;
        let alternate = source
            .children
            .iter()
            .find(|u| u.program != first.program)
            .ok_or("no round Blizzard shard")?;
        let row =
            MissileRow::find(missiles, &first.missile).ok_or("missing Blizzard shard audio")?;
        let alternate = source::row_plan(alternate);
        Ok(Self {
            source,
            overlay,
            overlay_clock,
            alternate,
            impact_sound: row.hit_sound,
            travel_sound: row.travel_sound,
        })
    }
    pub(super) fn primary(&self) -> MissilePlan {
        source::row_plan(&self.source.children[0])
    }
    pub(super) fn impact(&self) -> MissilePlan {
        source::row_plan(self.source.impact())
    }
    pub(super) fn alternate(&self, repo: &Path) -> Result<Program, String> {
        Program::load_gameplay_missile(repo, "bestiary-mephisto", "blizzard-round", &self.alternate)
    }
    pub(super) fn field_life(&self) -> f64 {
        f64::from(self.source.field.ticks) / 25.
    }
    pub(super) fn end(&self) -> f64 {
        let field = &self.source.field;
        f64::from(
            field.ticks - field.interval + field.landing_ticks + self.source.impact().range as u32,
        ) / 25.
    }
    fn schedule(
        &self,
        cast: &Cast,
        origin: [f32; 3],
        target: PreviewTarget,
    ) -> Result<Schedule, String> {
        let mut field = self.source.clone();
        let xy = cell_of(world_to_q16(target.position_hd[0], target.position_hd[2]));
        let from = cell_of(world_to_q16(origin[0], origin[2]));
        // ClientDo28 verifies a maximum squared classic cell distance of 10000.
        // The host has already fitted the fixed receiver to a walkable stage point.
        if (i128::from(xy[0]) - i128::from(from[0])).pow(2)
            + (i128::from(xy[1]) - i128::from(from[1])).pow(2)
            > 10_000
        {
            return Ok(Schedule {
                units: Vec::new(),
                contacts: Vec::new(),
            });
        }
        field.field.centre = [xy[0] as i32, xy[1] as i32];
        let ctx = CastInput {
            origin,
            target: target.position_hd,
            facing: [0., 0., 1.],
            release: Release {
                time: cast.launch as f32,
                bone: String::new(),
                offset: [0.; 3],
            },
            release_rel: None,
            clip: cast.clip.clone(),
            clip_s: cast.duration,
            caster: None,
            grid: None,
        };
        let units = source::units(&field, &ctx)?;
        let target_units = Target {
            id: 1,
            pos: target.position_hd,
            size: target.size,
            hp: 1,
        };
        let contacts = source::shards(&field, &ctx)
            .into_iter()
            .filter(|shard| {
                target.attackable
                    && target.alive
                    && target.hostile
                    && !source::shard_targets(shard, std::slice::from_ref(&target_units))
                        .is_empty()
            })
            .map(|shard| f64::from(shard.frame) / 25.)
            .collect();
        Ok(Schedule { units, contacts })
    }
}
use super::super::overlay_clock::{OverlayClock, overlay_clock};

pub(super) const OVERLAY_INSTANCE: u64 = u64::MAX;
struct Schedule {
    units: Vec<EffectUnit>,
    contacts: Vec<f64>,
}
#[derive(Default)]
pub(super) struct Playback {
    schedule: Option<Schedule>,
    pub(super) overlay: Option<super::Live>,
    pub(super) active: Vec<(f64, u64, CastFx)>,
}
impl Playback {
    pub(super) fn finished(&self, local: f64, field_end: f64) -> bool {
        self.schedule.as_ref().is_some_and(|s| local >= field_end
            && s.units.iter().all(|u| local >= f64::from(u.delay_s))
            && s.contacts.iter().all(|at| local >= *at))
            && self.active.is_empty() && self.overlay.is_none()
    }


    pub(super) fn advance(
        &mut self,
        blizzard: &Blizzard,
        cast: &Cast,
        res: &Resources,
        origin: [f32; 3],
        target: PreviewTarget,
        cycle: u64,
        start: f64,
        prev: f64,
        elapsed: f64,
        view: &M4,
        stream: &mut ParticleStreamer,
        draws: &mut Vec<ParticleDraw>,
        mut cue: impl FnMut(SkullCue<'_>),
    ) -> Result<(), String> {
        if self.schedule.is_none() || (prev < start && start <= elapsed) {
            self.schedule = Some(blizzard.schedule(cast, origin, target)?);
        }
        let schedule = self.schedule.as_ref().unwrap();
        let cross = |at| prev < at && at <= elapsed;
        let program = res.blizzard_overlay.as_ref().ok_or("Blizzard overlay not prepared")?;
        if cross(start) {
            use d2r_particles::pvm::{InstanceConfig, SeedPolicy, SlotRule, set::root_word_policy};
            let config = InstanceConfig {
                seed: SeedPolicy::Native { root_word: root_word_policy(&blizzard.overlay.program, cycle) },
                slot_rule: SlotRule::Native, effect_id: 1 + (cycle % 1_000_000) as i32, native_axes: true,
                ..Default::default()
            };
            let instance = d2r_render::map_particles::cast::new_instance(program.effect.program.clone(), config)
                .map_err(|e| e.0)?;
            self.overlay = Some(super::Live::from_source_instance(instance, start));
        }
        if let Some(live) = &mut self.overlay {
            let delta = glam::Vec3::new(target.position_hd[0]-origin[0], 0., target.position_hd[2]-origin[2]);
            let facing = delta.try_normalize().unwrap_or(glam::Vec3::Z);
            let rotation = d2r_render::map_particles::diablo::heading_quat(facing.to_array());
            let stop_frame = blizzard.overlay_clock.updates(60);
            live.tick(program, elapsed, origin, view, |inst, _| {
                inst.set_owner_pose(blizzard.overlay.offset, rotation);
                if inst.frame >= stop_frame { inst.stop_effect(); }
            })?;
            if live.inst.stopped_and_drained() {
                self.overlay = None;
            } else {
                live.draw(program, OVERLAY_INSTANCE, origin, stream, draws)?;
            }
        }
        let count = schedule.units.len() as u64;
        if count == 0 {
            return Ok(());
        }
        {
            let token = cycle * (count + 1);
            let release = start + cast.launch;
            let stop = release + blizzard.field_life();
            if cross(release) && elapsed < stop {
                cue(SkullCue::Launch {
                    cycle: token,
                    name: &cast.row.travel_sound,
                    at: target.position_hd,
                });
            }
            if cross(stop) {
                cue(SkullCue::Contact {
                    cycle: token,
                    at: target.position_hd,
                    hit_sound: None,
                    receiver_hit: None,
                });
            }
            for &time in &schedule.contacts {
                if cross(start + time) {
                    cue(SkullCue::ReceiverHit(start + time));
                }
            }
            for (i, unit) in schedule.units.iter().enumerate() {
                let born = start + f64::from(unit.delay_s);
                let impact = unit.program == cast.hit.program;
                let lane = token + i as u64 + 1;
                if !impact {
                    let stop = born + f64::from(unit.life_s);
                    if cross(born) && elapsed < stop {
                        cue(SkullCue::Launch {
                            cycle: lane,
                            name: &blizzard.travel_sound,
                            at: unit.anchor,
                        });
                    }
                    if cross(stop) {
                        cue(SkullCue::Contact {
                            cycle: lane,
                            at: unit.anchor,
                            hit_sound: Some(&blizzard.impact_sound),
                            receiver_hit: None,
                        });
                    }
                }
                if !cross(born) || elapsed > born + f64::from(unit.life_s + AFTER_RANGE_CAP_S) {
                    continue;
                }
                let program = if impact {
                    &res.hit
                } else if unit.program == cast.flight.program {
                    &res.flight
                } else {
                    res.blizzard_round
                        .as_ref()
                        .filter(|p| p.effect.effect.key == unit.program)
                        .ok_or("unknown Blizzard child program")?
                };
                let mut unit = unit.clone();
                unit.delay_s = 0.;
                let release = Release {
                    time: 0.,
                    bone: String::new(),
                    offset: [0.; 3],
                };
                let fx = CastFx::from_bound_unit(
                    program.effect.clone(),
                    unit,
                    &release,
                    None,
                    i,
                    count as usize,
                    false,
                )
                .map_err(|e| e.to_string())?;
                self.active
                    .push((born, 3 * lane + if impact { 2 } else { 1 }, fx));
            }
        }
        for (born, serial, fx) in &mut self.active {
            let due = ((elapsed - *born) * 60. + 1e-5).floor() as usize + 1;
            while fx.report.live_ticks < due && !fx.report.finished {
                let before = fx.report.live_ticks;
                fx.step_at(view, *born + before as f64 / 60.)
                    .map_err(|e| e.to_string())?;
                if fx.report.live_ticks == before {
                    break;
                }
            }
            if fx.report.finished {
                continue;
            }
            for (mut inst, frames) in fx.draw(&stream.catalogue).unwrap_or_default() {
                inst.serial = *serial;
                stream.instances.insert(*serial, inst);
                draws.extend(frames.into_iter().map(|(record, data)| ParticleDraw {
                    instance: *serial,
                    record,
                    frame: fx.report.live_ticks,
                    data: Some(data),
                }));
            }
        }
        self.active.retain(|(_, _, fx)| !fx.report.finished);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    #[ignore = "requires installed game and ordinary Bestiary picker"]
    fn installed_mephisto_blizzard_field_contacts_and_teardown() {
        let (repo, mut picker, actor) = super::super::tests::fixture();
        let read = picker.reader.clone().unwrap();
        let world = glam::Mat4::IDENTITY.to_cols_array();
        let target = PreviewTarget {
            position_hd: [0., 0., 14.],
            size: 2,
            alive: true,
            hostile: true,
            attackable: true,
        };
        for owner in ["mephisto", "ubermephisto"] {
            assert!(picker.select_by_name(owner) && picker.pick_skill(6));
            let cast = Cast::load(&*read, owner, 59, &actor.entity_path, &actor.set).unwrap();
            assert_eq!(
                (cast.clip.as_str(), cast.launch, cast.row.id, cast.row.range),
                ("attack2", 0.4, 158, 100)
            );
            let field = cast.blizzard.as_ref().unwrap();
            assert_eq!(
                (
                    field.source.field.ids,
                    field.source.field.interval,
                    field.source.field.radius,
                    field.source.field.landing_ticks
                ),
                ((159, 162), 4, 7, 24)
            );
            assert_eq!(field.overlay.overlay, "ice_cast_3");
            assert_eq!((field.overlay_clock.updates(25), field.overlay_clock.updates(60)), (16, 39));
            assert!(!field.overlay.hard_kill_on_destroy);
            let normal = field.schedule(&cast, [0.; 3], target).unwrap();
            assert_eq!(normal.units.len(), 50);
            let far = field
                .schedule(
                    &cast,
                    [0.; 3],
                    PreviewTarget {
                        position_hd: [400., 0., 100.],
                        ..target
                    },
                )
                .unwrap();
            assert!(far.units.is_empty() && far.contacts.is_empty());
            assert!(!normal.contacts.is_empty());
            for invalid in [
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
                let excluded = field.schedule(&cast, [0.; 3], invalid).unwrap();
                assert!(excluded.contacts.is_empty());
                assert!(
                    normal
                        .units
                        .iter()
                        .zip(excluded.units)
                        .all(|(a, b)| a.anchor == b.anchor && a.delay_s == b.delay_s)
                );
            }
            let mut shapes = BTreeSet::new();
            for (i, pair) in normal.units.chunks_exact(2).enumerate() {
                assert_eq!(pair[0].anchor, pair[1].anchor);
                assert!((pair[0].delay_s - (0.4 + i as f32 * 4. / 25.)).abs() < 1e-5);
                assert!((pair[1].delay_s - pair[0].delay_s - 24. / 25.).abs() < 1e-5);
                assert_eq!(pair[1].program, cast.hit.program);
                shapes.insert(&pair[0].program);
            }
            assert_eq!(shapes.len(), 2);
            let res = Resources::load(&repo, &cast, &actor.set).unwrap();
            let mut play = super::super::Playback::new(&res).unwrap();
            let mut voices = BTreeSet::new();
            let mut stops = BTreeSet::new();
            let mut reactions = Vec::new();
            let mut impacts = 0;
            let mut starts = 0;
            let mut drawn = BTreeSet::new();
            let mut t = 0.;
            let mut n = 0;
            let end = 45.;
            let mut starts_at = [0.; 2];
            loop {
                let (cycle, start) = play.repeat.sample(t, cast.ready_s);
                if cycle == 2 { break; }
                starts_at[cycle as usize] = start;
                let pose = actor
                    .set
                    .pose_matrices(&cast.clip, cast.pose_seconds(play.repeat, t))
                    .unwrap();
                let draws = play
                    .advance(
                        &cast,
                        &res,
                        &world,
                        &pose.skin,
                        t,
                        target,
                        &world,
                        |event| match event {
                            SkullCue::Launch { cycle, name, .. } => {
                                assert_eq!(name, "sorceress_blizzard_loop");
                                assert!(voices.insert(cycle));
                            }
                            SkullCue::ReceiverHit(at) => reactions.push(at),
                            SkullCue::Contact {
                                cycle,
                                hit_sound,
                                receiver_hit,
                                ..
                            } => {
                                assert!(stops.insert(cycle));
                                assert!(receiver_hit.is_none());
                                if let Some(sound) = hit_sound {
                                    assert_eq!(sound, "sorceress_blizzard_impact_1");
                                    impacts += 1;
                                }
                            }
                            SkullCue::Follow { .. } => {}
                        },
                        |name, _| {
                            assert_eq!(name, "sorceress_cast_cold");
                            starts += 1;
                        },
                    )
                    .unwrap();
                for d in draws {
                    drawn.insert(play.stream.instances[&d.instance].key.clone());
                }
                let phase = t - start;
                if phase < 0.60 {
                    assert!(!play.blizzard.overlay.as_ref().unwrap().inst.is_stopped());
                } else if phase >= 0.68 {
                    assert!(play.blizzard.overlay.as_ref().is_none_or(|fx| fx.inst.is_stopped()));
                }
                if t >= end {
                    break;
                }
                t = (t + [0.051, 0.103, 0.137][n % 3]).min(end);
                n += 1;
            }
            let expected: Vec<_> = (0..2)
                .flat_map(|i| {
                    normal
                        .contacts
                        .iter()
                        .map(move |v| starts_at[i] + v)
                })
                .collect();
            assert_eq!(reactions, expected);
            assert_eq!(voices, stops);
            assert_eq!((starts, voices.len(), impacts), (2, 52, 50));
            for prog in [
                &cast.flight.program,
                &field.alternate.program,
                &field.overlay.program,
                &cast.hit.program,
            ] {
                assert!(drawn.contains(prog), "missing {prog} from {drawn:?}");
            }
            assert!(drawn.contains(&res.arms.as_ref().unwrap().effect().key));
            drop(play);
            let fresh = super::super::Playback::new(&res).unwrap();
            assert!(
                fresh.blizzard.active.is_empty()
                    && fresh.blizzard.schedule.is_none()
                    && fresh.blizzard.overlay.is_none()
                    && fresh.arms.is_none()
            );
            println!(
                "BE5 {owner} Blizzard59 two casts: 50 falling shards, 50 ground impacts, {reactions:?} admitted server contacts, 52 travel voices paired, original A2 arms and 3 field programs"
            );
        }
    }
}
