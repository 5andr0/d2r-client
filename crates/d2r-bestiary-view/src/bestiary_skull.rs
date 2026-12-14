//! Doom Knight source selection and preview-local projectile contact.

use d2r_game::missile_collision::{
    Contact, End, HD_UNITS_PER_CELL, HitResult, MissileRow, MissileTracer, TICKS_PER_SECOND,
    TickOutcome, UnknownPolicy, aim_q12, aim_to_cell_q12, cell_of, hit_result, mask, q16_to_world, world_to_q16,
};
use d2r_game::missile_unit_hit::{AlwaysHit, TargetUnit, UnitContact, UnitRef, UnitType};
use d2r_game::skills::Tsv;
use d2r_game::walkability::CollisionGrid;
use d2r_render::map_particles::cast::{
    MISSILES_JSON, MISSILES_TXT, Read, Release, entity_program, int, json_of,
    clip_release, tsv_rows,
};
use d2r_render::map_particles::castapi::diabskills::{ANIMDATA, read_animdata, event_tick};
use d2r_render::map_particles::castapi::bone_spirit::BoneSpiritSource;
use d2r_render::map_monster_missile::speed_world_per_s;
use d2r_render::map_particles::M4;

use super::{MONSTATS, MONSTATS2_TXT, SKILLS_TXT, cell, find};

#[path = "bestiary_skull_fx.rs"]
pub(in crate::bestiary_view) mod fx;

pub(in crate::bestiary_view) const SKULL_SKILL: u32 = 335;
const MONMODE: &str = "data/global/excel/monmode.txt";
const RECEIVER_ID: u32 = 1;

pub(in crate::bestiary_view) struct Hand {
    pub bone: String,
    pub model: String,
    pub program: String,
    pub hard_kill: bool,
}

pub(in crate::bestiary_view) struct SkullVariant {
    pub part: String,
    pub row: MissileRow,
    pub entity: String,
    pub program: String,
    pub offset: [f32; 3],
    pub track_transition: Option<f32>,
    pub hard_kill: bool,
    pub hands: Vec<Hand>,
}

pub(in crate::bestiary_view) struct SkullCast {
    pub slot: u8,
    pub mode: String,
    pub clip: String,
    pub release: Release,
    pub release_source: String,
    pub variants: Vec<SkullVariant>,
}

fn hand(entity: &serde_json::Value, part: &str, variant: &str) -> Result<Hand, String> {
    for e in entity["entities"].as_array().into_iter().flatten() {
        let component = |kind: &str| e["components"].as_array()?.iter().find(|c| c["type"] == kind);
        let Some(unit_part) = component("UnitPartComponent") else { continue };
        if unit_part["part"] != part || unit_part["variant"] != variant {
            continue;
        }
        let field = |kind, name: &str| {
            component(kind).and_then(|c| c[name].as_str()).filter(|s| !s.is_empty()).map(str::to_owned)
                .ok_or_else(|| format!("{part}/{variant} has no {kind}.{name}"))
        };
        return Ok(Hand {
            bone: field("EntityAttachmentDefinitionComponent", "targetbone")?,
            model: field("ModelDefinitionComponent", "filename")?,
            program: field("VfxDefinitionComponent", "filename")?,
            hard_kill: component("VfxDefinitionComponent").is_some_and(|c| c["hardKillOnDestroy"] == true),
        });
    }
    Err(format!("HD entity has no {part}/{variant} hand"))
}

