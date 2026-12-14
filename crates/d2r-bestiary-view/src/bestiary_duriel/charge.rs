//! Straight targeted Charge on the open Bestiary floor (monster SrvSt31/SrvDo67).
use super::*;
use d2r_game::path::{self, PathGrid, PlayerWalk, UnitSize};
use d2r_render::map_avatar::HD_PER_S_PER_VELOCITY;

const PATH_CELLS: u32 = 20;
struct OpenFloor;
impl PathGrid for OpenFloor {
    fn mask(&self, _: [i32; 2]) -> u16 {
        0
    }
}

pub(in crate::bestiary_view) struct Source {
    stored_velocity: i64,
    cached_route: std::sync::Mutex<Option<([f32; 3], [f32; 3], u8, Arc<Route>)>>,
    strike: String,
    pub(super) walk_duration: f32,
}

pub(in crate::bestiary_view) struct Route {
    positions: Vec<[f32; 3]>,
    pub(super) contact_allowed: bool,
}
impl Route {
    pub(in crate::bestiary_view) fn arrival(&self) -> f64 {
        (self.positions.len() - 1) as f64 / 25.
    }
    fn position(&self, phase: f64) -> [f32; 3] {
        self.positions[((phase * 25.).floor() as usize).min(self.positions.len() - 1)]
    }
    pub(in crate::bestiary_view) fn end_offset(&self) -> [f32; 3] {
        let end = self.positions.last().unwrap();
        std::array::from_fn(|i| end[i] - self.positions[0][i])
    }
}

pub(in crate::bestiary_view) fn supports(monster: &str, id: u16, slot: u8) -> bool {
    matches!(monster, "duriel" | "uberduriel") && (id, slot) == (107, 1)
}

impl Source {
    pub(super) fn load_cast(
        repo: &Path,
        read: Read<'_>,
        monster: &str,
        entity: &str,
        actor: &ActorSet,
    ) -> Result<Cast, String> {
        let rows = tsv_rows(&read(MONSTATS)?);
        let m = find(&rows, "Id", monster).ok_or("missing Duriel")?;
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let skill = find(&skills, "skill", cell(m, "Skill1")).ok_or("missing Charge")?;
        if !supports(monster, 107, 1)
            || int(skill, "*Id") != Some(107)
            || cell(m, "Sk1mode") != "seq_durielcharge"
            || [
                int(skill, "srvstfunc"),
                int(skill, "srvdofunc"),
                int(skill, "cltstfunc"),
                int(skill, "cltdofunc"),
            ] != [Some(31), Some(67), Some(25), Some(37)]
            || cell(skill, "calc2").trim_matches('"') != "par1"
            || int(m, "Sk1lvl").unwrap_or(0) <= 0
        {
            return Err("unsupported Duriel Charge source".into());
        }
        let run = int(m, "Run")
            .filter(|n| *n > 0)
            .ok_or("missing Duriel run velocity")?;
        let bonus = int(skill, "Param1")
            .filter(|n| *n > 0)
            .ok_or("missing Charge velocity bonus")?;
        // The unmodified monster spawns with STAT_VELOCITYPERCENT 75. Charge adds calc2.
        let stored_velocity = (i64::from(run) << 8) * i64::from(75 + bonus) / 100;
        let sequence = tsv_rows(&read(MONSEQ_TXT)?);
        let seq: Vec<_> = sequence
            .iter()
            .filter(|r| cell(r, "sequence") == cell(m, "Sk1mode"))
            .collect();
        // The current server checks only the FIRST event byte while scanning the sequence.
        // Nonzero selects rewind frame 7. The first in-range call seeks to 8; the following
        // scheduled do callback publishes hit 0x70 and overlay 147. WL actions do not all hit.
        let resume = 8;
        if seq.first().and_then(|r| int(r, "event")) != Some(1)
            || seq.len() <= resume
            || !seq[..resume].iter().all(|r| cell(r, "mode") == "WL")
        {
            return Err("unexpected Charge rewind source".into());
        }
        let strike_mode = seq
            .last()
            .map(|r| cell(r, "mode"))
            .ok_or("missing Charge recovery")?;
        let action = seq[resume..]
            .iter()
            .position(|r| int(r, "event") == Some(1))
            .ok_or("missing post-stop Charge callback")?;
        let classic = read_animdata(
            &read(ANIMDATA)?,
            &format!("{}{}HTH", cell(m, "Code"), strike_mode),
        )?;
        let contact_delay = f64::from(
            event_tick(1 + action as u32, classic.speed).ok_or("invalid Charge speed")?,
        ) / 25.;
        let modes = tsv_rows(&read("data/global/excel/monmode.txt")?);
        let strike = find(&modes, "token", strike_mode)
            .map(|r| cell(r, "name").to_lowercase())
            .ok_or("missing Charge A2 mode")?;
        let clip = installed_skill_clip(read, entity, 107, "SQ")?;
        let seconds = |name: &str| actor.duration(name).map_err(|e| e.to_string());
        let (walk_duration, duration, idle) =
            (seconds(&clip)?, seconds(&strike)?, seconds("neutral")?);
        let (size, reach) = Melee::body(read, m)?;
        // The terminal monster branch sets SuccessfulHit directly.
        let melee = Melee {
            size,
            reach,
            chance: 100,
        };
        let overlays = tsv_rows(&read("data/global/excel/overlay.txt")?);
        let row = find(&overlays, "*ID", "147").ok_or("missing Charge contact overlay")?;
        let name = cell(row, "overlay");
        let overlay = d2r_render::classfx::named_overlay(read, name, &overlays)?;
        let life = super::super::overlay_clock::overlay_clock(read, name)?.owner_seconds();
        let program = Program::load_in(
            repo,
            "bestiary-duriel",
            name,
            "target",
            &overlay.program,
            super::super::effect_preview::Sim::Impact {
                active_s: life,
                offset: overlay.offset,
            },
        )?;
        let sources = sources(repo, &program)?;
        Ok(Cast {
            clip,
            duration,
            idle,
            period: f64::from(duration + idle)
                .max(contact_delay + f64::from(life + AFTER_RANGE_CAP_S + DT)),
            contact: contact_delay,
            overlay_duration: life,
            overlay,
            melee,
            impacts: impact_names(read, 0x70)?,
            sources,
            program,
            charge: Some(Self {
                stored_velocity,
                cached_route: Default::default(),
                strike,
                walk_duration,
            }),
        })
    }

