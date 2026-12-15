//! The server's objects in the grid the hero's path is planned on.
//!
//! The map grid starts with DS1 preset objects in mode 0. Overlay server assignments and
//! mode updates to account for additional objects, opened doors and broken barrels. The
//! 1.14d model below has unverified retail D2R parity.
//!
//! - A 0x51 assignment blocks according to `HasCollision[mode]`. Use `d2r_game::objcol`
//!   for the mask and footprint. Track each GUID, record, subtile and mode in [`ServerObjects`].
//! - A 0x0E update can free a nonblocking footprint immediately. An operation can also
//!   transition to mode 2 after `FrameCnt1 + 1` game frames if the row has `Mode2`. Clear
//!   the footprint if `HasCollision[2]` is false. Apply door updates immediately, regardless
//!   of animation progress.
//! - Clear nonblocking assignments before stamping blockers in [`ServerObjects::planner`]
//!   so shared cells retain the remaining objects' masks.
//! - **HOST POLICY:** a removed object (0x0A) frees its footprint. The object left the client's rooms; the plan
//!   has no other source for it.
//! - Off switch: `D2R_MOVE_OBJECTS=0` (the plan grid alone, as before).
//! - UNRESOLVED: objects the server never sent (outside the streamed rooms) are absent; a long path into such a
//!   room is planned without them, as in the classic client.

use std::collections::HashMap;
use std::sync::Arc;

use d2r_game::click_path::WalkPlanner;
use d2r_game::objcol::{self, ObjectCollisionRow, ObjectCollisionTable};
use d2_gs::d2gs::WorldEvent;
use d2_gs::skill_casts::CastPacket;

const UNIT_OBJECT: u8 = 2;
/// One game frame (25 per second).
const FRAME_MS: u64 = 40;
const MODE_OPERATING: u8 = 1;
const MODE_OPENED: u8 = 2;

fn on() -> bool {
    std::env::var("D2R_MOVE_OBJECTS").map_or(true, |v| v != "0")
}

/// objects.txt columns for the end of an operation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Operate {
    /// `Mode2`: the row has an opened mode.
    opens: bool,
    /// `FrameCnt1`.
    frames: u64,
}

/// The object rows by record: collision columns and the operating animation.
#[derive(Clone, Debug, Default)]
pub struct ObjectRows {
    table: ObjectCollisionTable,
    operate: Vec<Operate>,
}

impl ObjectRows {
    /// Parse objects.txt (the record index of `ObjectCollisionTable`: the `Expansion` row is no record).
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let table = ObjectCollisionTable::parse(bytes)?;
        let text = String::from_utf8_lossy(bytes);
        let mut lines = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
        let header: Vec<&str> = lines.next().ok_or("empty objects.txt")?.split('\t').collect();
        let col = |name: &str| header.iter().position(|h| *h == name).ok_or(format!("objects.txt has no column {name}"));
        let (class, mode2, frames) = (col("Class")?, col("Mode2")?, col("FrameCnt1")?);
        let operate: Vec<Operate> = lines
            .filter(|l| !l.is_empty())
            .filter_map(|line| {
                let f: Vec<&str> = line.split('\t').collect();
                let s = |c: usize| f.get(c).map_or("", |v| v.trim());
                let n = |c: usize| s(c).parse::<i64>().unwrap_or(0);
                (s(class) != "Expansion").then(|| Operate { opens: n(mode2) != 0, frames: n(frames).max(0) as u64 })
            })
            .collect();
        if operate.len() != table.rows.len() {
            return Err(format!("objects.txt: {} operate rows for {} collision rows", operate.len(), table.rows.len()));
        }
        Ok(Self { table, operate })
    }

    fn row(&self, record: u16) -> Option<(&ObjectCollisionRow, Operate)> {
        Some((self.table.row(i32::from(record))?, *self.operate.get(usize::from(record))?))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Object {
    record: u16,
    at: [u16; 2],
    mode: u8,
    /// Play time (ms) the operating animation ends on the server (`FrameCnt1 + 1` frames after the 0x0E).
    opens_at: Option<u64>,
    /// The footprint blocks (the stamp's last answer; a change bumps the revision).
    blocks: bool,
}

/// What one stamp did (trace and tests).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    /// Blocking objects whose footprint added a player-blocking cell to the plan grid.
    pub added: usize,
    /// Blocking objects the plan grid already blocked (its preset stamp).
    pub known: usize,
    /// Objects in a non-blocking mode whose footprint was freed in the plan grid.
    pub freed: usize,
    /// Objects without collision in the plan grid and in their mode.
    pub passable: usize,
    /// Records without an objects.txt row.
    pub unknown: usize,
}

