//! Diablo Clone and Uber Diablo's timed Armageddon state.
use super::*;
use api::meteor::MeteorFall;
use d2r_render::map_particles::cast::hd_missile;
use d2r_render::map_particles::castapi::{Fixed, EffectMotion};

pub(super) struct Geddon {
    pub duration: u32,
    cadence: u32,
    radius: i32,
    pub damage_radius: i32,
    pub(super) fall: MeteorFall,
}

impl Geddon {
    pub(super) fn load(
        read: Read,
        skill: &super::super::Row,
        level: i32,
        clip: &str,
    ) -> Result<(Self, MissilePlan), String> {
        let name = cell(skill, "skill");
        if int(skill, "srvdofunc") != Some(124)
            || int(skill, "cltprgfunc1") != Some(92)
            || cell(skill, "auralencalc") != "ln12"
            || cell(skill, "aurarangecalc") != "par3"
            || cell(skill, "aurastate") != "armageddon"
        {
            return Err("Diablogeddon periodic state binding changed".into());
        }
        let positive = |key| {
            int(skill, key)
                .filter(|&v| v > 0)
                .ok_or_else(|| format!("{name} needs positive {key}"))
        };
        let duration = (positive("Param1")? + (level - 1) * positive("Param2")?) as u32;
        let cadence = positive("Param4")? as u32;
        let radius = positive("Param3")?;
        let frames = i64::from(positive("cltcalc1")?);
        let fall_rate = i64::from(positive("cltcalc2")?);
        let slide = i64::from(positive("cltcalc3")?);
        let fall = MeteorFall::from_payload(
            [frames * slide * 2048, 0, frames * fall_rate * 2048],
            [-slide * 2048, 0, -fall_rate * 2048],
            frames as u32,
        );
        let rows = tsv_rows(&read(MISSILES_TXT)?);
        let row = |n: &str| find(&rows, "Missile", n).ok_or_else(|| format!("{name} missing missile {n}"));
        let map = json_of(read, MISSILES_JSON)?;
        let top = cell(skill, "cltmissileb");
        let rock = row(top)?;
        let control = row(cell(skill, "srvmissilea"))?;
        let damage_radius = int(control, "sHitPar1")
            .filter(|r| *r > 0)
            .ok_or("missing Diablogeddon server impact radius")?;
        if int(control, "pSrvHitFunc") != Some(56)
            || int(rock, "pCltHitFunc") != Some(55)
            || int(rock, "AlwaysExplode") != Some(1)
            || int(rock, "Range") != Some(frames as i32)
            || int(control, "Range") != int(rock, "Range")
        {
            return Err("Diablogeddon control or rock terminal handler differs".into());
        }
        // The tail gets the same legacy payload, has no renderer and dispatches no children.
        let tail = cell(skill, "cltmissilea");
        let tail_entity = hd_missile(&map, tail).ok_or("missing HD Diablogeddon tail")?;
        let definition = json_of(read, &format!("data/hd/missiles/{tail_entity}.json"))?;
        if !definition["entities"].as_array().is_some_and(|entities| {
            entities.iter().all(|e| {
                e["components"].as_array().is_some_and(|cs| {
                    cs.iter()
                        .all(|c| c["type"] != "VfxDefinitionComponent" && c["type"] != "ModelDefinitionComponent")
                })
            })
        }) || int(row(tail)?, "Range") != Some(frames as i32)
        {
            return Err("original Diablogeddon tail route changed".into());
        }
        let plan = |missile: &str| -> Result<MissilePlan, String> {
            let r = row(missile)?;
            let (entity, program, offset) = wall::source_program(read, &map, missile, name)?;
            let range = int(r, "Range")
                .filter(|v| *v > 0)
                .ok_or_else(|| format!("no Range for {missile}"))?;
            let mut p = clips::clip_plan(349, name, &program, range as f32 / CLASSIC_HZ);
            p.missile = missile.into();
            p.entity = entity;
            p.offset = offset;
            p.range_frames = range as f32;
            p.light = int(r, "Light");
            Ok(p)
        };
        let mut p = plan(top)?;
        p.always_explode = true;
        for col in ["CltHitSubMissile1", "CltHitSubMissile2"] {
            p.subs.push(api::unit_sub(plan(cell(rock, col))?));
        }
        clips::plan_clip(read, &mut p, clip)?;
        Ok((
            Self {
                duration,
                cadence,
                radius,
                damage_radius,
                fall,
            },
            p,
        ))
    }

    fn point(&self, saved: &mut u32, caster: [i32; 2], mut clear: impl FnMut([i32; 2]) -> bool) -> Option<[i32; 2]> {
        let mut rng = light::Seed { low: *saved, high: 666 };
        *saved = rng.roll() % 1_000_000;
        let width = (2 * self.radius + 1) as u32;
        (0..5).find_map(|_| {
            let cell = caster.map(|s| s + (rng.roll() % width) as i32 - self.radius);
            clear(cell).then_some(cell)
        })
    }

    pub(super) fn units(&self, plan: &MissilePlan, ctx: &CastInput) -> Vec<EffectUnit> {
        // The fixed Stone showcase has no blocking level cells. Its seed is deterministic as for the playable hose.
        let mut source_rng = light::Seed::of_cast(ctx);
        let mut saved = source_rng.roll() & 0xffff;
        let caster = wall::cell_of(ctx.origin);
        let mut units = Vec::new();
        for tick in (self.cadence..self.duration).step_by(self.cadence as usize) {
            let Some([x, z]) = self.point(&mut saved, caster, |_| true) else {
                continue;
            };
            let at = [
                (x as f32 + 0.5) * wall::WORLD_PER_SUBTILE,
                ctx.origin[1],
                (z as f32 + 0.5) * wall::WORLD_PER_SUBTILE,
            ];
            let birth = tick as f32 / CLASSIC_HZ;
            let start = std::array::from_fn(|j| at[j] + self.fall.start[j]);
            let mut rock = EffectUnit::missile(plan, ctx, start, self.fall.path(0.).1, birth);
            rock.motion = Arc::new(self.fall);
            units.push(rock);
            let impact = (tick + self.fall.frames) as f32 / CLASSIC_HZ;
            for child in &plan.subs[..2] {
                let p = &child.plan;
                let mut u = EffectUnit::ground(p, ctx, at, impact, p.range_s());
                u.motion = Arc::new(Fixed { dir: [0., 0., 1.] });
                units.push(u);
            }
        }
        units
    }
}