impl SkullCast {
    pub(in crate::bestiary_view) fn load(read: Read<'_>, monster: &str, entity_path: &str) -> Result<Self, String> {
        let skills = tsv_rows(&read(SKILLS_TXT)?);
        let skill = find(&skills, "*Id", &SKULL_SKILL.to_string()).ok_or("skills.txt has no DoomKnightMissile (335)")?;
        if int(skill, "srvdofunc") != Some(148) || int(skill, "cltdofunc") != Some(94) || int(skill, "lob") == Some(1) {
            return Err("DoomKnightMissile start/do behavior differs from the direct missile route".into());
        }
        let skill_name = cell(skill, "skill");
        let monstats = tsv_rows(&read(MONSTATS)?);
        let row = find(&monstats, "Id", monster).ok_or_else(|| format!("monstats.txt has no {monster}"))?;
        let slot = (1..=8).find(|i| cell(row, &format!("Skill{i}")).eq_ignore_ascii_case(skill_name))
            .ok_or_else(|| format!("{monster} has no {skill_name} slot"))?;
        let mode = cell(row, &format!("Sk{slot}mode"));
        if mode != "S1" {
            return Err(format!("{monster} {skill_name} mode {mode:?} has no qualified clip"));
        }
        let monmode = tsv_rows(&read(MONMODE)?);
        let clip = find(&monmode, "token", mode).map(|r| cell(r, "name")).filter(|s| !s.is_empty())
            .ok_or("DoomKnightMissile mode has no installed name")?;
        let monstats2 = tsv_rows(&read(MONSTATS2_TXT)?);
        let parts = find(&monstats2, "Id", cell(row, "MonStatsEx")).ok_or("missing monstats2 component row")?;
        let s3: Vec<_> = cell(parts, "S3v").trim_matches('"').split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        if s3.is_empty() {
            return Err(format!("{monster} has no S3 elemental part choices"));
        }
        let s4 = cell(parts, "S4v").trim_matches('"');
        let missiles = Tsv::parse(&read(MISSILES_TXT)?);
        let parse = |row: &Vec<String>| MissileRow::from_tsv(&missiles, row);
        let base_name = cell(skill, "srvmissilea");
        let start = missiles.rows.iter().find(|r| missiles.get(r, "Missile") == base_name).map(parse)
            .ok_or_else(|| format!("missing base missile {base_name}"))?;
        let map = json_of(read, MISSILES_JSON)?;
        let definition = json_of(read, entity_path)?;
        let mut variants = Vec::new();
        for (index, part) in s3.iter().enumerate() {
            // Legacy SrvDo148 adds the zero-based S3 component to the base ID. Installed
            // S3v ordering and missile rows corroborate the element mapping for these actors.
            let id = start.id + index as i32;
            let row = missiles.rows.iter().find(|r| missiles.get(r, "*ID").parse() == Ok(id)).map(parse)
                .ok_or_else(|| format!("{skill_name} component {part} has no missile {id}"))?;
            if row.srv_do_func != 1 || row.clt_do_func != 1 || row.range <= 0 || row.vel <= 0 {
                return Err(format!("{} has no qualified straight projectile route", row.name));
            }
            let (entity, program, offset, track_transition) = entity_program(read, &map, &row.name, skill_name)?;
            let missile_entity = json_of(read, &format!("data/hd/missiles/{entity}.json"))?;
            let hard_kill = missile_entity["entities"].as_array().into_iter().flatten()
                .flat_map(|e| e["components"].as_array().into_iter().flatten())
                .find(|c| c["type"] == "VfxDefinitionComponent" && c["filename"] == program)
                .and_then(|c| c["hardKillOnDestroy"].as_bool()).ok_or_else(|| format!("{entity}: missing VFX destruction behavior"))?;
            let mut hands = vec![hand(&definition, "special3", part)?];
            if !s4.is_empty() {
                if !s4.split(',').any(|entry| entry.trim() == *part) {
                    return Err(format!("{monster} has no matching S4 part {part}"));
                }
                hands.push(hand(&definition, "special4", part)?);
            }
            variants.push(SkullVariant { part: (*part).into(), row, entity, program, offset, track_transition, hard_kill, hands });
        }
        let dir = entity_path.strip_suffix(".json").ok_or("unexpected HD Knight entity path")?;
        let timelines = format!("{dir}/animation/combined.timelines");
        let release = match json_of(read, &timelines) {
            Ok(t) => clip_release(&t, clip),
            Err(reason) if reason.contains("not in the game storage") => Err(format!("{timelines}: no AnimationReleasePoint")),
            Err(reason) => return Err(reason),
        };
        let (release, release_source) = match release {
            Ok(release) => (release, format!("{timelines} {clip} AnimationReleasePoint")),
            Err(reason) if reason.ends_with(": no AnimationReleasePoint") => {
                let cof = format!("{}{mode}HTH", cell(row, "Code"));
                let anim = read_animdata(&read(ANIMDATA)?, &cof)?;
                let action: Vec<_> = anim.events.iter().filter(|(_, flag)| *flag == 2).collect();
                let [event] = action.as_slice() else { return Err(format!("{cof}: expected one AnimData missile event")); };
                let tick = event_tick(event.0, anim.speed).ok_or_else(|| format!("{cof}: invalid animation speed"))?;
                let time = tick as f32 / TICKS_PER_SECOND as f32;
                (Release { time, bone: String::new(), offset: [0.0; 3] }, format!("AnimData {cof} event 2 frame {} at {tick} game ticks", event.0))
            }
            Err(reason) => return Err(reason),
        };
        Ok(Self { slot, mode: mode.into(), clip: clip.into(), release, release_source, variants })
    }
}