/// The server's objects of the streamed rooms and the plan grid stamped with them.
#[derive(Debug, Default)]
pub struct ServerObjects {
    /// None: objects.txt not read yet. Some(None): unavailable (the plan grid is used as it is).
    rows: Option<Option<Arc<ObjectRows>>>,
    objects: HashMap<u32, Object>,
    /// Bumped by every change of a footprint's state.
    revision: u64,
    /// The stamp of (base planner, revision).
    stamped: Option<(WalkPlanner, u64, WalkPlanner)>,
    off: bool,
}

impl ServerObjects {
    pub fn from_env() -> Self {
        Self { off: !on(), ..Self::default() }
    }

    /// Tests: a tracker over given rows.
    #[cfg(test)]
    pub fn with_rows(rows: ObjectRows) -> Self {
        Self { rows: Some(Some(Arc::new(rows))), ..Self::default() }
    }

    fn rows(&mut self) -> Option<Arc<ObjectRows>> {
        self.rows
            .get_or_insert_with(|| {
                let rows = d2r_assets::gamefiles::active()
                    .ok_or_else(|| "no game files".to_owned())
                    .and_then(|f| f.read(crate::stash_pick::OBJECTS_TXT).map_err(|e| e.to_string()))
                    .and_then(|bytes| ObjectRows::parse(&bytes));
                match rows {
                    Ok(rows) => Some(Arc::new(rows)),
                    Err(e) => {
                        eprintln!("move: objects.txt unavailable ({e}): the walk grid keeps the plan's objects only");
                        None
                    }
                }
            })
            .clone()
    }

    fn blocks(rows: &ObjectRows, o: &Object, now: u64) -> bool {
        let Some((row, operate)) = rows.row(o.record) else { return false };
        let opened = o.mode == MODE_OPERATING && operate.opens && o.opens_at.is_some_and(|at| now >= at);
        row.blocks_in_mode(usize::from(if opened { MODE_OPENED } else { o.mode }))
    }

    fn opens_at(rows: &ObjectRows, record: u16, mode: u8, now: u64) -> Option<u64> {
        let (_, op) = rows.row(record)?;
        (mode == MODE_OPERATING && op.opens).then(|| now + (op.frames + 1) * FRAME_MS)
    }

