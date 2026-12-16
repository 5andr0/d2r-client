//! clientportal round 1316: the client side of a door's server mode (0x51 / 0x0E): its shown mode, collision,
//! selectability, shadow, hover label and mode sounds, as the classic client keeps them.
//!
//! Legacy door behavior, with D2R parity unverified:
//! - A door's 0x0E supplies the targetable byte and mode. Refresh sounds and draw a shadow
//!   when `BlocksLight[mode]` is clear.
//! - [`DoorStates::set_mode`]:
//!   - mode 0 (close) while the door is Opened (2) and `FrameCnt3` is not one frame: mode 3 (the closing animation)
//!     from frame `Start0`, untargetable, the collision blocked at once;
//!   - mode 2 (open) while the door is Neutral (0) and `FrameCnt1` is not one frame: mode 1 (the opening animation)
//!     from frame `Start2`, untargetable; the collision stays until the animation ends;
//!   - else the mode is taken as sent, targetable from the 0x0E byte: a change to 2, 4 or 5 frees the collision
//!     unless the door was Opened, Special2 or Special3; a change to 0 from another mode blocks it.
//! - Each client tick ([`DoorStates::tick`]), mode 1
//!   advances `FrameDelta1` / 256 frames per tick to frame `FrameCnt1 - 1`, mode 3 counts down `FrameDelta3` / 256 per
//!   tick to frame 0. The next tick moves 1 -> 2 (frees collision) or 3 -> 0,
//!   with targetable = `Selectable[new mode]`. Frames are 8.8 fixed point (`FrameCnt` - 0x100 = the last frame).
//! - The first sound update records the mode. Later changes play the new mode's sounds.txt row
//!   at the door ([`mode_sound`]).
//! - Draw the hover label at the door's screen point plus (0, `NameOffset`). Mode 0 uses `Door`,
//!   modes 4 and 5 `BlockedDoor`, mode 6 `LockedDoor` and all others `ODoor` ([`door_label_key`]).
//! - Collision spans `SizeX` by `SizeY` subtiles from (x - SizeX / 2, y - SizeY / 2). `BlocksVis`
//!   blocks sight, `BlockMissile` blocks missiles, otherwise use ordinary object collision.
//! - The installed door and stairs records have `Lit0..7` = 0 and emit no light.
//!
//! Port: [`DoorStates`] is fed by `portal_pick::PortalBinding` (own file): 0x51 assignments, 0x0E modes,
//! removals and the client tick. It keeps the door's shown mode, collision and targetable flag, queues the mode
//! sounds (3D at the door) and gives the hover label. `door_pick` still spawns, offers and
//! presses the doors; [`DoorStates::mode`] is there for its 0x0E KNOWN DIFFERENCE.
//! - The blocked footprints ([`DoorStates::blocked`]) are logged on change. The client's local movement has no
//!   collision (HOST POLICY of the movement owner), so nothing reads them yet: a dependency, not a fallback.
//! - The HD draw of the shown mode (skinned doors, `<door>_<mode>.animation` by the state machine's `modeId`) belongs
//!   to the object host (`objects`: static models only): UNRESOLVED there.
//! - Off: `D2R_DOOR_STATE=0` (no door state, labels or door sounds).

use std::collections::BTreeMap;

/// One classic client tick (25 Hz; the D2R data guide's game frame rate).
pub const TICK_MS: u64 = 40;
/// 8.8 fixed-point frame unit.
pub const FRAME: i32 = 0x100;

pub fn enabled() -> bool {
    std::env::var("D2R_DOOR_STATE").map_or(true, |v| v.trim() != "0")
}

/// The Arreat Summit statues (474..=476) play `object_diabloseal` (sounds.txt row 2555) in mode 4
/// when the Ancient spawns. This cue can precede the regular mode sound even on the first update.
/// D2R parity is unverified. Disable with `D2R_OBJECT_SPECIAL_SOUND=0`.
pub fn special_sound(record: u16, mode: u8) -> Option<&'static str> {
    if std::env::var("D2R_OBJECT_SPECIAL_SOUND").is_ok_and(|v| v.trim() == "0") {
        return None;
    }
    match (record, mode) {
        (474..=476, 4) => Some("object_diabloseal"),
        _ => None,
    }
}