/// The stationary receiver as drawn by the preview host.
#[derive(Clone, Copy, Debug)]
pub(in crate::bestiary_view) struct PreviewTarget {
    pub position_hd: [f32; 3],
    pub size: u8,
    pub alive: bool,
    pub hostile: bool,
    pub attackable: bool,
}

impl PreviewTarget {
    /// Directional casts can aim at empty ground. Unit-only effects must reject it.
    pub(in crate::bestiary_view) fn ground(position_hd: [f32; 3]) -> Self {
        Self { position_hd, size: 0, alive: false, hostile: false, attackable: false }
    }
}

/// A showcase target along the actual drawn actor's native local +Z root basis
/// (the same basis used by the original unit heading conversion).
#[derive(Clone, Copy, Debug)]
pub(in crate::bestiary_view) struct PreviewAim {
    pub center: [f32; 2],
    pub target: [f32; 2],
    pub forward: [f32; 2],
    receiver: Option<PreviewTarget>,
}

impl PreviewAim {
    pub(in crate::bestiary_view) fn actor_forward(world: &M4) -> Result<[f32; 2], String> {
        let forward = [world[8], world[10]];
        let length = forward[0].hypot(forward[1]);
        if !length.is_finite() || length <= f32::EPSILON {
            return Err("actor world has no horizontal source forward".into());
        }
        Ok(forward.map(|n| n / length))
    }

    pub(in crate::bestiary_view) fn from_actor_world(world: &M4, distance: f32) -> Result<Self, String> {
        let center = [world[12], world[14]];
        if !distance.is_finite() || distance <= 0.0 || center.iter().any(|n| !n.is_finite()) {
            return Err("invalid actor preview target distance or origin".into());
        }
        let forward = Self::actor_forward(world)?;
        let target = std::array::from_fn(|axis| center[axis] + forward[axis] * distance);
        Ok(Self { center, target, forward, receiver: None })
    }

    pub(in crate::bestiary_view) fn with_receiver(mut self, receiver: Option<PreviewTarget>) -> Result<Self, String> {
        if let Some(receiver) = receiver {
            if receiver.position_hd.iter().any(|n| !n.is_finite()) {
                return Err("invalid preview receiver origin".into());
            }
            self.receiver = Some(receiver);
        }
        Ok(self)
    }