    /// 0x51 assignments, 0x0E modes, removals and a new act or an unload.
    pub fn observe(&mut self, event: &WorldEvent, now: u64) {
        if self.off {
            return;
        }
        match event {
            WorldEvent::UnloadComplete | WorldEvent::ActLoaded { .. } => {
                if !self.objects.is_empty() {
                    self.objects.clear();
                    self.revision += 1;
                }
            }
            WorldEvent::Object(a) => {
                let Some(rows) = self.rows() else { return };
                let opens_at = Self::opens_at(&rows, a.class, a.mode, now);
                let mut o = Object { record: a.class, at: [a.position.x, a.position.y], mode: a.mode, opens_at, blocks: false };
                o.blocks = Self::blocks(&rows, &o, now);
                if self.objects.insert(a.guid, o) != Some(o) {
                    self.revision += 1;
                }
            }
            WorldEvent::Cast(CastPacket::ObjectState { unit_type, unit_id, anim_mode, .. }) if *unit_type == UNIT_OBJECT => {
                let Some(rows) = self.rows() else { return };
                let Some(o) = self.objects.get_mut(unit_id) else { return };
                let Ok(mode) = u8::try_from(*anim_mode) else { return };
                o.mode = mode;
                o.opens_at = Self::opens_at(&rows, o.record, mode, now);
                let blocks = Self::blocks(&rows, o, now);
                if blocks != o.blocks {
                    eprintln!("move: object {unit_id} record {} at {:?} mode {mode}: {}", o.record, o.at, if blocks { "blocks" } else { "free" });
                    o.blocks = blocks;
                    self.revision += 1;
                }
            }
            WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed { unit }) if unit.unit_type == UNIT_OBJECT => {
                if self.objects.remove(&unit.id.0).is_some() {
                    self.revision += 1;
                }
            }
            _ => {}
        }
    }

    /// The operating animations that ended by `now`.
    fn tick(&mut self, now: u64) {
        if !self.objects.values().any(|o| o.opens_at.is_some_and(|at| now >= at)) {
            return;
        }
        let Some(rows) = self.rows() else { return };
        for (guid, o) in &mut self.objects {
            if !o.opens_at.is_some_and(|at| now >= at) {
                continue;
            }
            let blocks = Self::blocks(&rows, o, now);
            // the end is applied once: the mode 2 answer stays
            if rows.row(o.record).is_some_and(|(_, op)| op.opens) {
                o.mode = MODE_OPENED;
            }
            o.opens_at = None;
            if blocks != o.blocks {
                eprintln!("move: object {guid} record {} at {:?} opened: {}", o.record, o.at, if blocks { "blocks" } else { "free" });
                o.blocks = blocks;
                self.revision += 1;
            }
        }
    }

    /// The plan grid with the server's objects: `base` itself while there is nothing to stamp, else one stamped
    /// copy per (base, object revision).
    pub fn planner(&mut self, base: Option<WalkPlanner>, now: u64) -> Option<WalkPlanner> {
        let base = base?;
        if self.off || self.objects.is_empty() {
            return Some(base);
        }
        self.tick(now);
        if let Some((of, revision, stamped)) = &self.stamped {
            if of.same(&base) && *revision == self.revision {
                return Some(stamped.clone());
            }
        }
        let Some(rows) = self.rows() else { return Some(base) };
        let (grid, stamp) = self.stamp(&rows, &base);
        if move_trace() {
            eprintln!(
                "move: walk grid objects revision {}: {} objects, {} added, {} in the plan, {} freed, {} passable, {} unknown",
                self.revision, self.objects.len(), stamp.added, stamp.known, stamp.freed, stamp.passable, stamp.unknown
            );
        }
        let stamped = WalkPlanner { grid: Arc::new(grid), origin: base.origin };
        self.stamped = Some((base, self.revision, stamped.clone()));
        Some(stamped)
    }

    fn stamp(&self, rows: &ObjectRows, base: &WalkPlanner) -> (d2r_game::walkability::CollisionGrid, Stamp) {
        use d2r_game::walkability::PLAYER_BLOCK_BITS;
        let mut grid = (*base.grid).clone();
        let mut stamp = Stamp::default();
        let cell = |o: &Object| [i64::from(o.at[0]) - base.origin[0], i64::from(o.at[1]) - base.origin[1]];
        let footprint = |grid: &d2r_game::walkability::CollisionGrid, o: &Object, row: &ObjectCollisionRow, all: bool| {
            let (lo, hi) = objcol::bounding_box(cell(o), row.size);
            let mut cells = (lo[1]..=hi[1]).flat_map(|z| (lo[0]..=hi[0]).map(move |x| (x, z)));
            let blocked = |(x, z): (i64, i64)| grid.bits(x, z).is_some_and(|b| b & PLAYER_BLOCK_BITS & row.mask() != 0);
            if all { cells.all(blocked) } else { cells.any(blocked) }
        };
        // freed first: a shared cell of a blocking object is stamped again below
        for o in self.objects.values().filter(|o| !o.blocks) {
            match rows.row(o.record) {
                None => stamp.unknown += 1,
                Some((row, _)) if row.size[0] != 0 && row.size[1] != 0 && footprint(&grid, o, row, false) => {
                    objcol::free(&mut grid, cell(o), row);
                    stamp.freed += 1;
                }
                Some(_) => stamp.passable += 1,
            }
        }
        for o in self.objects.values().filter(|o| o.blocks) {
            let Some((row, _)) = rows.row(o.record) else { continue };
            if row.mask() & PLAYER_BLOCK_BITS == 0 {
                // a town portal's corpse bit: nothing a player path reads
                stamp.passable += 1;
            } else if footprint(&grid, o, row, true) {
                stamp.known += 1;
            } else {
                objcol::block(&mut grid, cell(o), row);
                stamp.added += 1;
            }
        }
        (grid, stamp)
    }

    /// The free-line test of an interaction (`movement` module note "Free line"): the act sub-tile, objects.txt
    /// size and collision mask of the object `guid` while its footprint blocks. None: the object or objects.txt is
    /// not known here. Some(None): its mode does not block.
    pub fn own_collision(&mut self, guid: u32) -> Option<Option<([u16; 2], [u32; 2], u16)>> {
        let rows = self.rows()?;
        let o = self.objects.get(&guid)?;
        let (row, _) = rows.row(o.record)?;
        Some(o.blocks.then(|| (o.at, row.size, row.mask())))
    }

    /// Tests and the trace: the tracked objects.
    pub fn len(&self) -> usize {
        self.objects.len()
    }
}