/// Installed sounds.txt HD row for an object's record and mode. The mapping is tentative for D2R.
/// `portal_pick` handles shrines and portals separately to avoid double playback.
pub fn mode_sound(record: u16, mode: u8) -> Option<&'static str> {
    let table: [Option<&'static str>; 8] = match record {
        // Doors & gates (`IsDoor` + operated gates/secret doors)
        13 | 14 | 290..=293 => [Some("object_door_metal_close"), None, Some("object_door_metal_open"), None, None, None, None, None],
        15 | 16 | 62..=64 | 74 | 75 | 294 | 295 => [Some("object_door_wood_close"), None, Some("object_door_wood_open"), None, None, None, None, None],
        23..=25 | 47 => [Some("object_door_gate_close"), None, Some("object_door_gate_open"), None, None, None, None, None],
        27 => [Some("object_door_wood_close"), Some("object_door_wood_open"), None, None, None, None, None, None],
        91 | 92 | 98 | 99 | 207 => [Some("object_door_stone"), Some("object_door_stone"), None, None, None, None, None, None],
        100 | 153 => [None, Some("object_door_duriel"), None, None, None, None, None, None],
        129 => [None, Some("object_door_secret"), None, Some("object_door_secret"), None, None, None, None],
        192 | 304..=306 => [None, Some("object_teleportpad"), Some("object_teleportpad"), None, None, None, None, None],
        194 | 195 | 366 | 386 => [None, Some("object_stairs"), None, None, None, None, None, None],
        228..=230 | 234 | 235 => [None, Some("object_door_slime"), None, Some("object_door_slime"), None, None, None, None],
        298 => [None, Some("object_door_arcane_open"), None, None, None, None, None, None],
        307..=313 => [None, Some("object_arcanerune"), None, None, None, None, None, None],
        341 => [None, Some("object_bridge_mephisto"), None, None, None, None, None, None],
        342 => [None, Some("object_door_hellgate_open"), None, None, None, None, None, None],
        449 => [None, Some("object_xtowngate"), None, None, None, None, None, None],
        508 => [None, Some("object_pendoor"), None, None, None, None, None, None],
        547 => [None, Some("object_ancientsdoor"), None, None, None, None, None, None],
        564 => [None, Some("object_summitdoor"), None, None, None, None, None, None],
        // Worldstone Chamber / Destruction's End portals (563, 565, 566, 569) use Loop=1 `object_xportalopen` /
        // `object_xportal` managed as mode-bound ambient loops in `portal_pick::load_state_audio`.
        // Quest objects (`sounds.txt` verified HD rows)
        252 => [None, Some("object_gidbinn_decoy"), None, None, None, None, None, None],
        // The statues awaken in mode 3 (sound 30). The altar (546) is silent.
        // Sound 29, `quest_ancients_cloud`, belongs to the death cloud missile's `TravelSound`.
        474..=476 => [None, None, None, Some("quest_ancients_statue"), None, None, None, None],
        558 => [None, Some("quest_anyasteam"), None, None, None, None, None, None],
        // Chests, caskets, barrels, urns, crates, baskets, racks, wells, corpses and dungeon containers.
        1 | 3 | 50 | 51 | 53 | 79 | 89 | 284 | 365 | 485..=487 | 524..=526 | 529..=534 => {
            [None, Some("object_casket"), None, None, None, None, None, None]
        }
        4 | 9 | 52 | 94 | 95 | 142 | 143 | 443..=445 | 467..=471 => {
            [None, Some("object_urn_break_1"), None, None, None, None, None, None]
        }
        5 | 6 => [None, None, Some("object_chest_large"), None, None, None, None, None],
        7 | 46 | 518 | 535 => [None, Some("object_wood_break_1"), None, None, None, None, None, None],
        8 | 193 | 357 => [None, Some("object_tome"), None, None, None, None, None, None],
        11 | 454 => [None, Some("object_barrel_explode"), None, None, None, None, None, None],
        17..=22 => [None, Some("cursor_button_click"), None, None, None, None, None, None],
        26 => [None, Some("object_gibbet_drop"), None, Some("object_gibbet_impact"), None, None, None, None],
        28 => [None, Some("object_grave"), None, None, None, None, None, None],
        54..=56 | 154 | 158 | 171 | 270..=272 | 314..=318 | 326 | 363 | 477 => {
            [None, Some("object_corpse_roll"), None, None, None, None, None, None]
        }
        57 | 58 | 178 => [None, Some("object_corpse_drop"), None, None, None, None, None, None],
        87 | 88 | 139 | 144 | 147 | 148 | 181 | 240 | 329..=336 | 371 | 375 | 387..=391 | 397 | 405..=407 | 501 | 502 | 505 => {
            [None, Some("object_chest_large"), None, None, None, None, None, None]
        }
        104 | 105 | 550 | 551 => [None, None, Some("object_armorstand"), None, None, None, None, None],
        106 | 107 | 548 | 549 => [None, None, Some("object_weaponrack"), None, None, None, None, None],
        108 => [None, None, Some("object_malus"), None, None, None, None, None],
        111 | 113 | 115 | 118 | 130 | 132 | 137 | 138 | 322 | 426 | 493 | 498 | 513 | 519 => {
            [None, Some("object_well"), Some("object_well"), None, None, None, None, None]
        }
        125 | 222 => [None, Some("object_stash_hell_2"), None, None, None, None, None, None],
        126 | 225 | 372 => [None, Some("object_skullpile_1"), None, None, None, None, None, None],
        127 => [None, Some("object_stash_hell_4"), None, None, None, None, None, None],
        128 => [None, Some("object_stash_hell_3"), None, None, None, None, None, None],
        140 | 141 | 146 | 176 | 177 | 183 | 198 | 241..=243 | 413 | 504 => {
            [None, Some("object_chest_small"), None, None, None, None, None, None]
        }
        149 => [None, Some("object_taintedsunaltar"), None, None, None, None, None, None],
        155 | 159 => [None, Some("object_stone_large"), None, None, None, None, None, None],
        169 => [None, Some("skeleton_walk_1"), None, None, None, None, None, None],
        174 | 175 => [None, Some("object_stone_small"), None, None, None, None, None, None],
        179 | 180 => [None, None, Some("object_bookshelf"), None, None, None, None, None],
        182 | 354..=356 | 455 | 466 => [None, Some("object_chest_special"), None, None, None, None, None, None],
        // `object_stash_jungle_1` redirects to Vol 0/0 `none.flac`; use audible `object_stash_jungle_2`.
        185 | 205 | 463 | 516 | 517 => [None, Some("object_stash_jungle_2"), None, None, None, None, None, None],
        186 => [None, Some("object_stash_jungle_2"), None, None, None, None, None, None],
        187 => [None, Some("object_stash_jungle_3"), None, None, None, None, None, None],
        188 => [None, Some("object_stash_jungle_4"), None, None, None, None, None, None],
        203 => [None, Some("object_stash_mephisto_1"), None, None, None, None, None, None],
        204 => [None, Some("object_stash_mephisto_2"), None, None, None, None, None, None],
        208 | 209 => [None, Some("object_basket_1"), None, None, None, None, None, None],
        223 | 224 => [None, Some("object_cocoon_1"), None, None, None, None, None, None],
        233 => [None, Some("object_stash_hell_1"), None, None, None, None, None, None],
        244 | 246 => [None, Some("object_ratnest_1"), None, None, None, None, None, None],
        247 | 248 | 289 => [None, Some("object_bed"), None, None, None, None, None, None],
        250 => [None, Some("gore_heavy_short_hd1"), None, None, None, None, None, None],
        259 | 373 | 399 => [None, Some("object_fissure_1"), None, None, None, None, None, None],
        266 => [None, Some("object_goopile_1"), None, None, None, None, None, None],
        360 | 430 | 432 | 433 | 541 | 544 => [None, Some("object_rockpile"), None, None, None, None, None, None],
        362 => [None, Some("object_dungeonbasket"), None, None, None, None, None, None],
        364 => [None, Some("object_dungeonguy"), None, None, None, None, None, None],
        367 => [None, Some("object_sewer_lever"), None, None, None, None, None, None],
        376 => [None, Some("quest_hellforge_place"), None, None, None, None, None, None],
        380 | 381 => [None, Some("object_jack_in_the_box_hd"), None, None, None, None, None, None],
        383 => [None, Some("object_damned_v1_hd"), None, None, None, None, None, None],
        384 => [None, Some("object_damned_v2_hd"), None, None, None, None, None, None],
        392..=396 => [None, Some("object_diabloseal"), None, None, None, None, None, None],
        404 => [None, Some("compellingorb_death"), None, None, None, None, None, None],
        416 | 500 => [None, Some("object_xhiddenstash"), None, None, None, Some("object_xhiddenstash"), None, None],
        418 | 419 => [None, Some("object_xbarrel"), None, None, None, None, None, None],
        420 | 431 => [None, Some("object_xwoodchest"), None, None, None, None, None, None],
        424 | 425 => [None, Some("object_burialchest"), None, None, None, None, None, None],
        448 => [None, Some("object_skel"), None, None, None, None, None, None],
        540 => [None, Some("object_xbody1"), None, None, None, None, None, None],
        545 | 556 => [None, Some("object_xbody2"), None, None, None, None, None, None],
        _ => return None,
    };
    table.get(usize::from(mode)).copied().flatten()
}