    fn wall(self, row: &MissileRow) -> Result<ShowcaseWall, String> {
        ShowcaseWall::new(self.center, self.target, missile_reach(row))
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires the installed missile and Skeleton rows"]
fn installed_stationary_skeleton_contacts_keep_source_rows_and_wall_controls() {
    use glam::{Mat4, Vec3};
    use d2r_game::missile_unit_hit::collide_type_accepts;

    let game = d2r_assets::gamefiles::require();
    let monstats = tsv_rows(&game.read(MONSTATS2_TXT).unwrap());
    let skeleton = find(&monstats, "Id", "skeleton1").unwrap();
    let size = int(skeleton, "SizeX").and_then(|size| u8::try_from(size).ok()).unwrap();
    assert_eq!(int(skeleton, "SizeY"), Some(i32::from(size)));
    assert_eq!(size, 2);
    let missiles = Tsv::parse(&game.read(MISSILES_TXT).unwrap());
    for (name, id) in [
        ("shafire1", 22), ("shafire2", 23), ("shafire3", 24), ("shafire4", 25), ("shafire5", 26),
        ("glacialspike", 96), ("raven1", 135), ("undeadmissile1", 323), ("undeadmissile2", 324),
        ("undeadmissile3", 325), ("undeadmissile4", 326), ("succubusmiss", 665),
    ] {
        let row = MissileRow::find(&missiles, name).unwrap();
        assert_eq!(row.id, id);
        assert!(collide_type_accepts(row.collide_type, &TargetUnit::monster(1, [0; 2], size)));
        for yaw in [0.0, -1.17, 2.2, 3.14] {
            let mut actor = Mat4::from_rotation_y(yaw);
            let from = Vec3::new(3.625, 0.0, -2.375);
            actor.w_axis = from.extend(1.0);
            let from = from.to_array();
            // The slowest row travels 30 HD over its full source Range.
            // Put this control wall inside the range even after grid quantization.
            let aim = PreviewAim::from_actor_world(&actor.to_cols_array(), 24.0).unwrap();
            let receiver = PreviewTarget {
                position_hd: [from[0] + 14.0 * aim.forward[0], from[1], from[2] + 14.0 * aim.forward[1]],
                size, alive: true, hostile: true, attackable: true,
            };
            let flight = SkullFlight::trace_aim(&row, from, aim.with_receiver(Some(receiver)).unwrap()).unwrap();
            let End::Unit(hit) = flight.contact.end else { panic!("{name} {yaw}: {:?}", flight.contact) };
            assert!(flight.hits_receiver());
            assert!(flight.hit.removed && flight.hit.client_dispatch);
            let [x, _, z] = flight.heading();
            assert!(x * aim.forward[0] + z * aim.forward[1] > 0.99999);
            let wall = SkullFlight::trace_aim(&row, from, aim).unwrap();
            assert_eq!(wall.contact.end.kind(), d2r_game::missile_collision::EndKind::Barrier);
            assert!(!wall.hits_receiver());
            assert!(wall.contact.tick > flight.contact.tick);
            for rejected in [
                PreviewTarget { alive: false, ..receiver },
                PreviewTarget { hostile: false, ..receiver },
                PreviewTarget { attackable: false, ..receiver },
            ] {
                let negative = SkullFlight::trace_aim(&row, from, aim.with_receiver(Some(rejected)).unwrap()).unwrap();
                assert_eq!(negative.contact, wall.contact);
            }
            println!("BE5 stationary skeleton {name} id={id} yaw={yaw:.3} unit={hit:?} hit_tick={} barrier_tick={}",
                flight.contact.tick, wall.contact.tick);
        }
    }
}

fn missile_reach(row: &MissileRow) -> f32 {
    let flight_s = row.range as f32 / TICKS_PER_SECOND as f32;
    speed_world_per_s(row.vel.max(row.max_vel)) * flight_s
}

/// Host showcase barrier. `center` is given in stage-local HD coordinates. This grid is private
/// to the preview and uses the same collision bits as a source missile barrier.
pub(in crate::bestiary_view) struct ShowcaseWall {
    grid: CollisionGrid,
    origin: [f32; 2],
    pub center: [f32; 2],
}

impl ShowcaseWall {
    pub(in crate::bestiary_view) fn new(caster: [f32; 2], target: [f32; 2], reach_hd: f32) -> Result<Self, String> {
        Self::build(caster, Some(target), reach_hd)
    }

    pub(super) fn open_ground(caster: [f32; 2], reach_hd: f32) -> Result<(CollisionGrid, [f32; 2]), String> {
        let floor = Self::build(caster, None, reach_hd)?;
        Ok((floor.grid, floor.origin))
    }

    fn build(caster: [f32; 2], barrier: Option<[f32; 2]>, reach_hd: f32) -> Result<Self, String> {
        let target = barrier.unwrap_or(caster);
        let aim = [target[0] - caster[0], target[1] - caster[1]];
        if !reach_hd.is_finite() || reach_hd <= 0.0 || aim.iter().any(|n| !n.is_finite()) || (barrier.is_some() && aim == [0.0; 2]) {
            return Err("invalid showcase wall placement".into());
        }
        let unit = HD_UNITS_PER_CELL as f32;
        let axis = usize::from(aim[1].abs() > aim[0].abs());
        let span = (reach_hd / unit).ceil() as u32;
        let cells = span.checked_mul(2).and_then(|n| n.checked_add(3)).filter(|n| *n <= 1024)
            .ok_or("showcase wall collision window exceeds its bound")?;
        let origin = caster.map(|n| (n / unit).floor() * unit - (span + 1) as f32 * unit);
        let at = ((target[axis] - origin[axis]) / unit).floor();
        if at <= 0.0 || at >= (cells - 1) as f32 {
            return Err("showcase wall lies outside its collision window".into());
        }
        let wall_cell = at as usize;
        let len = (cells * cells) as usize;
        let mut grid = CollisionGrid { width: cells, height: cells, flags: vec![0; len], known: vec![1; len], sha256: String::new() };
        if barrier.is_none() { return Ok(Self { grid, origin, center: caster }); }
        for along in 0..cells as usize {
            let index = if axis == 0 { along * cells as usize + wall_cell } else { wall_cell * cells as usize + along };
            grid.flags[index] = mask::MISSILE_BARRIER;
        }
        let mut center = target;
        center[axis] = origin[axis] + (at + 0.5) * unit;
        Ok(Self { grid, origin, center })
    }
}

pub(in crate::bestiary_view) struct SkullFlight {
    positions: Vec<[f32; 3]>,
    heading: [f32; 3],
    steered: Vec<[f32; 3]>,
    release_relative: Option<[f32; 3]>,
    pub contact: Contact,
    pub hit: HitResult,
    pub impact: [f32; 3],
}

impl SkullFlight {
    pub(in crate::bestiary_view) fn trace(row: &MissileRow, from: [f32; 3], wall: &ShowcaseWall) -> Result<Self, String> {
        Self::trace_target(row, from, wall, wall.center, None, None)
    }

    pub(in crate::bestiary_view) fn trace_aim(row: &MissileRow, from: [f32; 3], aim: PreviewAim) -> Result<Self, String> {
        let wall = aim.wall(row)?;
        let target = aim.receiver.map_or(aim.target, |r| [r.position_hd[0], r.position_hd[2]]);
        Self::trace_target(row, from, &wall, target, aim.receiver, None)
    }

    pub(super) fn trace_spirit(source: &BoneSpiritSource, from: [f32; 3], aim: PreviewAim) -> Result<Self, String> {
        let wall = aim.wall(&source.row)?;
        let target = aim.receiver.map_or(aim.target, |r| [r.position_hd[0], r.position_hd[2]]);
        Self::trace_target(&source.row, from, &wall, target, aim.receiver, Some(source))
    }

    pub(super) fn open_receiver(row: &MissileRow, from: [f32; 3], aim: [f32; 2], receiver: PreviewTarget) -> Result<Self, String> {
        let floor = ShowcaseWall::build([from[0], from[2]], None, missile_reach(row))?;
        Self::trace_target(row, from, &floor, aim, Some(receiver), None)
    }

    fn trace_target(row: &MissileRow, from: [f32; 3], wall: &ShowcaseWall, aim: [f32; 2],
        receiver: Option<PreviewTarget>, guide: Option<&BoneSpiritSource>) -> Result<Self, String>
    {
        let world = |p| {
            let [x, z] = q16_to_world(p);
            [x + wall.origin[0], from[1], z + wall.origin[1]]
        };
        let start = world_to_q16(from[0] - wall.origin[0], from[2] - wall.origin[1]);
        let end = world_to_q16(aim[0] - wall.origin[0], aim[1] - wall.origin[1]);
        let dir = aim_q12(start, end);
        if dir == [0, 0] || row.range <= 0 || row.vel <= 0 {
            return Err("invalid skull trajectory".into());
        }
        let mut tracer = MissileTracer::new(row, start, dir, None, UnknownPolicy::Block);
        let d = dir.map(|q| q as f32);
        let length = d[0].hypot(d[1]);
        let heading = [d[0] / length, 0.0, d[1] / length];
        let mut positions = vec![world(start)];
        let mut steered = Vec::new();
        let lock = guide.zip(receiver.filter(|r| r.alive && r.attackable && r.hostile))
            .map(|(source, r)| (source, cell_of(end), r.size));
        let mut unit = receiver.map(|receiver| {
            let [x, _, z] = receiver.position_hd;
            let mut unit = TargetUnit::monster(RECEIVER_ID, [0; 2], receiver.size)
                .at_world(x - wall.origin[0], z - wall.origin[1]);
            unit.alive = receiver.alive;
            unit.attackable = receiver.attackable;
            unit.hostile_to_owner = receiver.hostile;
            unit
        });
        let owner = UnitRef { kind: UnitType::Monster, id: 0 };
        // map_monster_missile's existing ToHit rule rolls against players only.
        let mut contact_handler = UnitContact::new(row, unit.as_mut_slice(), Some(owner), AlwaysHit);
        let contact = loop {
            if let Some((source, target, size)) = lock {
                let cell = cell_of(tracer.pos);
                let clearance = i64::from(tracer.size / 2) + i64::from(size / 2);
                let [x, z] = std::array::from_fn(|i| ((cell[i] - target[i]).abs() - clearance).max(0));
                let distance = (x.max(z) + x.min(z) / 2) as i32;
                if source.client_reaim(tracer.frame, Some(distance)) {
                    tracer.dir_q12 = aim_to_cell_q12(tracer.pos, target);
                }
                let [x, z] = tracer.dir_q12;
                steered.push([x as f32 / 4096.0, 0.0, z as f32 / 4096.0]);
            }
            contact_handler.frames_left = tracer.frame - 1;
            let mut probe = |query| contact_handler.probe(query);
            match tracer.tick(&wall.grid, receiver.map(|_| &mut probe as _)) {
                TickOutcome::Moving(position) => positions.push(world(position)),
                TickOutcome::Ended(contact) if matches!(contact.end, End::Unit(_))
                    && !contact_handler.outcomes.last().is_some_and(|hit| hit.removed) =>
                    positions.push(world(contact.pos_q16)),
                TickOutcome::Ended(contact) => break contact,
            }
        };
        let impact = world(contact.pos_q16);
        let hit = hit_result(row, contact.end.kind());
        positions.push(impact);
        Ok(Self { positions, heading, steered, release_relative: None, contact, hit, impact })
    }

    pub(in crate::bestiary_view) fn position(&self, age_s: f64) -> Option<[f32; 3]> {
        if !age_s.is_finite() || age_s < 0.0 || age_s >= self.contact.time_s() {
            return None;
        }
        let tick = age_s * f64::from(TICKS_PER_SECOND);
        let index = tick.floor() as usize;
        let position = self.positions[index];
        let next = self.positions[index + 1];
        let fraction = tick.fract() as f32;
        Some(std::array::from_fn(|axis| position[axis] + (next[axis] - position[axis]) * fraction))
    }

    pub(in crate::bestiary_view) fn start(&self) -> [f32; 3] {
        self.positions[0]
    }

    pub(in crate::bestiary_view) fn heading(&self) -> [f32; 3] {
        self.heading
    }

    pub(super) fn heading_at(&self, age: f64) -> [f32; 3] {
        let tick = (age * f64::from(TICKS_PER_SECOND)) as usize;
        self.steered.get(tick).or_else(|| self.steered.last()).copied().unwrap_or(self.heading)
    }

    pub(super) fn hits_receiver(&self) -> bool {
        matches!(self.contact.end, End::Unit(hit) if hit.unit == RECEIVER_ID)
    }

    /// Same TrackReleasePoint interpolation as the gameplay cast adapter. The source offset at
    /// release comes from the exact posed bone and authored release point supplied by the host.
    pub(in crate::bestiary_view) fn emitter_at(&self, variant: &SkullVariant, seconds: f64) -> [f32; 3] {
        self.tracked_position(variant.offset, variant.track_transition, seconds)
    }

    /// Attach the authored TrackReleasePoint emitter of `spawn` to a traced flight.
    pub(super) fn with_release(mut self, spawn: SkullSpawn) -> Self {
        self.release_relative = spawn.release.map(|p| std::array::from_fn(|i| p[i] - spawn.origin[i]));
        self
    }

    pub(in crate::bestiary_view) fn tracked_position(&self, entity_offset: [f32; 3], transition: Option<f32>, seconds: f64) -> [f32; 3] {
        let pos = self.position(seconds).unwrap_or(self.impact);
        let offset = match transition.zip(self.release_relative) {
            Some((transition, release)) if transition > 0.0 => {
                let w = (seconds / f64::from(transition)).clamp(0.0, 1.0) as f32;
                std::array::from_fn(|i| w * entity_offset[i] + (1.0 - w) * release[i])
            }
            _ => entity_offset,
        };
        std::array::from_fn(|i| pos[i] + offset[i])
    }
}

#[derive(Clone, Copy)]
pub(in crate::bestiary_view) struct SkullSpawn {
    pub origin: [f32; 3],
    pub release: Option<[f32; 3]>,
}

/// A flight and its cue edges belong to one activity serial. Replacing or dropping this value
/// cancels it. Each replay keeps the chosen elemental part, as on a single live monster.
pub(in crate::bestiary_view) struct SkullPlayback {
    wall: ShowcaseWall,
    serial: u64,
    cycle: Option<u64>,
    flight: Option<SkullFlight>,
    ended: bool,
}

pub(in crate::bestiary_view) struct SkullFrame<'a> {
    pub cycle: u64,
    pub age_s: f64,
    pub flight: Option<&'a SkullFlight>,
    pub position: Option<[f32; 3]>,
    pub started: bool,
    pub ended: bool,
    pub end: Option<&'a SkullFlight>,
}

impl SkullFrame<'_> {
    pub(super) fn receiver_contact_time(&self, elapsed: f64) -> Option<f64> {
        let flight = self.end.filter(|flight| flight.hits_receiver())?;
        Some(elapsed - self.age_s + flight.contact.time_s())
    }
}