    pub(super) fn route(
        &self,
        melee: &Melee,
        start: [f32; 3],
        goal: [f32; 3],
        size: u8,
    ) -> Arc<Route> {
        let mut cached = self.cached_route.lock().unwrap();
        if let Some((from, to, target_size, route)) = &*cached
            && (*from, *to, *target_size) == (start, goal, size)
        {
            return Arc::clone(route);
        }
        let route = Arc::new(self.plan(melee, start, goal, size));
        *cached = Some((start, goal, size, Arc::clone(&route)));
        route
    }
    pub(super) fn plan(&self, melee: &Melee, start: [f32; 3], goal: [f32; 3], size: u8) -> Route {
        let xz = |p: [f32; 3]| [p[0], p[2]];
        let from = path::cell_of(xz(start));
        let to = path::cell_of(xz(goal));
        let mut route = Route {
            positions: vec![start],
            contact_allowed: false,
        };
        if from
            .into_iter()
            .zip(to)
            .any(|(a, b)| a.abs_diff(b) > PATH_CELLS)
            || melee.in_range(start, goal, size, 0)
        {
            return route;
        }
        let pattern = UnitSize::from_size_x(melee.size as i32);
        let mask = path::mask::MONSTER_PATH;
        let path = path::player_path_masked(&OpenFloor, from, to, pattern, mask);
        let mut walker = PlayerWalk::astar_stop(path, pattern, mask);
        let step = self.stored_velocity as f32 / 256. * HD_PER_S_PER_VELOCITY / 25.;
        let mut at = start;
        while let Some(next) = walker.step(&OpenFloor, xz(at), step) {
            if next == xz(at) {
                break;
            }
            at = [next[0], start[1], next[1]];
            route.positions.push(at);
            if melee.in_range(at, goal, size, 0) {
                break;
            }
        }
        route.contact_allowed = melee.in_range(at, goal, size, 3);
        route
    }
    pub(super) fn sample<'a>(
        &'a self,
        cast: &'a Cast,
        route: &Route,
        elapsed: f64,
    ) -> (&'a str, f32, [f32; 3]) {
        let phase = elapsed.rem_euclid(cast.period + route.arrival());
        let recovery = phase - route.arrival();
        let (clip, seconds) = if recovery < 0. {
            (cast.clip.as_str(), phase as f32 % self.walk_duration)
        } else if recovery < f64::from(cast.duration) {
            (self.strike.as_str(), recovery as f32)
        } else {
            ("neutral", (recovery as f32 - cast.duration) % cast.idle)
        };
        let at = route.position(phase);
        (
            clip,
            seconds,
            std::array::from_fn(|i| at[i] - route.positions[0][i]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "installed stock and Uber Duriel normal picker, Charge path and Bash"]
    fn installed_duriel_charge_path_contact_and_retirement() {
        let root = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
        let game = d2r_assets::gamefiles::require();
        let mut picker = d2r_ui::bestiary::Bestiary::default();
        picker.reader = Some(Arc::new(move |p| game.read(p).map_err(|e| e.to_string())));
        picker.set_preview_skill_filter(crate::bestiary_view::supported_skill);
        picker.wait_loaded().unwrap();
        let read = picker.reader.clone().unwrap();
        let view = glam::Mat4::IDENTITY.to_cols_array();
        for monster in ["duriel", "uberduriel"] {
            assert!(picker.select_by_name(monster) && picker.pick_skill(1));
            let dir = &picker.catalogue().unwrap().tables.hd_dirs[monster];
            let rig = crate::bestiary_view::load_preview_actor(
                &root,
                dir,
                None,
                None,
                &wgpu::Limits::default(),
            )
            .unwrap();
            let cast = Cast::load(&root, &*read, monster, 1, &rig.entity_path, &rig.set).unwrap();
            assert_eq!(cast.charge.as_ref().unwrap().stored_velocity, 8640);
            assert_eq!(cast.overlay.overlay, "bash");
            let start = [12., 1., -3.];
            for dir in [[1., 0.], [-0.6, 0.8]] {
                let target = PreviewTarget {
                    position_hd: [
                        start[0] + dir[0] * cast.distance(),
                        start[1],
                        start[2] + dir[1] * cast.distance(),
                    ],
                    size: 2,
                    alive: true,
                    hostile: true,
                    attackable: true,
                };
                let route = cast.route(start, target.position_hd, target.size).unwrap();
                assert!(route.contact_allowed && route.arrival() > 0.);
                let last = *route.positions.last().unwrap();
                assert!(
                    cast.melee
                        .in_range(last, target.position_hd, target.size, 0)
                );
                assert!(
                    route.positions[..route.positions.len() - 1]
                        .iter()
                        .all(|&p| !cast.melee.in_range(p, target.position_hd, target.size, 0))
                );
                let arrival = route.arrival();
                let period = cast.period + arrival;
                assert_eq!(cast.moving_pose(&route, 0.).0, "walk");
                assert_eq!(cast.moving_pose(&route, arrival).0, "attack2");
                assert_eq!(
                    cast.moving_pose(&route, arrival + f64::from(cast.duration))
                        .0,
                    "neutral"
                );
                assert_eq!(cast.moving_pose(&route, period).2, [0.; 3]);
                let mut play = Playback::new(&cast, 1).unwrap();
                let mut hits = Vec::new();
                let mut peak = 0;
                for tick in 0..(period * 2. * 60.).floor() as u32 {
                    let at = f64::from(tick) / 60.;
                    let records = play
                        .advance(
                            &cast,
                            at,
                            start,
                            target,
                            Some(&route),
                            [0., 0., 1.],
                            &view,
                            |t| hits.push(t),
                        )
                        .unwrap();
                    peak = peak.max(records.len());
                    if !records.is_empty() {
                        assert_eq!(play.stream.instances[&1].key, cast.overlay.program);
                        assert_eq!(play.stream.instances[&1].world[12], target.position_hd[0]);
                    }
                }
                assert_eq!(
                    hits,
                    [arrival + cast.contact, period + arrival + cast.contact]
                );
                assert!(peak > 0 && play.live.is_none());
                let mut skip = Playback::new(&cast, 2).unwrap();
                let mut coarse = Vec::new();
                for at in [
                    period + arrival + cast.contact,
                    period + arrival + cast.contact,
                ] {
                    skip.advance(
                        &cast,
                        at,
                        start,
                        target,
                        Some(&route),
                        [0., 0., 1.],
                        &view,
                        |t| coarse.push(t),
                    )
                    .unwrap();
                }
                assert_eq!(coarse, hits);
                let mut fresh = Playback::new(&cast, 3).unwrap();
                fresh
                    .advance(
                        &cast,
                        0.,
                        start,
                        target,
                        Some(&route),
                        [0., 0., 1.],
                        &view,
                        |_| panic!("stale hit"),
                    )
                    .unwrap();
                assert!(fresh.live.is_none());
                let invalid = PreviewTarget {
                    hostile: false,
                    ..target
                };
                fresh
                    .advance(
                        &cast,
                        arrival + cast.contact,
                        start,
                        invalid,
                        Some(&route),
                        [0., 0., 1.],
                        &view,
                        |_| panic!("friendly hit"),
                    )
                    .unwrap();
                assert!(
                    !cast
                        .route(start, [100., 1., 0.], 2)
                        .unwrap()
                        .contact_allowed
                );
                println!(
                    "BE5 {monster} Charge107 slot1, start={start:?} stop={last:?}, receiver={:?}, arrival={arrival:.3}, contacts={hits:?}, Bash peak={peak}",
                    target.position_hd
                );
            }
            assert!(picker.pick_anim("NU"));
            assert!(picker.pick_skill(2) && picker.pick_skill(3));
        }
    }
}