/// Localization key for the door's hover label in this mode.
pub fn door_label_key(mode: u8) -> &'static str {
    match mode {
        0 => "Door",
        4 | 5 => "BlockedDoor",
        6 => "LockedDoor",
        _ => "ODoor",
    }
}

/// One installed `IsDoor` record's columns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DoorRow {
    pub record: u16,
    /// `FrameCnt0..7` (frames), `FrameDelta0..7` (1/256 frame per tick), `Start0..7` (frames).
    pub frames: [i32; 8],
    pub delta: [i32; 8],
    pub start: [i32; 8],
    pub has_collision: [bool; 8],
    pub blocks_light: [bool; 8],
    pub selectable: [bool; 8],
    pub size: [i32; 2],
    pub name_offset: i32,
    pub blocks_vis: bool,
    pub block_missile: bool,
}

/// The `IsDoor` records of an objects.txt text (data rows without the `Expansion` separator).
pub fn door_rows(objects: &str) -> Result<BTreeMap<u16, DoorRow>, String> {
    let mut lines = objects.trim_start_matches('\u{feff}').lines();
    let header: Vec<&str> = lines.next().ok_or("objects.txt: empty")?.split('\t').map(str::trim).collect();
    let col = |n: &str| header.iter().position(|h| *h == n).ok_or_else(|| format!("objects.txt: no column {n}"));
    let per_mode = |p: &str| (0..8).map(|m| col(&format!("{p}{m}"))).collect::<Result<Vec<_>, _>>();
    let (door, sx, sy, offset, vis, missile) = (col("IsDoor")?, col("SizeX")?, col("SizeY")?, col("NameOffset")?, col("BlocksVis")?, col("BlockMissile")?);
    let (frames, delta, start, coll, light, sel) = (per_mode("FrameCnt")?, per_mode("FrameDelta")?, per_mode("Start")?, per_mode("HasCollision")?, per_mode("BlocksLight")?, per_mode("Selectable")?);
    let rows = lines.filter(|l| !l.trim().is_empty() && l.split('\t').next().map(str::trim) != Some("Expansion"));
    let mut out = BTreeMap::new();
    for (record, line) in rows.enumerate() {
        let r: Vec<&str> = line.split('\t').map(str::trim).collect();
        let int = |i: usize| r.get(i).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        if int(door) != 1 {
            continue;
        }
        let Ok(record) = u16::try_from(record) else { continue };
        let ints = |c: &[usize]| std::array::from_fn::<i32, 8, _>(|m| int(c[m]));
        let bools = |c: &[usize]| std::array::from_fn::<bool, 8, _>(|m| int(c[m]) != 0);
        out.insert(
            record,
            DoorRow {
                record,
                frames: ints(&frames),
                delta: ints(&delta),
                start: ints(&start),
                has_collision: bools(&coll),
                blocks_light: bools(&light),
                selectable: bools(&sel),
                size: [int(sx), int(sy)],
                name_offset: int(offset),
                blocks_vis: int(vis) != 0,
                block_missile: int(missile) != 0,
            },
        );
    }
    Ok(out)
}