impl SkullPlayback {
    pub(in crate::bestiary_view) fn new(serial: u64, caster: [f32; 2], target: [f32; 2], row: &MissileRow) -> Result<Self, String> {
        let wall = ShowcaseWall::new(caster, target, missile_reach(row))?;
        Ok(Self { wall, serial, cycle: None, flight: None, ended: false })
    }

    pub(in crate::bestiary_view) fn trace(&self, row: &MissileRow, origin: [f32; 3]) -> Result<SkullFlight, String> {
        SkullFlight::trace(row, origin, &self.wall)
    }

    pub(in crate::bestiary_view) fn serial(&self) -> u64 {
        self.serial
    }

    pub(in crate::bestiary_view) fn wall(&self) -> &ShowcaseWall {
        &self.wall
    }

    /// Include the full lifetime and one contact tick before host replay, so a short cast clip
    /// cannot cancel its own projectile. In-game release and flight use their independent clocks.
    pub(in crate::bestiary_view) fn cycle_s(release_s: f32, clip_s: f32, variant: &SkullVariant) -> f64 {
        Self::missile_period(release_s, clip_s, &variant.row)
    }

    pub(in crate::bestiary_view) fn missile_period(release_s: f32, clip_s: f32, row: &MissileRow) -> f64 {
        let flight = f64::from(row.range + 1) / f64::from(TICKS_PER_SECOND);
        f64::from(clip_s).max(f64::from(release_s) + flight)
    }