fn move_trace() -> bool {
    std::env::var_os("D2R_MOVE_TRACE").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::world_objects::ObjectAssign;

    /// objects.txt with the columns the port reads: record 0 a barrel (blocks in mode 0 only), record 1 a chest
    /// (blocks in every mode), record 2 a door (blocks closed), record 3 a 3 x 3 object opened by its operation.
    fn rows() -> ObjectRows {
        let head = "Class\tName\tSizeX\tSizeY\tHasCollision0\tHasCollision1\tHasCollision2\tHasCollision3\tHasCollision4\tHasCollision5\tHasCollision6\tHasCollision7\tIsDoor\tBlocksVis\tBlockMissile\tSubClass\tMode2\tFrameCnt1";
        let text = [
            head,
            "barrel\tBarrel\t1\t1\t1\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t1\t10",
            "chest\tChest\t1\t1\t1\t1\t1\t0\t0\t0\t0\t0\t0\t0\t0\t0\t1\t8",
            "Expansion",
            "door\tDoor\t1\t3\t1\t0\t0\t0\t0\t0\t0\t0\t1\t1\t1\t0\t1\t5",
            "gate\tGate\t3\t3\t1\t1\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t1\t9",
        ]
        .join("\r\n");
        ObjectRows::parse(text.as_bytes()).unwrap()
    }

    fn assign(guid: u32, class: u16, mode: u8, at: [u16; 2]) -> WorldEvent {
        let mut p = vec![0x51, 2];
        p.extend(guid.to_le_bytes());
        p.extend(class.to_le_bytes());
        p.extend(at[0].to_le_bytes());
        p.extend(at[1].to_le_bytes());
        p.extend([mode, 0]);
        WorldEvent::Object(ObjectAssign::parse(&p).unwrap())
    }

    fn state(guid: u32, mode: u32) -> WorldEvent {
        WorldEvent::Cast(CastPacket::ObjectState { unit_type: UNIT_OBJECT, unit_id: guid, message: 0, targetable: true, anim_mode: mode })
    }

    fn base() -> WalkPlanner {
        crate::play::movement::tests::planner(|_, _| false)
    }

    fn open(p: &WalkPlanner, at: [u16; 2]) -> bool {
        p.grid.cell_open(i64::from(at[0]) - p.origin[0], i64::from(at[1]) - p.origin[1])
    }

    /// A barrel the server placed blocks its sub-tile in the hero's grid; the plan grid itself stays as it was, the
    /// server's path then goes around the barrel, and the broken barrel (0x0E mode 1) is free again.
    #[test]
    fn a_server_object_blocks_the_walk_grid_until_its_mode_frees_it() {
        let base = base();
        let mut s = ServerObjects::with_rows(rows());
        assert!(s.planner(Some(base.clone()), 0).unwrap().same(&base), "no objects: the plan grid itself");
        s.observe(&assign(7, 0, 0, [5000, 5005]), 0);
        let stamped = s.planner(Some(base.clone()), 0).unwrap();
        assert!(!stamped.same(&base));
        assert!(!open(&stamped, [5000, 5005]) && open(&base, [5000, 5005]));
        assert!(s.planner(Some(base.clone()), 40).unwrap().same(&stamped), "one stamped copy per revision");
        let straight = base.server_path([5000, 5000], [5000, 5010]).unwrap();
        let around = stamped.server_path([5000, 5000], [5000, 5010]).unwrap();
        assert_eq!(around.points.last(), Some(&[5000, 5010]));
        assert_ne!(around.points, straight.points, "the path leaves the straight line at the barrel");
        s.observe(&state(7, 1), 100);
        assert!(open(&s.planner(Some(base.clone()), 100).unwrap(), [5000, 5005]), "HasCollision1 = 0");
        // a chest blocks in every mode; a removed object frees its footprint
        s.observe(&assign(8, 1, 0, [5002, 5005]), 200);
        s.observe(&state(8, 1), 300);
        assert!(!open(&s.planner(Some(base.clone()), 5_000).unwrap(), [5002, 5005]));
        s.observe(&WorldEvent::UnloadComplete, 6_000);
        assert!(s.planner(Some(base.clone()), 6_000).unwrap().same(&base));
    }

    /// An operated object keeps its footprint through the operating animation and frees it `FrameCnt1 + 1` frames
    /// later when mode 2 has `HasCollision2` = 0.
    #[test]
    fn an_operated_object_frees_its_footprint_at_the_end_of_its_animation() {
        let base = base();
        let mut s = ServerObjects::with_rows(rows());
        s.observe(&assign(9, 3, 0, [5010, 5010]), 0);
        for at in [[5009, 5009], [5010, 5010], [5011, 5011]] {
            assert!(!open(&s.planner(Some(base.clone()), 0).unwrap(), at), "3 x 3 from (x - 1, y - 1)");
        }
        assert!(open(&s.planner(Some(base.clone()), 0).unwrap(), [5012, 5010]));
        s.observe(&state(9, 1), 1_000);
        assert!(!open(&s.planner(Some(base.clone()), 1_000 + 9 * 40).unwrap(), [5010, 5010]), "still operating");
        assert!(open(&s.planner(Some(base.clone()), 1_000 + 10 * 40).unwrap(), [5010, 5010]), "FrameCnt1 + 1 frames");
    }

    /// A door of the plan (stamped closed there) the server sends open is passable; closed again it blocks.
    #[test]
    fn an_open_door_frees_the_plans_preset_stamp() {
        let plain = base();
        let rows = rows();
        let mut grid = (*plain.grid).clone();
        objcol::block(&mut grid, [5000 - plain.origin[0], 5005 - plain.origin[1]], rows.row(2).unwrap().0);
        let base = WalkPlanner { grid: Arc::new(grid), origin: plain.origin };
        for y in 5004..=5006 {
            assert!(!open(&base, [5000, y]), "1 x 3 from (x, y - 1)");
        }
        let mut s = ServerObjects::with_rows(rows);
        s.observe(&assign(3, 2, 2, [5000, 5005]), 0);
        let stamped = s.planner(Some(base.clone()), 0).unwrap();
        for y in 5004..=5006 {
            assert!(open(&stamped, [5000, y]), "the server's door is open: the plan's stamp is freed");
        }
        s.observe(&state(3, 0), 100);
        assert!(!open(&s.planner(Some(base.clone()), 100).unwrap(), [5000, 5005]), "closed again");
        // a wall under an open door stays a wall
        let walled = crate::play::movement::tests::planner(|x, y| (x, y) == (5000, 5005));
        s.observe(&state(3, 2), 200);
        assert!(!open(&s.planner(Some(walled), 200).unwrap(), [5000, 5005]));
    }

    /// Doors with HasCollision1 = 1 (such as Act I wooden doors and Act II tomb doors) that enter
    /// mode 1 (operating) via 0x0E or stream in mode 1 via 0x51 must transition to mode 2 and free
    /// their collision after FrameCnt1 + 1 frames instead of remaining permanently blocked.
    #[test]
    fn an_operating_door_or_streamed_operating_object_frees_after_its_frames() {
        let head = "Class\tName\tSizeX\tSizeY\tHasCollision0\tHasCollision1\tHasCollision2\tHasCollision3\tHasCollision4\tHasCollision5\tHasCollision6\tHasCollision7\tIsDoor\tBlocksVis\tBlockMissile\tSubClass\tMode2\tFrameCnt1";
        let text = [
            head,
            "tomb_door\tDoor\t1\t3\t1\t1\t0\t1\t0\t0\t0\t0\t1\t1\t1\t0\t1\t8",
            "gate\tGate\t3\t3\t1\t1\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t1\t4",
        ]
        .join("\r\n");
        let rows = ObjectRows::parse(text.as_bytes()).unwrap();
        let base = base();
        let mut s = ServerObjects::with_rows(rows);

        // Door starts closed (mode 0), then receives 0x0E mode 1 (operating).
        s.observe(&assign(11, 0, 0, [5000, 5005]), 0);
        assert!(!open(&s.planner(Some(base.clone()), 0).unwrap(), [5000, 5005]));
        s.observe(&state(11, 1), 1_000);
        assert!(!open(&s.planner(Some(base.clone()), 1_000 + 8 * 40).unwrap(), [5000, 5005]), "still opening at FrameCnt1");
        assert!(open(&s.planner(Some(base.clone()), 1_000 + 9 * 40).unwrap(), [5000, 5005]), "freed after FrameCnt1 + 1 frames");

        // Closing cancels any pending opening timer and blocks immediately.
        s.observe(&state(11, 0), 2_000);
        assert!(!open(&s.planner(Some(base.clone()), 2_000).unwrap(), [5000, 5005]));
        s.observe(&state(11, 1), 2_100);
        s.observe(&state(11, 0), 2_140);
        assert!(!open(&s.planner(Some(base.clone()), 5_000).unwrap(), [5000, 5005]), "re-closed door stays blocked");

        // Explicit 0x0E mode 2 frees a door immediately without waiting for FrameCnt1.
        s.observe(&state(11, 2), 5_100);
        assert!(open(&s.planner(Some(base.clone()), 5_100).unwrap(), [5000, 5005]));

        // A door or operated gate streamed via 0x51 already in mode 1 opens after FrameCnt1 + 1 frames.
        s.observe(&assign(12, 0, 1, [5010, 5005]), 6_000);
        s.observe(&assign(13, 1, 1, [5020, 5005]), 6_000);
        assert!(!open(&s.planner(Some(base.clone()), 6_000 + 4 * 40).unwrap(), [5020, 5005]));
        assert!(open(&s.planner(Some(base.clone()), 6_000 + 5 * 40).unwrap(), [5020, 5005]), "streamed operating gate freed");
        assert!(!open(&s.planner(Some(base.clone()), 6_000 + 8 * 40).unwrap(), [5010, 5005]));
        assert!(open(&s.planner(Some(base.clone()), 6_000 + 9 * 40).unwrap(), [5010, 5005]), "streamed operating door freed");
    }
}