/// One live door.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Door {
    pub record: u16,
    /// Server subtile.
    pub at: [u16; 2],
    /// The shown mode (0..7; 1 and 3 are the client's own transition modes).
    pub mode: u8,
    pub targetable: bool,
    /// Its footprint blocks the collision path.
    pub blocked: bool,
    /// Draw a shadow when this mode allows light through.
    pub shadow: bool,
    /// 8.8 frame of a transition mode.
    frame: i32,
    /// Mode seen on the last sound update, or None before the first update.
    sfx_mode: Option<u8>,
}

/// A queued door sound: a sounds.txt row on the door (subtile).
#[derive(Clone, Debug, PartialEq)]
pub struct DoorSound {
    pub sound: &'static str,
    pub at: [f32; 2],
}

#[derive(Clone, Debug, Default)]
pub struct DoorStates {
    rows: BTreeMap<u16, DoorRow>,
    doors: BTreeMap<u32, Door>,
    sounds: Vec<DoorSound>,
    /// Milliseconds not yet spent on whole ticks.
    pending_ms: u64,
}

impl DoorStates {
    pub fn new(rows: BTreeMap<u16, DoorRow>) -> Self {
        Self { rows, ..Self::default() }
    }

    /// The installed rows, or an empty set with the off switch.
    pub fn from_objects(objects: &str) -> Result<Self, String> {
        if !enabled() {
            return Ok(Self::default());
        }
        door_rows(objects).map(Self::new)
    }