    pub(in crate::bestiary_view) fn update(
        &mut self,
        elapsed_s: f64,
        release_s: f32,
        clip_s: f32,
        row: &MissileRow,
        release_at: impl FnOnce() -> Result<SkullSpawn, String>,
    ) -> Result<SkullFrame<'_>, String> {
        let elapsed = loop_time(elapsed_s, Self::missile_period(release_s, clip_s, row))?;
        self.update_cycle(elapsed, release_s, row, || Ok((release_at()?, None)))
    }

    pub(in crate::bestiary_view) fn update_with_aim(
        &mut self, elapsed_s: f64, release_s: f32, clip_s: f32, row: &MissileRow,
        release_at: impl FnOnce() -> Result<(SkullSpawn, PreviewAim), String>,
    ) -> Result<SkullFrame<'_>, String> {
        let elapsed = loop_time(elapsed_s, Self::missile_period(release_s, clip_s, row))?;
        self.update_cycle(elapsed, release_s, row, || {
            let (spawn, aim) = release_at()?;
            Ok((spawn, Some(aim)))
        })
    }

    pub(super) fn update_cycle(
        &mut self, (cycle, local_s): (u64, f64), release_s: f32, row: &MissileRow,
        release_at: impl FnOnce() -> Result<(SkullSpawn, Option<PreviewAim>), String>,
    ) -> Result<SkullFrame<'_>, String> {
        if self.cycle != Some(cycle) {
            self.cycle = Some(cycle);
            self.flight = None;
            self.ended = false;
        }
        let age = local_s - f64::from(release_s);
        let mut started = false;
        if self.flight.is_none() && age >= 0.0 {
            let (spawn, aim) = release_at()?;
            let mut flight = match aim {
                Some(aim) => SkullFlight::trace_aim(row, spawn.origin, aim)?,
                None => self.trace(row, spawn.origin)?,
            };
            flight.release_relative = spawn.release.map(|p| std::array::from_fn(|i| p[i] - spawn.origin[i]));
            started = age < flight.contact.time_s();
            self.flight = Some(flight);
        }
        let position = self.flight.as_ref().and_then(|flight| flight.position(age));
        let end = self.flight.as_ref().filter(|flight| age >= flight.contact.time_s());
        let ended = end.is_some() && !self.ended;
        self.ended |= end.is_some();
        Ok(SkullFrame { cycle, age_s: age, flight: self.flight.as_ref(), position, started, ended, end })
    }
}


fn loop_time(elapsed_s: f64, period: f64) -> Result<(u64, f64), String> {
    if !elapsed_s.is_finite() || elapsed_s < 0.0 || !period.is_finite() || period <= 0.0 {
        return Err("invalid skull playback time".into());
    }
    Ok(((elapsed_s / period).floor() as u64, elapsed_s.rem_euclid(period)))
}
