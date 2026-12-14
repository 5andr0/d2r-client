//! PrimeBolt's client23 volley. Monster-owned missiles advance once per remote
//! Generic1 callback, including the initial no-motion waypoint consumption.
use super::super::Row;
use super::{
    FlightPath, Live, MissilePlan, MissileRow, PreviewTarget, Program, SkullFlight, cell, find,
};
use d2r_game::{
    missile_collision::{UnitQuery, cell_of},
    missile_unit_hit::{AlwaysHit, TargetUnit, UnitContact, UnitRef, UnitType},
};
use d2r_particles::pvm::EffectInstance;
use d2r_render::map_particles::{
    cast::missile_instance_config, castapi::chargedbolt as charged,
};

pub(super) struct Volley(charged::ChargedPlan);
impl Volley {
    pub(super) fn load(
        skill: &Row,
        parent: &Row,
        missiles: &[Row],
        rank: i32,
        flight: &mut MissilePlan,
    ) -> Result<Self, String> {
        let server = find(missiles, "Missile", "chargedstrikebolt")
            .ok_or("missing PrimeBolt server missile")?;
        if cell(skill, "calc1") != "lvl+2"
            || cell(parent, "*ID") != "56"
            || cell(server, "*ID") != "215"
            || [
                "Vel",
                "MaxVel",
                "Range",
                "Size",
                "CollideType",
                "CollideKill",
                "pSrvDoFunc",
            ]
            .iter()
            .any(|k| cell(parent, k) != cell(server, k))
            || (
                cell(parent, "pCltDoFunc"),
                cell(parent, "pCltHitFunc"),
                cell(parent, "ProgOverlay"),
                cell(parent, "CollideKill"),
            ) != ("1", "10", "lightning", "1")
        {
            return Err("unsupported installed PrimeBolt dispatch".into());
        }
        let lifetime_ticks = (flight.range_frames as u32).min(charged::LIFETIME_CAP);
        let plan = charged::ChargedPlan {
            skill_name: flight.skill_name.clone(),
            level: rank,
            count: rank.checked_add(2).ok_or("invalid PrimeBolt count")? as usize,
            missile: flight.missile.clone(),
            vel: flight.vel,
            stored_vel: charged::charged_bolt_velocity(flight.vel),
            range_frames: flight.range_frames as i32,
            lifetime_ticks,
            light: flight.light,
            entity: flight.entity.clone(),
            program: flight.program.clone(),
            offset: flight.offset,
        };
        flight.range_frames = lifetime_ticks as f32;
        Ok(Self(plan))
    }
    pub(super) fn duration(&self) -> f64 {
        f64::from(self.0.lifetime_ticks) / 25.
    }
    pub(super) fn paths(
        &self,
        row: &MissileRow,
        origin: [f32; 3],
        target: PreviewTarget,
    ) -> Result<Vec<CastPath>, String> {
        let anchor = charged::cell_centre_world(charged::world_cell(origin), origin[1]);
        let dx = target.position_hd[0] - anchor[0];
        let dz = target.position_hd[2] - anchor[2];
        let length = dx.hypot(dz);
        if !length.is_finite() || length <= f32::EPSILON {
            return Err("invalid PrimeBolt target bearing".into());
        }
        let aim = [dx / length, 0., dz / length];
        let lanes = charged::lanes(&self.0, origin, target.position_hd);
        Ok(lanes
            .into_iter()
            .map(|lane| {
                let mut unit = TargetUnit::monster(1, [0; 2], target.size)
                    .at_world(target.position_hd[0], target.position_hd[2]);
                unit.alive = target.alive;
                unit.attackable = target.attackable;
                unit.hostile_to_owner = target.hostile;
                let mut probe = UnitContact::new(
                    row,
                    std::slice::from_mut(&mut unit),
                    Some(UnitRef {
                        kind: UnitType::Monster,
                        id: 0,
                    }),
                    AlwaysHit,
                );
                let mut terminal = lane.lifetime_ticks;
                let mut hit = false;
                for (index, step) in lane.positions.windows(2).enumerate() {
                    let tick = index as u32 + 1;
                    if tick >= lane.lifetime_ticks {
                        break;
                    }
                    let cell = cell_of(step[1]);
                    if cell == cell_of(step[0]) {
                        continue;
                    }
                    probe.frames_left = (lane.lifetime_ticks - tick) as i32;
                    if probe
                        .probe(UnitQuery {
                            tick,
                            cell,
                            size: row.size,
                            mode_mask: row.move_test_mask(),
                        })
                        .is_some()
                        && probe.outcomes.last().is_some_and(|result| result.removed)
                    {
                        terminal = tick;
                        hit = true;
                        break;
                    }
                }
                CastPath::Charged(ChargedPath {
                    lane,
                    anchor,
                    aim,
                    terminal,
                    hit,
                })
            })
            .collect())
    }
}
pub(super) fn live(
    program: &Program,
    born: f64,
    lane: usize,
    sequence: u64,
    frames: f32,
) -> Result<Live, String> {
    let cfg = missile_instance_config(charged::particle_seed(lane), sequence, frames);
    Ok(Live::from_source_instance(
        EffectInstance::new(program.effect.program.clone(), cfg).map_err(|e| e.0)?,
        born,
    ))
}
pub(super) struct ChargedPath {
    lane: charged::ChargedLane,
    anchor: [f32; 3],
    aim: [f32; 3],
    terminal: u32,
    hit: bool,
}
impl ChargedPath {
    fn update(&self, age: f64) -> usize {
        (((age.max(0.) * 25. + 1e-8).floor() as u32).min(self.terminal)) as usize
    }
}
pub(super) enum CastPath {
    Direct(SkullFlight),
    Charged(ChargedPath),
    Cloud(super::nova::Cloud),
    Frost(super::frost::Ray),
}
impl CastPath {
    pub(super) fn hits_receiver(&self) -> bool {
        match self {
            Self::Cloud(_) | Self::Frost(_) => false, // Non-removing contact is delivered separately.
            Self::Direct(p) => p.hits_receiver(),
            Self::Charged(p) => p.hit,
        }
    }
}
impl FlightPath for CastPath {
    fn start(&self) -> [f32; 3] {
        match self {
            Self::Cloud(p) => p.ray.start(),
            Self::Frost(p) => p.start(),
            Self::Direct(p) => p.start(),
            Self::Charged(p) => p.anchor,
        }
    }
    fn duration(&self) -> f64 {
        match self {
            Self::Cloud(p) => p.ray.duration(),
            Self::Frost(p) => p.duration(),
            Self::Direct(p) => p.duration(),
            Self::Charged(p) => f64::from(p.terminal) / 25.,
        }
    }
    fn position(&self, plan: &MissilePlan, age: f64) -> [f32; 3] {
        match self {
            Self::Cloud(p) => p.ray.position(plan, age),
            Self::Frost(p) => p.position(plan, age),
            Self::Direct(p) => FlightPath::position(p, plan, age),
            Self::Charged(p) => {
                let delta = p.lane.offset_after(p.update(age));
                std::array::from_fn(|i| p.anchor[i] + delta[i] + plan.offset[i])
            }
        }
    }
    fn movement(&self, plan: &MissilePlan, age: f64) -> ([f32; 3], [f32; 3]) {
        match self {
            Self::Cloud(p) => p.ray.movement(plan, age),
            Self::Frost(p) => p.movement(plan, age),
            Self::Direct(p) => p.movement(plan, age),
            Self::Charged(p) => {
                let index = p.update(age);
                let a = p.lane.offset_after(index.saturating_sub(1));
                let b = p.lane.offset_after(index);
                (p.aim, std::array::from_fn(|i| (b[i] - a[i]) * 25.))
            }
        }
    }
}