    pub fn is_door_record(&self, record: u16) -> bool {
        self.rows.contains_key(&record)
    }

    pub fn door(&self, guid: u32) -> Option<&Door> {
        self.doors.get(&guid)
    }

    /// The shown mode of a live door.
    pub fn mode(&self, guid: u32) -> Option<u8> {
        self.doors.get(&guid).map(|d| d.mode)
    }

    /// 0x51 of a door record: created in `mode`, its collision blocked when `HasCollision[mode]`, targetable by
    /// `Selectable[mode]`. Its first sound update only records the mode. False for another record.
    pub fn assign(&mut self, guid: u32, record: u16, at: [u16; 2], mode: u8) -> bool {
        let Some(row) = self.rows.get(&record) else {
            self.remove(guid);
            return false;
        };
        let m = usize::from(mode.min(7));
        let door = Door { record, at, mode, targetable: row.selectable[m], blocked: row.has_collision[m], shadow: !row.blocks_light[m], frame: 0, sfx_mode: Some(mode) };
        if let Some(old) = self.doors.insert(guid, door)
            && old.blocked != door.blocked
        {
            log_collision(guid, &door, row);
        }
        true
    }

    pub fn remove(&mut self, guid: u32) -> bool {
        self.doors.remove(&guid).is_some()
    }

    pub fn clear(&mut self) {
        self.doors.clear();
        self.pending_ms = 0;
    }

    /// Apply 0x0E to a live door, then update its sound and shadow.
    /// False when `guid` is no live door or `mode` is out of range.
    pub fn set_mode(&mut self, guid: u32, mode: u8, targetable: bool) -> bool {
        let Some(d) = self.doors.get(&guid).copied() else { return false };
        let Some(row) = self.rows.get(&d.record).cloned() else { return false };
        if mode >= 8 {
            return false;
        }
        let mut n = d;
        if mode == 0 && d.mode == 2 && row.frames[3] != 1 {
            n.mode = 3;
            n.frame = row.start[0] * FRAME;
            n.targetable = false;
            n.blocked = true;
        } else if mode == 2 && d.mode == 0 && row.frames[1] != 1 {
            n.mode = 1;
            n.frame = row.start[2] * FRAME;
            n.targetable = false;
        } else {
            n.targetable = targetable;
            if mode != d.mode {
                if matches!(mode, 2 | 4 | 5) {
                    if !matches!(d.mode, 6 | 2 | 5) {
                        n.blocked = false;
                    }
                } else if mode == 0 {
                    n.blocked = true;
                }
                n.mode = mode;
            }
            n.frame = row.start[usize::from(mode)] * FRAME;
        }
        n.shadow = !row.blocks_light[usize::from(n.mode)];
        self.commit(guid, n, &row);
        true
    }

