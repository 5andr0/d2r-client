//! PrimePoisonNova's ClientDo55/SrvDo99 constructor and missile ClientDo4 children.
use super::super::Row;
use super::{FlightPath, MissilePlan, MissileRow, PreviewTarget, cell};
use d2r_game::{
    missile_collision::{
        UnitQuery, aim_q12, cell_of, fit_to_center, q16_to_world, step_q16, world_to_q16,
    },
    missile_unit_hit::{AlwaysHit, TargetUnit, UnitContact, UnitRef, UnitType},
};
use d2r_render::map_units::D2Seed;

const DIRECTIONS: [[i64; 2]; 16] = [
    [0, 2],
    [1, 2],
    [2, 2],
    [2, 1],
    [2, 0],
    [2, -1],
    [2, -2],
    [1, -2],
    [0, -2],
    [-1, -2],
    [-2, -2],
    [-2, -1],
    [-2, 0],
    [-2, 1],
    [-2, 2],
    [-1, 2],
];

pub(super) struct Nova {
    frames: u32,
    speeds: [i64; 2],
    odds: i32,
    radius: i32,
    puff_frames: u32,
    puff_speed: i64,
    pub(super) puff_sound: String,
}
impl Nova {
    pub(super) fn load(
        skill: &Row,
        parent: &Row,
        row: &MissileRow,
        puff: &MissileRow,
        rank: i32,
    ) -> Result<Self, String> {
        if cell(skill, "calc1") != "lvl-1"
            || cell(skill, "calc2") != "2"
            || row.id != 220
            || (row.clt_do_func, row.srv_do_func, row.collide_type) != (4, 3, 3)
            || !row.last_collide
            || row.collide_kill
            || cell(parent, "SubLoop") != "1"
            || cell(parent, "CltParam2") != "1"
            || cell(parent, "CltSubMissile1") != "poisonpuff"
            || puff.id != 141
            || puff.collide_type != 0
            || puff.clt_do_func != 1
        {
            return Err("unsupported PrimePoisonNova missile dispatch".into());
        }
        let n = |k| {
            cell(parent, k)
                .parse::<i32>()
                .map_err(|_| format!("invalid PrimePoisonNova {k}"))
        };
        let frames = row.range + (rank - 1) * (n("SubStop")? - n("SubStart")?);
        let speeds = [n("Param1")?, n("Param2")?].map(|v| (i64::from(v) << 6) * 75 / 100);
        let odds = n("CltParam1")?;
        let radius = n("CltParam3")?;
        if frames <= 0
            || speeds.iter().any(|s| *s <= 0)
            || odds <= 0
            || !(1..=255).contains(&radius)
            || puff.range <= 0
            || puff.stored_vel() <= 0
        {
            return Err("invalid PrimePoisonNova timing or speed".into());
        }
        Ok(Self {
            frames: frames as u32,
            speeds,
            odds,
            radius,
            puff_frames: puff.range as u32,
            puff_speed: puff.stored_vel(),
            puff_sound: puff.travel_sound.clone(),
        })
    }
    pub(super) fn frames(&self) -> u32 {
        self.frames
    }
    pub(super) fn outer_reach(&self) -> f32 {
        q16_to_world(step_q16([4096, 0], self.speeds[1]).map(|v| v * i64::from(self.frames)))[0]
    }
    pub(super) fn clouds(
        &self,
        row: &MissileRow,
        origin: [f32; 3],
        target: PreviewTarget,
        cycle: u64,
    ) -> Vec<Cloud> {
        let mut clouds = Vec::with_capacity(16);
        for (bank, speed) in self.speeds.into_iter().enumerate() {
            for i in (bank..16).step_by(2) {
                let ray = Ray::new(origin, DIRECTIONS[i], speed, self.frames);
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
                let mut hit = None;
                let mut puffs = Vec::new();
                let mut seed = D2Seed::for_unit(192, cycle * 16 + clouds.len() as u64);
                for tick in 1..=self.frames {
                    let pos = ray.pos(tick);
                    let cell = cell_of(pos);
                    if hit.is_none() && tick < self.frames && cell != cell_of(ray.pos(tick - 1)) {
                        probe.frames_left = (self.frames - tick) as i32;
                        probe.probe(UnitQuery {
                            tick,
                            cell,
                            size: row.size,
                            mode_mask: row.move_test_mask(),
                        });
                        if probe.outcomes.last().is_some_and(|o| o.damage) {
                            hit = Some(tick);
                        }
                    }
                    // ClientDo4 skips the chance roll on the terminal callback. Its child
                    // takes the cloud's integer cell and two independent signed aim offsets.
                    if tick == self.frames || seed.roll_limited(self.odds) == 0 {
                        let dir = [0; 2].map(|_| {
                            let v = seed.roll_limited(2 * self.radius) as i32 - self.radius;
                            i64::from(v + if v < 0 { -self.radius } else { self.radius })
                        });
                        // ClientDo4 calls its spawn helper before the parent Generic1 movement.
                        let [x, z] = q16_to_world(ray.pos(tick - 1));
                        puffs.push((
                            tick,
                            Ray::new([x, origin[1], z], dir, self.puff_speed, self.puff_frames),
                        ));
                    }
                }
                clouds.push(Cloud { ray, hit, puffs });
            }
        }
        clouds
    }
}

pub(super) struct Cloud {
    pub(super) ray: Ray,
    pub(super) hit: Option<u32>,
    pub(super) puffs: Vec<(u32, Ray)>,
}

#[derive(Clone, Copy)]
pub(super) struct Ray {
    origin: [i64; 2],
    height: f32,
    step: [i64; 2],
    dir: [f32; 3],
    frames: u32,
}
impl Ray {
    fn new(origin: [f32; 3], dir: [i64; 2], speed: i64, frames: u32) -> Self {
        let aim = aim_q12([0; 2], dir);
        Self {
            origin: world_to_q16(origin[0], origin[2]).map(fit_to_center),
            height: origin[1],
            step: step_q16(aim, speed),
            dir: [aim[0] as f32 / 4096., 0., aim[1] as f32 / 4096.],
            frames,
        }
    }
    fn pos(&self, tick: u32) -> [i64; 2] {
        std::array::from_fn(|i| self.origin[i] + self.step[i] * i64::from(tick.min(self.frames)))
    }
}
impl FlightPath for Ray {
    fn start(&self) -> [f32; 3] {
        let [x, z] = q16_to_world(self.origin);
        [x, self.height, z]
    }
    fn duration(&self) -> f64 {
        f64::from(self.frames) / 25.
    }
    fn position(&self, plan: &MissilePlan, age: f64) -> [f32; 3] {
        let [x, z] = q16_to_world(self.pos((age.max(0.) * 25. + 1e-8).floor() as u32));
        [
            x + plan.offset[0],
            self.height + plan.offset[1],
            z + plan.offset[2],
        ]
    }
    fn movement(&self, _: &MissilePlan, _: f64) -> ([f32; 3], [f32; 3]) {
        let [x, z] = q16_to_world(self.step);
        (self.dir, [25. * x, 0., 25. * z])
    }
}
