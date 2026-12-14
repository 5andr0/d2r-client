//! Skill 334 is one generic client missile. Its ExplosionMissile is a new unit at
//! the collision point. The shared missile hit dispatcher decides whether to create it.
use super::super::Row;
use super::{
    Cast, CastPath, Live, MissileFlight, MissileImpact, MissilePlan, MissileRow, Read,
    Resources, SkullCue, cell, find,
};
use d2r_render::map_particles::cast::explosion_plan;

pub(super) const NAME: &str = "MephistoMissile";

pub(super) fn impact_plan(
    read: Read<'_>,
    map: &serde_json::Value,
    missiles: &[Row],
    row: &MissileRow,
) -> Result<MissilePlan, String> {
    if row.id != 276
        || row.clt_do_func != 1
        || row.srv_do_func != 1
        || row.clt_hit_func != 0
        || row.collide_type != 3
        || !row.collide_kill
        || !row.client_col
        || row.always_explode
        || !row.last_collide
    {
        return Err("unsupported MephistoMissile dispatch".into());
    }
    let child = find(missiles, "Missile", &row.explosion_missile)
        .ok_or("missing MephistoMissile explosion")?;
    if cell(child, "*ID") != "367"
        || cell(child, "Missile") != "mephistoexplosion"
        || cell(child, "pCltDoFunc") != "1"
    {
        return Err("unexpected MephistoMissile explosion".into());
    }
    explosion_plan(read, map, missiles, &row.explosion_missile, 334, NAME)
}

pub(super) fn finish(
    f: &MissileFlight<CastPath>,
    cast: &Cast,
    res: &Resources,
    hits: &mut Vec<MissileImpact>,
    cue: &mut impl FnMut(SkullCue<'_>),
) -> Result<(), String> {
    let CastPath::Direct(path) = &f.path else {
        return Err("invalid MephistoMissile path".into());
    };
    let time = f.contact_time();
    let spawned = path
        .hit
        .explosion
        .as_ref()
        .is_some_and(|s| s.name == cast.hit.missile);
    cue(SkullCue::Contact {
        cycle: f.cycle,
        at: path.impact,
        hit_sound: path.hit.hit_sound.as_deref(),
        receiver_hit: path.hits_receiver().then_some(time),
    });
    if spawned {
        hits.push(MissileImpact {
            live: Live::new_native(&res.hit, time, f.cycle)?,
            at: cell_centre(path.impact),
            dir: path.heading(),
            cycle: f.cycle,
        });
    }
    Ok(())
}

pub(super) fn cell_centre(at: [f32; 3]) -> [f32; 3] {
    use d2r_game::missile_collision::{fit_to_center, q16_to_world, world_to_q16};
    let [x, z] = q16_to_world(world_to_q16(at[0], at[2]).map(fit_to_center));
    [x, at[1], z]
}