    /// Advance the transitions by `elapsed_ms` (whole [`TICK_MS`] ticks; the rest carries over). True when a door
    /// changed.
    pub fn advance_ms(&mut self, elapsed_ms: u64) -> bool {
        self.pending_ms += elapsed_ms;
        let mut changed = false;
        // A long stall (a level load) runs at most the ticks any installed transition needs.
        let ticks = (self.pending_ms / TICK_MS).min(64);
        self.pending_ms %= TICK_MS;
        for _ in 0..ticks {
            changed |= self.tick();
        }
        changed
    }

    /// Advance door transitions and their sounds by one client tick.
    pub fn tick(&mut self) -> bool {
        let guids: Vec<u32> = self.doors.iter().filter(|(_, d)| matches!(d.mode, 1 | 3)).map(|(&g, _)| g).collect();
        let mut changed = false;
        for guid in guids {
            let Some(mut n) = self.doors.get(&guid).copied() else { continue };
            let Some(row) = self.rows.get(&n.record).cloned() else { continue };
            let speed = row.delta[usize::from(n.mode)];
            if n.mode == 1 {
                let target = row.frames[1] * FRAME - FRAME;
                if n.frame != target {
                    n.frame = (n.frame + speed).min(target);
                    self.doors.insert(guid, n);
                    continue;
                }
                n.blocked = false;
                n.mode = 2;
                n.frame = row.start[2] * FRAME;
            } else {
                if n.frame > 0 {
                    n.frame = (n.frame - speed).max(0);
                    self.doors.insert(guid, n);
                    continue;
                }
                n.mode = 0;
                n.frame = row.start[0] * FRAME;
            }
            n.targetable = row.selectable[usize::from(n.mode)];
            self.commit(guid, n, &row);
            changed = true;
        }
        changed
    }

    /// Store the new state, log collision changes and queue the mode sound.
    fn commit(&mut self, guid: u32, mut n: Door, row: &DoorRow) {
        let old = self.doors.get(&guid).copied();
        if old.is_some_and(|o| o.blocked != n.blocked) {
            log_collision(guid, &n, row);
        }
        if n.sfx_mode.is_some_and(|m| m != n.mode)
            && let Some(sound) = mode_sound(n.record, n.mode)
        {
            self.sounds.push(DoorSound { sound, at: [f32::from(n.at[0]), f32::from(n.at[1])] });
        }
        n.sfx_mode = Some(n.mode);
        self.doors.insert(guid, n);
    }

    pub fn take_sounds(&mut self) -> Vec<DoorSound> {
        std::mem::take(&mut self.sounds)
    }

    /// The hover label of a live targetable door: its string key and `NameOffset` (classic pixels above the unit).
    pub fn label(&self, guid: u32) -> Option<(&'static str, i32)> {
        let d = self.doors.get(&guid).filter(|d| d.targetable)?;
        Some((door_label_key(d.mode), self.rows.get(&d.record)?.name_offset))
    }

    /// The live doors as (guid, server subtile), for the label regions.
    pub fn live(&self) -> impl Iterator<Item = (u32, [u16; 2])> + '_ {
        self.doors.iter().map(|(&g, d)| (g, d.at))
    }

    /// The blocked footprints (subtiles: left, top, width, height) with `BlocksVis` / `BlockMissile`.
    pub fn blocked(&self) -> Vec<([i32; 4], bool, bool)> {
        self.doors.values().filter(|d| d.blocked).filter_map(|d| self.rows.get(&d.record).map(|r| (footprint(d, r), r.blocks_vis, r.block_missile))).collect()
    }
}

/// Door footprint as (left, top, width, height) in subtiles.
pub fn footprint(d: &Door, r: &DoorRow) -> [i32; 4] {
    let [sx, sy] = r.size;
    [i32::from(d.at[0]) - sx / 2, i32::from(d.at[1]) - sy / 2, sx, sy]
}

fn log_collision(guid: u32, d: &Door, r: &DoorRow) {
    let f = footprint(d, r);
    eprintln!(
        "door: door {guid} (record {}) mode {} collision {} at subtiles {}..{} x {}..{} (no local collision reads it; HOST POLICY)",
        d.record,
        d.mode,
        if d.blocked { "blocked" } else { "freed" },
        f[0],
        f[0] + f[2] - 1,
        f[1],
        f[1] + f[3] - 1
    );
}

#[cfg(test)]
#[path = "door_state_tests.rs"]
mod tests;
