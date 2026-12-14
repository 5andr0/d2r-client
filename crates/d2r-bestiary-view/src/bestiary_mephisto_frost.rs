//! MephFrostNova releases a client frostnova ring and a separate mephfrostnova server ring.
use super::super::{Row, effect_preview::ring_motion, skull::ShowcaseWall};
use super::{
    CastPath, FlightPath, MissilePlan, MissileRow, PreviewTarget, Read, Sim, cell, json_of,
    units,
};
use d2r_game::{
    missile_collision::{MissileTracer, UnknownPolicy, aim_q12, fit_to_center, world_to_q16},
    missile_unit_hit::{
        AlwaysHit, MissileUnitState, TargetUnit, UnitContact, UnitRef, UnitType,
    },
};
use d2r_particles::pvm::set::root_word_policy;
use d2r_render::map_particles::{
    cast::tick_distances,
    castapi::castoverlay::overlay_program,
    diablo::{RING_X, RING_Y, ring_dir},
};
use std::sync::Arc;

pub(super) const NAME: &str = "MephFrostNova";

pub(super) struct Frost {
    server: MissileRow,
    distances: Arc<[f32]>,
}

impl Frost {
    pub(super) fn load(
        skill: &Row,
        client: &MissileRow,
        server: MissileRow,
        plan: &MissilePlan,
    ) -> Result<Self, String> {
        if client.id != 119
            || server.id != 679
            || ["srvmissileb", "srvmissilec"]
                .into_iter()
                .any(|col| cell(skill, col) != server.name)
            || [cell(skill, "calc1"), cell(skill, "cltcalc1")] != ["0"; 2]
            || client.clt_do_func != 1
            || client.clt_hit_func != 10
            || server.srv_do_func != 1
            || server.collide_type != 3
            || server.collide_kill
            || !server.last_collide
            || !server.next_hit
            || (client.vel, client.max_vel, client.accel, client.range)
                != (server.vel, server.max_vel, server.accel, server.range)
        {
            return Err("unhandled MephFrostNova path or contact rules".into());
        }
        let distances = tick_distances(plan);
        if distances.len() < 2 || distances.len() != server.range as usize + 1 {
            return Err("incomplete MephFrostNova ring steps".into());
        }
        Ok(Self {
            server,
            distances: distances.into(),
        })
    }

    pub(super) fn reach(&self) -> f32 {
        *self.distances.last().unwrap()
    }

    pub(super) fn sim(&self, plan: &MissilePlan) -> Sim {
        Sim::NativeRing {
            range_frames: plan.range_frames,
            offset: plan.offset,
            distances: self.distances.clone(),
            root_word: root_word_policy(&plan.program, 0),
        }
    }

    pub(super) fn paths(
        &self,
        origin: [f32; 3],
        receiver: PreviewTarget,
    ) -> Result<Vec<CastPath>, String> {
        let (floor, offset) = ShowcaseWall::open_ground([origin[0], origin[2]], self.reach())?;
        let start = world_to_q16(origin[0] - offset[0], origin[2] - offset[1]).map(fit_to_center);
        let mut unit = TargetUnit::monster(1, [0; 2], receiver.size).at_world(
            receiver.position_hd[0] - offset[0],
            receiver.position_hd[2] - offset[1],
        );
        unit.alive = receiver.alive;
        unit.hostile_to_owner = receiver.hostile;
        unit.attackable = receiver.attackable;
        let row = &self.server;
        let owner = Some(UnitRef {
            kind: UnitType::Monster,
            id: 0,
        });
        let mut lanes: Vec<_> = (0..RING_X.len())
            .map(|index| {
                let dir = aim_q12([0; 2], [i64::from(RING_X[index]), i64::from(RING_Y[index])]);
                (
                    MissileTracer::new(row, start, dir, None, UnknownPolicy::Block),
                    MissileUnitState::new(row, owner),
                    Ray {
                        origin,
                        dir: ring_dir(index),
                        distances: self.distances.clone(),
                        hit: None,
                    },
                )
            })
            .collect();
        // NextDelay belongs to the unit. LastCollide belongs to each missile.
        let mut contact = UnitContact::new(row, std::slice::from_mut(&mut unit), owner, AlwaysHit);
        for _ in 0..row.range {
            for (tracer, state, ray) in &mut lanes {
                std::mem::swap(&mut contact.state, state);
                contact.frames_left = tracer.frame - 1;
                tracer.tick(&floor, Some(&mut |cell| contact.probe(cell)));
                std::mem::swap(&mut contact.state, state);
                if contact.outcomes.drain(..).any(|o| o.damage) {
                    ray.hit = Some(tracer.tick);
                }
            }
        }
        Ok(lanes
            .into_iter()
            .map(|(_, _, ray)| CastPath::Frost(ray))
            .collect())
    }
}

pub(super) struct Ray {
    origin: [f32; 3],
    dir: [f32; 3],
    distances: Arc<[f32]>,
    pub(super) hit: Option<u32>,
}
impl FlightPath for Ray {
    fn start(&self) -> [f32; 3] {
        self.origin
    }
    fn duration(&self) -> f64 {
        (self.distances.len() - 1) as f64 / 25.0
    }
    fn position(&self, plan: &MissilePlan, age: f64) -> [f32; 3] {
        let (dist, _) = ring_motion(&self.distances, age);
        std::array::from_fn(|i| self.origin[i] + plan.offset[i] + self.dir[i] * dist)
    }
    fn movement(&self, _: &MissilePlan, age: f64) -> ([f32; 3], [f32; 3]) {
        let (_, speed) = ring_motion(&self.distances, age);
        (self.dir, self.dir.map(|axis| axis * speed))
    }
}

pub(super) fn impact_plan(read: Read<'_>, parent: &Row) -> Result<MissilePlan, String> {
    let overlay = cell(parent, "ProgOverlay");
    let path = format!("data/hd/overlays/common/{overlay}.json");
    let (program, offset, hard) = overlay_program(&json_of(read, &path)?, &path)?;
    if hard {
        return Err("unexpected hard kill on MephFrostNova overlay".into());
    }
    let mut impact = units::impact_plan(346, NAME, &program);
    impact.entity = overlay.to_owned();
    impact.offset = offset;
    Ok(impact)
}
