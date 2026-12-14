//! MonInferno has separate server contact and client missile schedules.
use super::super::skull::ShowcaseWall;
use super::*;
use glam::{Mat4, Quat, Vec3};
use d2r_game::missile_collision::{
    MissileTracer, UnknownPolicy, aim_q12, fit_to_center, q16_to_world, world_to_q16,
};
use d2r_game::missile_unit_hit::{
    AlwaysHit, MissileUnitState, TargetUnit, UnitContact, UnitRef, UnitType,
};
use d2r_render::map_particles::cast::missile_unit_plan;

pub(super) fn supports(monster: &str, id: u16) -> bool {
    id == 317 && matches!(monster, "baalcrab" | "baalclone" | "uberbaal")
}

pub(super) struct Inferno {
    pub(super) hand: MissilePlan,
    row: MissileRow,
    bone: usize,
    offset: [f32; 3],
    pub(super) source_ticks: Vec<u32>,
    visible_ticks: Vec<u32>,
    range: i32,
}

struct Flight {
    points: Vec<[f32; 3]>,
    dir: [f32; 3],
}
impl api::EffectMotion for Flight {
    fn path(&self, t: f32) -> ([f32; 3], [f32; 3]) {
        let at = (t * CLASSIC_HZ).clamp(0., (self.points.len() - 1) as f32);
        let i = at.floor() as usize;
        let a = Vec3::from(self.points[i]);
        let b = Vec3::from(self.points[(i + 1).min(self.points.len() - 1)]);
        (
            (a.lerp(b, at.fract()) - Vec3::from(self.points[0])).to_array(),
            self.dir,
        )
    }
    fn speed_at(&self, t: f32) -> f32 {
        let i = (t.max(0.) * CLASSIC_HZ) as usize;
        self.points.get(i + 1).map_or(0., |b| {
            Vec3::from(*b).distance(Vec3::from(self.points[i])) * CLASSIC_HZ
        })
    }
}
struct Wrist {
    cast_s: f32,
    neutral_s: f32,
    cast: Vec<(Vec3, Quat)>,
    neutral: Vec<(Vec3, Quat)>,
}
impl Wrist {
    fn pose(&self, t: f32) -> (Vec3, Quat) {
        let (poses, local) = if t < self.cast_s {
            (&self.cast, t)
        } else {
            (&self.neutral, (t - self.cast_s).rem_euclid(self.neutral_s))
        };
        let f = (local * 60.).clamp(0., (poses.len() - 1) as f32);
        let i = f.floor() as usize;
        let (a, q) = poses[i];
        let (b, r) = poses[(i + 1).min(poses.len() - 1)];
        (a.lerp(b, f.fract()), q.slerp(r, f.fract()))
    }
}
impl api::EffectMotion for Wrist {
    fn path(&self, t: f32) -> ([f32; 3], [f32; 3]) {
        let (p, q) = self.pose(t);
        ((p - self.cast[0].0).to_array(), (q * Vec3::Z).to_array())
    }
    fn speed_at(&self, _: f32) -> f32 {
        0.
    }
    fn rotation_at(&self, t: f32) -> Option<[f32; 4]> {
        Some(self.pose(t).1.to_array())
    }
}
impl Inferno {
    fn tracer(&self, start: [f32; 3], target: [f32; 3], offset: [f32; 2]) -> MissileTracer {
        let cell =
            |p: [f32; 3]| world_to_q16(p[0] - offset[0], p[2] - offset[1]).map(fit_to_center);
        let a = cell(start);
        MissileTracer::new(
            &self.row,
            a,
            aim_q12(a, cell(target)),
            Some(self.range),
            UnknownPolicy::Block,
        )
    }
    pub(super) fn units(
        &self,
        plan: &MissilePlan,
        ctx: &CastInput,
        actor: &ActorSet,
        world: &M4,
    ) -> Result<Vec<EffectUnit>, String> {
        let (floor, offset) = ShowcaseWall::open_ground(
            [ctx.origin[0], ctx.origin[2]],
            plan.speed_world_per_s * plan.range_s() * 2.,
        )?;
        let mut tracer = self.tracer(ctx.origin, ctx.target, offset);
        let point = |t: &MissileTracer| {
            let [x, z] = q16_to_world(t.pos);
            [x + offset[0], ctx.origin[1], z + offset[1]]
        };
        let mut points = vec![point(&tracer)];
        for _ in 0..self.range {
            tracer.tick(&floor, None);
            points.push(point(&tracer));
        }
        let anchor = points[0];
        let dir = (Vec3::from(*points.last().unwrap()) - Vec3::from(anchor))
            .normalize_or_zero()
            .to_array();
        let motion = Arc::new(Flight { points, dir });
        let mut units = Vec::new();
        for (i, tick) in self.visible_ticks.iter().enumerate() {
            let mut u = EffectUnit::missile(plan, ctx, anchor, dir, 0.);
            u.delay_s = *tick as f32 / CLASSIC_HZ;
            u.motion = motion.clone();
            u.seed = Some(d2r_particles::pvm::set::root_word_policy(
                &u.program, i as u64,
            ));
            units.push(u);
        }
        // The wrist follows the same one-shot cast and subsequent neutral loop as the visible actor.
        let sample_wrist = |clip: &str, duration: f32| -> Result<Vec<_>, String> {
            (0..=(duration * 60.).ceil() as usize).map(|frame| {
                let pose = actor.pose_matrices(clip, (frame as f32 / 60.).min(duration)).map_err(|e| e.to_string())?;
                let basis = d2r_animation::multiply(&pose.world[self.bone], world);
                let mat = prison::spawn_vfx_transform(&basis, self.offset, [0.; 3]);
                let (_, q, p) = Mat4::from_cols_array(&mat).to_scale_rotation_translation();
                Ok((p, q.normalize()))
            }).collect()
        };
        let neutral_s = actor.duration("neutral").map_err(|e| e.to_string())?;
        let wrist = Wrist {
            cast_s: ctx.clip_s,
            neutral_s,
            cast: sample_wrist(&ctx.clip, ctx.clip_s)?,
            neutral: sample_wrist("neutral", neutral_s)?,
        };
        let mut hand = EffectUnit::ground(&self.hand, ctx, wrist.cast[0].0.to_array(), 0., ctx.clip_s);
        hand.running_for_life = false;
        hand.delay_s = 0.;
        hand.missile_frames = None;
        hand.motion = Arc::new(wrist);
        units.push(hand);
        Ok(units)
    }
    pub(super) fn contacts(
        &self,
        origin: [f32; 3],
        target: &PreviewTarget,
    ) -> Result<Vec<u32>, String> {
        let (floor, offset) =
            ShowcaseWall::open_ground([origin[0], origin[2]], self.range as f32 * 4.)?;
        let mut receiver = TargetUnit::monster(1, [0; 2], target.size).at_world(
            target.position_hd[0] - offset[0],
            target.position_hd[2] - offset[1],
        );
        receiver.alive = target.alive;
        receiver.hostile_to_owner = target.hostile;
        receiver.attackable = target.attackable;
        let owner = Some(UnitRef {
            kind: UnitType::Monster,
            id: 0,
        });
        let mut lanes = self
            .source_ticks
            .iter()
            .map(|&born| {
                (
                    born,
                    self.tracer(origin, target.position_hd, offset),
                    MissileUnitState::new(&self.row, owner),
                )
            })
            .collect::<Vec<_>>();
        let mut hits = Vec::new();
        // Advance in world-tick order. The receiver shares NextDelay across all source missiles.
        for now in self.source_ticks[0] + 1..=*self.source_ticks.last().unwrap() + self.range as u32
        {
            for (born, path, state) in &mut lanes {
                if now <= *born || path.done {
                    continue;
                }
                let mut contact = UnitContact::new(
                    &self.row,
                    std::slice::from_mut(&mut receiver),
                    owner,
                    AlwaysHit,
                );
                std::mem::swap(state, &mut contact.state);
                contact.frame0 = u64::from(*born);
                contact.frames_left = path.frame - 1;
                path.tick(&floor, Some(&mut |q| contact.probe(q)));
                std::mem::swap(state, &mut contact.state);
                if contact.outcomes.iter().any(|h| h.damage) {
                    hits.push(now);
                }
            }
        }
        Ok(hits)
    }
}
pub(super) fn load(
    read: Read<'_>,
    monster: &str,
    entity: &str,
    actor: &ActorSet,
) -> Result<DiabloCast, String> {
    let monsters = tsv_rows(&read(MONSTATS)?);
    let m = find(&monsters, "Id", monster).ok_or("missing Baal Inferno owner")?;
    let folder = if monster == "baalclone" {
        "baalclone"
    } else {
        "baalcrab"
    };
    let name = cell(m, "Skill2");
    if entity != format!("data/hd/character/enemy/{folder}.json")
        || name != "Baal Inferno"
        || cell(m, "Sk2mode") != "seq_baalinferno"
    {
        return Err("unexpected Baal Inferno source".into());
    }
    let rank = int(m, "Sk2lvl")
        .filter(|n| *n > 0)
        .ok_or("missing Inferno rank")?;
    let skills = tsv_rows(&read(SKILLS_TXT)?);
    let s = find(&skills, "skill", name).ok_or("missing skill 317")?;
    if int(s, "*Id") != Some(317)
        || [
            cell(s, "srvstfunc"),
            cell(s, "srvdofunc"),
            cell(s, "cltstfunc"),
            cell(s, "cltdofunc"),
        ] != ["53", "95", "54", "54"]
        || [cell(s, "calc1"), cell(s, "calc2")] != ["0", "par1"]
        || cell(s, "cltmissilea") != cell(s, "srvmissilea")
        || !cell(s, "cltmissileb").is_empty()
    {
        return Err("unsupported monster Inferno dispatch".into());
    }
    let seq = tsv_rows(&read(super::super::MONSEQ_TXT)?);
    let sequence: Vec<_> = seq
        .iter()
        .filter(|r| cell(r, "sequence") == cell(m, "Sk2mode"))
        .collect();
    let action = sequence
        .iter()
        .position(|r| int(r, "event") == Some(4))
        .ok_or("missing Inferno sequence action")?;
    let stats = tsv_rows(&read("data/global/excel/monstats2.txt")?);
    let body = find(&stats, "Id", cell(m, "MonStatsEx")).ok_or("missing Inferno body row")?;
    let hold_frame = int(body, "InfernoAnim")
        .and_then(|f| usize::try_from(f).ok())
        .and_then(|index| sequence.get(index))
        .ok_or("missing Inferno sequence hold frame")?;
    if cell(hold_frame, "mode") != "S1"
        || cell(hold_frame, "frame") != cell(sequence[action], "frame")
    {
        return Err("Inferno hold does not coincide with the S1 action pose".into());
    }
    let anim = classic::read_animdata(
        &read(classic::ANIMDATA)?,
        &format!("{}S1HTH", cell(m, "Code")),
    )?;
    let release =
        classic::event_tick(action as u32, anim.speed).ok_or("bad Inferno sequence speed")?;
    let every = int(s, "calc3").ok_or("missing Inferno density")?.max(1) as usize;
    let channel = ChannelLoop::new();
    let mut transitions = channel.transitions(Some(0), u64::MAX);
    let (Some((stop, ChannelEdge::Release)), Some((period, ChannelEdge::Start))) =
        (transitions.next(), transitions.next())
    else {
        return Err("missing channel boundaries".into());
    };
    let source_ticks = (0..stop as u32)
        .step_by(every)
        .map(|t| release + t)
        .collect::<Vec<_>>();
    // Offer each skill action to the original client54 gate (+120 on its millisecond clock).
    let mut deadline = 0;
    let visible_ticks = source_ticks
        .iter()
        .copied()
        .filter(|t| {
            let ms = t * 40;
            if ms < deadline {
                return false;
            }
            deadline = ms + 120;
            true
        })
        .collect();
    let bytes = read(MISSILES_TXT)?;
    let rows = tsv_rows(&bytes);
    let missile = cell(s, "cltmissilea");
    let mrow = find(&rows, "Missile", missile).ok_or("missing Inferno missile")?;
    let row = MissileRow::find(&Tsv::parse(&bytes), missile).ok_or("missing Inferno contacts")?;
    if row.id != 554
        || row.srv_hit_func != 55
        || row.collide_kill
        || !row.explosion_missile.is_empty()
    {
        return Err("unexpected missile 554 contact".into());
    }
    let range = (int(mrow, "Param2").ok_or("missing Inferno Param2")? + rank - 1).clamp(1, 255);
    let mut plan = missile_unit_plan(
        read,
        &json_of(read, MISSILES_JSON)?,
        mrow,
        317,
        name,
        Creation::Single,
        0,
    )?;
    plan.range_frames = range as f32;
    let state_path = installed_state_machine(read, entity)?;
    let folder = state_path
        .rsplit_once('/')
        .ok_or("invalid Baal state path")?
        .0;
    let states = json_of(read, &state_path)?;
    let (_, clip) = skill_clip(&states, 317, "SQ")?;
    let duration = actor.duration(&clip).map_err(|e| e.to_string())?;
    let timelines = json_of(read, &format!("{folder}/animation/combined.timelines"))?;
    let events = timelines["timelines"][&clip]["animationEvents"]
        .as_array()
        .ok_or("missing Inferno timeline")?;
    let [e] = events.as_slice() else {
        return Err("unexpected Inferno timeline".into());
    };
    let params = e["eventParams"]
        .as_array()
        .ok_or("missing Inferno wrist parameters")?;
    let param = |k: &str| {
        params
            .iter()
            .find(|p| p["parameterName"] == k)
            .map(|p| &p["value"])
            .ok_or_else(|| format!("missing Inferno event {k}"))
    };
    let bone_name = param("boneName")?
        .as_str()
        .ok_or("missing Inferno wrist bone")?;
    if e["type"] != "SpawnVFX"
        || e["eventTimestamp"] != 0.
        || e["duration"] != 0.
        || param("orientationBoneName")? != bone_name
        || param("attachToEntity")? != true
        || param("hardKillOnTimeout")? != false
    {
        return Err("unsupported Inferno wrist attachment".into());
    }
    let vec3 = |k: &str| -> Result<[f32; 3], String> {
        let v = param(k)?;
        let n = |a: &str| {
            v[a].as_f64()
                .map(|n| n as f32)
                .ok_or("invalid wrist vector")
        };
        Ok([n("x")?, n("y")?, n("z")?])
    };
    if vec3("rotationOffset")? != [0.; 3] {
        return Err("unexpected wrist rotation".into());
    }
    let hand = clips::clip_plan(
        317,
        name,
        param("filename")?.as_str().ok_or("missing wrist program")?,
        duration,
    );
    plan.subs.push(api::unit_sub(hand.clone()));
    let sounds = tsv_rows(&read("data/global/excel/sounds.txt")?);
    let voice = find(&sounds, "Sound", &row.travel_sound).ok_or("missing Inferno travel sound")?;
    let compounds = BTreeMap::from([(
        row.travel_sound.clone(),
        int(voice, "Compound").unwrap_or(0),
    )]);
    if duration <= release as f32 / CLASSIC_HZ || duration >= period as f32 / CLASSIC_HZ {
        return Err("Inferno clip does not fit the presentation clock".into());
    }
    let placement_reach_hd = plan.speed_world_per_s * plan.range_s();
    let route = Route::BaalInferno(Inferno {
        hand,
        bone: actor
            .bone_index(bone_name)
            .ok_or("missing posed Inferno wrist")?,
        offset: vec3("translationOffset")?,
        source_ticks,
        visible_ticks,
        range,
        row: row.clone(),
    });
    Ok(DiabloCast {
        route,
        rows: BTreeMap::from([(plan.program.clone(), row)]),
        plan,
        steps: vec![clips::Step {
            clip,
            start: 0.,
            length: duration,
            clip_s: duration,
        }],
        period: period as u32,
        release,
        neutral_s: actor.duration("neutral").map_err(|e| e.to_string())?,
        timelines: BTreeMap::new(),
        start_sound: cell(s, "stsound").into(),
        compounds,
        placement_reach_hd,
        placement: Default::default(),
    })
}
