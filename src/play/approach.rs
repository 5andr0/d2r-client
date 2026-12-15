//! Queue interactions while approaching distant units. A new click clears the queue.
//!
//! The 1.14d interaction rules below have unverified retail D2R parity.
//! - Walk / run to a point uses 0x01 / 0x03 and to a unit uses 0x02 / 0x04. Running requires stamina.
//! - Use `crate::monster_motion::unit_range` with size 2 for players, monstats2 `SizeX` for
//!   monsters, 1 for items and 0 for warps. Object reach uses objects.txt `SizeX` and `SizeY`.
//! - The initial approach uses range 2 for NPCs and 4 for warps, players and ground items.
//!   Check line of sight where required. Queue a ground pickup only once per press.
//! - For NPCs, 0x13 can begin interaction within 6 and trigger a run at 7 or 8. Farther away,
//!   approach first. For players within 8 it requests trade or corpse recovery. Up to 50 it
//!   can start a run to the player. A distant object, warp or item can also trigger a server run
//!   via 0x13 or the 0x16 pickup request.
//!
//! - The window says whether its press runs ([`Action::ApproachRun`], `move_input::MoveInput::press_runs`)
//!   before the press's own action.
//! - [`Network::approach_intercept`] (play.rs HOOK, before the action arms) takes an `InteractNpc` /
//!   `OperateStash` / `PickUpGroundItem` / `InteractPlayer` whose unit is out of range: an NPC gets the owner's 0x59
//!   (`wire::npc_stop`) and 0x02 / 0x04, a warp 0x02 / 0x04 (unit type 5), an item 0x02 / 0x04 (unit type 4), a
//!   player 0x02 / 0x04 (unit type 0, its last server point from `movement::others`), an
//!   object 0x01 / 0x03 to its subtile (drawn to the stop point, `MovementLane::request_object_move`). A warp
//!   press within 500 ms of the last one does nothing. [`stop_point`] estimates the first subtile in range on the
//!   line to the unit. This estimate may differ from the actual stop. For a blocked object,
//!   [`server_stop`] uses the planned route's endpoint when in range. For a town NPC,
//!   the estimate sets the initial wait for confirmation. Subsequent samples
//!   use the live NPC's range. `D2R_MOVE_TRACE=1` logs the NPC's range goal and the queued range decision.
//! - For an actor, the queued interaction needs the same live target or explicitly selected local corpse
//!   and confirmed range. Movement predictions only draw the approach. Removal, departure of the original
//!   revealed room set, act load and a new movement or cast press cancel the queue.
//! - Ground items, objects and warps retain their separate interaction policy.
//! - Repeat 0x59 before the NPC interaction. Pick other players with `move_input::player_under`.
//!   Use a separate 500 ms warp timer. Whether retail shares that timer with other actions is unresolved.
//! - Off switch: `D2R_APPROACH=0` (every press goes to its owner at once, as before).

use std::collections::HashMap;

use d2_gs::d2gs::{Position, WorldEvent};
use d2_gs::party_roster::RosterPacket;

use super::movement::{LifeState, others::OtherLife};

use super::Network;
use crate::presentation::Action;

/// Initial approach range for NPCs.
pub const NPC_RANGE: i32 = 2;
/// The warp range.
pub const WARP_RANGE: i32 = 4;
/// Interaction range for another player.
pub const PLAYER_RANGE: i32 = 4;
/// Ground item pickup range.
pub const ITEM_RANGE: i32 = 4;
/// Size used for ground items.
pub const ITEM_SIZE: i32 = 1;
/// Minimum interval between accepted warp presses in milliseconds.
pub const WARP_PRESS_MS: u64 = 500;
/// Size used for players.
pub const PLAYER_SIZE: i32 = 2;
/// Default corpse skill reach assumes a weapon `rangeadder` of zero, plus one subtile.
pub const MELEE_REACH: i32 = 1;

/// `D2R_CORPSE_APPROACH=0` sends a far melee corpse cast at once, as before.
pub fn corpse_approach_on() -> bool {
    std::env::var("D2R_CORPSE_APPROACH").map_or(true, |v| v.trim() != "0")
}

/// A queued interaction is dropped after this long (HOST POLICY).
pub const EXPIRE_MS: u64 = 10_000;

/// How many times one NPC press walks again after a server walk ended out of range.
/// HOST POLICY: the classic client's handling of a walk to a unit that ends short of a moving NPC was not read; the
/// retail rule is UNRESOLVED. Two keeps a walking NPC reachable without an endless chase.
pub(crate) const NPC_REWALKS: u8 = 2;

/// Off switch of the NPC rewalk (`D2R_NPC_REWALK=0`: the press is dropped as before).
fn npc_rewalk_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_NPC_REWALK").map_or(true, |v| v.trim() != "0"))
}

/// A cancelled NPC approach walks again when the NPC is still the pressed actor, the hero
/// stands out of range and this press has walks left.
fn npc_rewalk_rule(unit: Unit, pressed: Option<ActorIdentity>, now_actor: Option<ActorIdentity>, in_range: bool, moving: bool, done: u8) -> bool {
    matches!(unit, Unit::Npc { .. }) && pressed.is_some() && pressed == now_actor && !in_range && !moving && done < NPC_REWALKS
}
/// The move counts as ended only after this long (the lane's request starts at once, HOST POLICY).
pub const SETTLE_MS: u64 = 250;
/// Maximum unit distance for a direct object interaction request (0x13).
pub const OBJECT_PRESS_DISTANCE: i32 = 50;

const UNIT_PLAYER: u32 = 0;
pub(super) use super::approach_core::UNIT_MONSTER;
const UNIT_OBJECT: u32 = 2;
const UNIT_ITEM: u32 = 4;
const UNIT_WARP: u32 = 5;

pub use super::approach_core::enabled;

/// The unit a queued interaction goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// A town NPC (unit type 1) with its monstats2 `SizeX`.
    Npc { id: u32, size: i32 },
    /// A level warp (unit type 5).
    Warp { id: u32 },
    /// An object (unit type 2) with its objects.txt `SizeX` / `SizeY`.
    Object { id: u32, size: [i32; 2] },
    /// A ground item (unit type 4).
    Item { id: u32 },
    /// Another player unit or a corpse (unit type 0, size 2).
    Player { id: u32 },
    /// A monster corpse aimed at by a melee corpse skill (unit type 1, monstats2 `SizeX`).
    Corpse { id: u32, size: i32 },
}

impl Unit {
    fn identity(self) -> (u32, u32) {
        match self {
            Self::Npc { id, .. } => (UNIT_MONSTER, id),
            Self::Warp { id } => (UNIT_WARP, id),
            Self::Item { id } => (UNIT_ITEM, id),
            Self::Player { id } => (UNIT_PLAYER, id),
            Self::Object { id, .. } => (UNIT_OBJECT, id),
            Self::Corpse { id, .. } => (UNIT_MONSTER, id),
        }
    }

    /// Size for unit distance calculations. Warps use 0, items 1 and players 2.
    fn size_x(self) -> i32 {
        match self {
            Self::Npc { size, .. } | Self::Corpse { size, .. } => size,
            Self::Warp { .. } => 0,
            Self::Item { .. } => ITEM_SIZE,
            Self::Player { .. } => PLAYER_SIZE,
            Self::Object { size, .. } => size[0],
        }
    }

    fn wire(self) -> Option<(u32, u32)> {
        let target = self.identity();
        (target.0 != UNIT_OBJECT).then_some(target)
    }

    /// The classic range test of the left press (module note).
    pub fn in_range(self, player: [i32; 2], unit: [i32; 2]) -> bool {
        let (dx, dy) = (unit[0] - player[0], unit[1] - player[1]);
        match self {
            Self::Npc { size, .. } => crate::monster_motion::unit_range(dx, dy, size, PLAYER_SIZE) <= NPC_RANGE,
            Self::Warp { .. } => crate::monster_motion::unit_range(dx, dy, 0, PLAYER_SIZE) <= WARP_RANGE,
            Self::Object { size, .. } => object_in_range(player, unit, size),
            Self::Item { .. } => crate::monster_motion::unit_range(dx, dy, ITEM_SIZE, PLAYER_SIZE) <= ITEM_RANGE,
            Self::Player { .. } => crate::monster_motion::unit_range(dx, dy, PLAYER_SIZE, PLAYER_SIZE) <= PLAYER_RANGE,
            // A corpse must be within melee reach.
            Self::Corpse { size, .. } => crate::monster_motion::unit_range(dx, dy, size, PLAYER_SIZE) <= MELEE_REACH,
        }
    }
}

/// Object interaction range for a 2 x 2 player.
pub fn object_in_range(player: [i32; 2], object: [i32; 2], size: [i32; 2]) -> bool {
    let [px, py] = player;
    let [sx, sy] = size;
    if crate::monster_motion::unit_range(object[0] - px, object[1] - py, PLAYER_SIZE, sx) == 0 {
        return true;
    }
    let (x, y) = (object[0] - sx / 2, object[1] - sy / 2);
    if sx >= 1 && sy >= 1 {
        if px >= x - 2 && px <= sx + x + 2 && py >= y - 2 && py <= sy + y + 2 {
            // the player's SizeY is 2 (not > 2)
            if py >= y - 1 {
                if py <= sy + y + 1 {
                    return true;
                }
                if px >= x - 1 {
                    return px <= sx + x + 1;
                }
            } else if px >= x - 1 && px <= sx + x + 1 {
                return true;
            }
        }
        return false;
    }
    !(px < x - 1 || px > x + 1 || py < y - 1 || py > y + 1)
}

/// The first subtile on the line from the player to the unit that is in range (module note); the unit's own subtile
/// when none is.
pub fn stop_point(unit: Unit, player: [i32; 2], at: [i32; 2]) -> [i32; 2] {
    let (dx, dy) = (at[0] - player[0], at[1] - player[1]);
    let steps = dx.abs().max(dy.abs());
    for i in 0..=steps {
        let t = if steps == 0 { 1. } else { i as f32 / steps as f32 };
        let p = [player[0] + (dx as f32 * t).round() as i32, player[1] + (dy as f32 * t).round() as i32];
        if unit.in_range(p, at) {
            return p;
        }
    }
    at
}

/// Estimate the stop after the planner adjusts a blocked object target. Retail D2R parity is unverified.
/// Fall back to [`stop_point`] if planning fails, ends on the object itself or stops out of range.
pub fn server_stop(planner: Option<&d2r_game::click_path::WalkPlanner>, unit: Unit, player: [i32; 2], at: [i32; 2]) -> Option<[i32; 2]> {
    let cell = |c: [i32; 2]| Some([u16::try_from(c[0]).ok()?, u16::try_from(c[1]).ok()?]);
    let path = planner?.server_path(cell(player)?, cell(at)?)?;
    let end = path.points.last().map(|&[x, y]| [i32::from(x), i32::from(y)])?;
    (end != at && unit.in_range(end, at)).then_some(end)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActorIdentity {
    /// Its Action already carries the NPC spawn key.
    TownNpc,
    Player { generation: u32, corpse_of: Option<u32> },
    /// A monster corpse of one spawn and confirmed death revision.
    Corpse { spawn: u32, death: u64 },
}

impl ActorIdentity {
    fn player(generation: u32, life: OtherLife, corpse_of: Option<u32>, local: Option<u32>) -> Option<Self> {
        match (life, corpse_of) {
            (OtherLife::Alive, None) => Some(Self::Player { generation, corpse_of }),
            (OtherLife::Dead, Some(owner)) if Some(owner) == local => Some(Self::Player { generation, corpse_of }),
            _ => None,
        }
    }
}

type RoomKey = (u8, u16, u16);

#[derive(Debug)]
struct Pending {
    action: Action,
    unit: Unit,
    started_ms: u64,
    actor: Option<ActorIdentity>,
    /// A local reassignment ended this actor move in range. Recheck eligibility at the next tick.
    reassigned_in_range: bool,
    /// Server-revealed room origins at the press. The frames provide no actor-to-room assignment.
    rooms: Vec<RoomKey>,
    /// The interaction was written at the press; the server
    /// interacts at the end of its own run.
    pressed: bool,
    /// This approach started a locally drawn `RequestPath::Point` move with
    /// non-zero predicted travel time; when `approach_drawn_end_on()` is on, `!drawn_moving(now)` ends
    /// the approach immediately at drawn arrival without waiting for `RESYNC_GRACE_MS` (1500 ms) or `SETTLE_MS` (250 ms).
    drawn_walk: bool,
    /// Timestamp (ms) when a `pressed` object
    /// approach finished its drawn walk in range while still awaiting the server's answer (`0x0E`/`0x63`/`0x77`).
    arrived_ms: Option<u64>,
    /// npc-first-click (`super::npc_approach`): a town NPC press decided on the server's hero.
    npc: Option<super::npc_approach::NpcApproach>,
    /// npc-first-click: the 0x27 of this NPC came.
    answered: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PendingStep {
    Wait,
    Cancel,
    Interact,
}

impl Pending {
    fn step(&self, actor: Option<ActorIdentity>, in_range: bool, moving: bool, drawn_end: bool, now: u64) -> PendingStep {
        let age = now.saturating_sub(self.started_ms);
        let ended = self.reassigned_in_range
            || (drawn_end && self.drawn_walk && !moving)
            || (!moving && age >= SETTLE_MS);
        if self.actor.is_some() {
            if actor != self.actor || age >= EXPIRE_MS {
                return PendingStep::Cancel;
            }
            if in_range {
                return PendingStep::Interact;
            }
            if ended {
                return PendingStep::Cancel;
            }
        } else if in_range || ended {
            return PendingStep::Interact;
        } else if age >= EXPIRE_MS {
            return PendingStep::Cancel;
        }
        PendingStep::Wait
    }

    fn remove_room(&mut self, r: RoomKey) -> bool {
        if self.rooms.is_empty() {
            return false;
        }
        self.rooms.retain(|room| *room != r);
        self.rooms.is_empty()
    }
}

/// The queued interaction and the units it can go to (module note).
#[derive(Debug)]
pub struct Approach {
    pub on: bool,
    /// The window's last [`Action::ApproachRun`].
    pub run: bool,
    pending: Option<Pending>,
    /// The owner's arm runs the queued action now: it is not queued again.
    replaying: bool,
    /// 0x51 objects: GUID -> (objects.txt record, subtile).
    objects: HashMap<u32, (u16, [i32; 2])>,
    /// 0x09 level warps: GUID -> subtile.
    warps: HashMap<u32, [i32; 2]>,
    /// objects.txt `SizeX` / `SizeY` by record, read once (None: not read yet; empty text: unavailable).
    objects_txt: Option<String>,
    sizes: HashMap<u16, Option<[i32; 2]>>,
    /// Earliest play time in milliseconds for another warp press.
    warp_next_ms: u64,
    /// The drawn run time (ms) of the press whose interaction the
    /// owner's arm writes now; 0 otherwise.
    press_run_ms: u64,
    /// The last interaction written to an object, until the server answers it.
    watch: Option<Watch>,
    /// The pending unit (type, id), its press time and its
    /// point at the first server event after the press.
    press_at: Option<((u32, u32), u64, [i32; 2])>,
    /// Far object detour legs sent for the current press ([`FAR_LEGS_MAX`]).
    far_legs: u8,
    /// The in-range portal-binding press that may take the classic walk (`trapdoor_rewalk_on`).
    rewalk: Option<Rewalk>,
    /// The NPC walks this press made again after a server walk ended out of range
    /// ([`NPC_REWALKS`]), and whether one is being pressed now (the press path keeps the count then).
    npc_rewalks: u8,
    npc_rewalk_replay: bool,
    /// npc-first-click (`super::npc_approach`): the last point of the local hero the server sent (0x15, 0x95,
    /// 0x96, 0x18, the local 0x16 / 0x0D) and when it came (play ms).
    confirmed: Option<([i32; 2], u64)>,
}

/// At most this many far object detour legs per press (HOST POLICY guard).
const FAR_LEGS_MAX: u8 = 8;

/// Log press, write and drawn arrival times in milliseconds to measure server response delay.
#[derive(Clone, Copy, Debug)]
struct Watch {
    id: u32,
    pressed_ms: u64,
    written_ms: u64,
    arrival_ms: u64,
    order: &'static str,
}

/// A [`Watch`] older than this (ms) is not answered any more.
const WATCH_MS: u64 = 10_000;

impl Default for Approach {
    fn default() -> Self {
        Self { on: enabled(), run: false, pending: None, replaying: false, objects: HashMap::new(), warps: HashMap::new(), objects_txt: None, sizes: HashMap::new(), warp_next_ms: 0, press_run_ms: 0, watch: None, press_at: None, far_legs: 0, rewalk: None, npc_rewalks: 0, npc_rewalk_replay: false, confirmed: None }
    }
}

impl Approach {
    /// harro test driver (`BossNav` action 11/12 by record): the `0x51` objects.txt record of a live object.
    pub(super) fn object_record(&self, guid: u32) -> Option<u16> {
        self.objects.get(&guid).map(|&(record, _)| record)
    }

    /// Confirmed server sub-tile of a live `0x51` object by GUID.
    pub(super) fn object_position(&self, guid: u32) -> Option<Position> {
        let &(_, at) = self.objects.get(&guid)?;
        position(at)
    }

    /// The time base of an owner's reply guard for an
    /// interaction written now: the reply comes after the server's run to the object.
    pub(super) fn guard_now(&self, now: u64) -> u64 {
        now.saturating_add(self.press_run_ms)
    }

    /// A direct interaction in range stops the current walk. Keep a run started by `object_press`.
    /// `D2R_INTERACT_STOPS_WALK=0` disables the stop.
    pub(super) fn immediate_interact_stops_walk(&self) -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        self.press_run_ms == 0
            && *ON.get_or_init(|| std::env::var("D2R_INTERACT_STOPS_WALK").map_or(true, |v| v.trim() != "0"))
    }

    /// The server's answer to the watched interaction: an object state of that object, the
    /// waypoint menu of that object, or a UI message (the stash). One line with the times, then the watch ends.
    fn answer(&mut self, event: &WorldEvent, now: u64) {
        use d2_gs::skill_casts::CastPacket;
        let Some(w) = self.watch else { return };
        if now.saturating_sub(w.written_ms) > WATCH_MS {
            self.watch = None;
            return;
        }
        let answer = match event {
            WorldEvent::Cast(CastPacket::ObjectState { unit_type, unit_id, anim_mode, .. }) if u32::from(*unit_type) == UNIT_OBJECT && *unit_id == w.id => format!("0x0E object mode {anim_mode}"),
            WorldEvent::WaypointMenu(menu) if menu.object == w.id => "0x63 waypoint menu".to_string(),
            WorldEvent::Ui(ui) => format!("UI message {ui:?}"),
            _ => return,
        };
        self.watch = None;
        let arrival = if now >= w.arrival_ms { format!("{} ms after", now - w.arrival_ms) } else { format!("{} ms before", w.arrival_ms - now) };
        eprintln!("approach: object {} answered ({answer}) {} ms after the press, {} ms after the 0x13 was written ({}), {arrival} the drawn arrival (ms {now})",
            w.id, now.saturating_sub(w.pressed_ms), now.saturating_sub(w.written_ms), w.order);
    }

    /// A warp press at `now` (module note): false within 500 ms of the last one; true starts a new 500 ms.
    pub fn warp_press(&mut self, now: u64) -> bool {
        if now < self.warp_next_ms {
            return false;
        }
        self.warp_next_ms = now + WARP_PRESS_MS;
        true
    }

    /// Every world event (play.rs HOOK): the objects and their removal.
    pub fn on_event(&mut self, event: &WorldEvent) {
        match event {
            WorldEvent::UnloadComplete | WorldEvent::ActLoaded { .. } => {
                self.objects.clear();
                self.warps.clear();
                self.pending = None;
                self.confirmed = None;
            }
            // npc-first-click: the 0x27 of the pressed NPC ends its approach (`super::npc_approach`).
            WorldEvent::NpcInfo(info) => {
                if let Some(p) = self.pending.as_mut()
                    && u32::from(info.unit_type) == UNIT_MONSTER
                    && matches!(p.unit, Unit::Npc { id, .. } if id == info.guid)
                {
                    p.answered = true;
                }
            }
            WorldEvent::Object(a) => {
                self.objects.insert(a.guid, (a.class, [i32::from(a.position.x), i32::from(a.position.y)]));
            }
            WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed { unit }) => {
                let kind = u32::from(unit.unit_type);
                let id = unit.id.0;
                match kind {
                    UNIT_OBJECT => { self.objects.remove(&id); }
                    UNIT_WARP => { self.warps.remove(&id); }
                    _ => {}
                }
                self.remove_unit(kind, id);
            }
            WorldEvent::Roster(RosterPacket::Left { player }) => self.remove_unit(UNIT_PLAYER, *player),
            WorldEvent::Room(room) if !room.added => {
                if self.pending.as_mut().is_some_and(|p| p.remove_room((room.level, room.tile_x, room.tile_y))) {
                    self.pending = None;
                }
            }
            _ => {}
        }
    }

    fn remove_unit(&mut self, kind: u32, id: u32) {
        if self.pending.as_ref().is_some_and(|p| p.unit.identity() == (kind, id)) {
            self.pending = None;
        }
    }

    fn cancel_for_press(&mut self, action: &Action) -> bool {
        if matches!(action, Action::Move { .. } | Action::MoveInPlacement { .. } | Action::MoveToUnit { .. } | Action::Cast { .. } | Action::PointerCast(_) | Action::FriendlyPointerCast(_) | Action::WalkWorld(_)) {
            self.pending = None;
            return true;
        }
        false
    }

    /// Every raw server frame (play.rs HOOK): the level warps (0x09 of unit type 5).
    pub fn on_frame(&mut self, raw: &[u8]) {
        if raw.first() != Some(&0x09) {
            return;
        }
        if let Ok(d2_gs::d2gs_messages::ServerMessage::AssignWarp(w)) = d2_gs::d2gs_messages::ServerMessage::decode(raw) {
            if u32::from(w.unit_type) == UNIT_WARP {
                self.warps.insert(w.unit_id, [i32::from(w.x), i32::from(w.y)]);
            }
        }
    }

    /// objects.txt `SizeX` / `SizeY` of a record.
    fn object_size(&mut self, record: u16) -> Option<[i32; 2]> {
        if let Some(s) = self.sizes.get(&record) {
            return *s;
        }
        let text = self.objects_txt.get_or_insert_with(|| {
            d2r_assets::gamefiles::active()
                .and_then(|f| f.read(crate::stash_pick::OBJECTS_TXT).ok())
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default()
        });
        let size = crate::stash_pick::ObjectRow::parse(text, record).ok().map(|r| r.size);
        self.sizes.insert(record, size);
        size
    }

    /// Tests: an object with its size.
    #[cfg(test)]
    fn insert_object(&mut self, guid: u32, record: u16, at: [i32; 2], size: [i32; 2]) {
        self.objects.insert(guid, (record, at));
        self.sizes.insert(record, Some(size));
    }
}

fn cell_at(p: [f32; 2], round: bool) -> [i32; 2] {
    if round {
        [p[0].round() as i32, p[1].round() as i32]
    } else {
        [p[0].floor() as i32, p[1].floor() as i32]
    }
}

fn cell(p: [f32; 2]) -> [i32; 2] {
    cell_at(p, approach_drawn_end_on())
}

fn coords(p: Position) -> [i32; 2] {
    [i32::from(p.x), i32::from(p.y)]
}

fn position(p: [i32; 2]) -> Option<Position> {
    Some(Position { x: u16::try_from(p[0]).ok()?, y: u16::try_from(p[1]).ok()? })
}

/// A locally drawn object / warp / item approach ends at its drawn arrival
/// (`MovementLane::drawn_moving`) instead of waiting `RESYNC_GRACE_MS` (1500 ms) or `SETTLE_MS` (250 ms), and
/// rounds its drawn position to the nearest sub-tile (`cell_at`). `D2R_APPROACH_DRAWN_END=0`: off.
fn approach_drawn_end_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_APPROACH_DRAWN_END").map_or(true, |v| v.trim() != "0"))
}

/// When an out-of-range press wrote `0x13` at the
/// press (`pressed`) and the hero arrives in range with no server answer (`0x0E`/`0x63`/`0x77`) after the RTT
/// grace window, send one arrival `0x13` so distant shrines and waypoints always activate on the first click.
/// `D2R_SHRINE_APPROACH=0`: off.
fn shrine_approach_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_SHRINE_APPROACH").map_or(true, |v| v.trim() != "0"))
}

/// An unanswered 0x13 at the Lut Gholein Trap Door (objects.txt 74, OperateFn 16) can occur
/// even in range with a clear 0x804 line from the east. The cause remains unresolved. Walk
/// toward the object once and retry after stopping. `D2R_TRAPDOOR_REWALK=0` disables the retry.
fn trapdoor_rewalk_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_TRAPDOOR_REWALK").map_or(true, |v| v.trim() != "0"))
}

/// Milliseconds to wait for an in-range reply while the hero stands still.
const REWALK_GRACE_MS: u64 = 600;
/// After the walk the hero stands still this long (ms) before the second 0x13.
const REWALK_SETTLE_MS: u64 = 400;
/// The retry is dropped when the hero is farther than this (subtiles, on an axis) from the object (a
/// warp or another move took it away).
const REWALK_NEAR: i32 = 8;

/// An in-range press of a portal-binding object waiting for its answer, then for the walk's end.
#[derive(Clone, Copy, Debug)]
struct Rewalk {
    id: u32,
    action: Action,
    at: [i32; 2],
    written_ms: u64,
    walked_ms: Option<u64>,
}

/// A local placement out of range ends an object's or a warp's approach (`observe_approach`).
fn placement_ends_approach() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_PLACEMENT_ENDS_APPROACH").map_or(true, |v| v.trim() != "0"))
}

/// The hero placed on `placement` is out of the range of `unit` on `at`.
fn placed_away(unit: Unit, placement: Position, at: [i32; 2]) -> bool {
    !unit.in_range(coords(placement), at)
}

/// npc-first-click: an event that carries the server's point of the local hero (`world` applies it to
/// `ClientWorld::position`): 0x15 of the local id, 0x96, 0x95, 0x18, and the local 0x16 / 0x0D
/// (`movement::local_position`).
fn local_confirmation(event: &WorldEvent, player: Option<u32>) -> bool {
    match event {
        WorldEvent::Position { unit_type: 0, id, .. } => Some(*id) == player,
        WorldEvent::WalkVerified { .. } | WorldEvent::Vitals { .. } => player.is_some(),
        WorldEvent::Message(d2_gs::d2gs_messages::ServerMessage::VitalsPrediction(_)) => player.is_some(),
        _ => super::movement::local_position(event, player).is_some(),
    }
}

/// npc-first-click (log only): the name of a [`local_confirmation`] event.
fn confirmation_kind(event: &WorldEvent) -> &'static str {
    match event {
        WorldEvent::Position { .. } => "0x15",
        WorldEvent::WalkVerified { .. } => "0x96",
        WorldEvent::Vitals { .. } => "0x95",
        WorldEvent::Message(_) => "0x18",
        _ => "0x16/0x0D",
    }
}

impl Network {
    fn clear_approach(&mut self) {
        self.approach.press_at = None;
        self.approach.pending = None;
        self.movement.end_npc_approach();
    }

    pub(super) fn observe_approach(&mut self, event: &WorldEvent) {
        self.approach.on_event(event);
        let now = self.now_ms();
        self.approach.answer(event, now);
        // npc-first-click: every server point of the local hero, with its time (`super::npc_approach`).
        if local_confirmation(event, self.world.player_id)
            && let Some(p) = self.world.position
        {
            self.approach.confirmed = Some((coords(p), now));
            if self.approach.pending.as_ref().is_some_and(|p| p.npc.is_some()) {
                eprintln!("approach: npc server point ({}, {}) at {now} ms ({})", p.x, p.y, confirmation_kind(event));
            }
        }
        let Some(pending) = self.approach.pending.as_ref() else {
            self.movement.end_npc_approach();
            return;
        };
        // npc-first-click: the tick decides an NPC press on the server's points; a 0x15 out of range (the answer of
        // its own 0x4B) is a point to walk on from, not the end of the approach.
        if pending.npc.is_some() {
            return;
        }
        let action = pending.action;
        if !matches!(pending.unit, Unit::Player { .. }) && !self.movement.approaching_npc() {
            let (unit, started) = (pending.unit, pending.started_ms);
            self.placement_ends_approach(event, &action, unit, started);
            return;
        }
        // A local placement ends the actor approach at this event. More samples may arrive
        // before the next network tick.
        if let WorldEvent::Position { unit_type: 0, id, position } = event {
            if Some(*id) != self.world.player_id {
                return;
            }
            if self.approach_unit(&action).is_some_and(|(unit, at, _)| unit.in_range(coords(*position), at)) {
                if let Some(p) = self.approach.pending.as_mut() {
                    p.reassigned_in_range = true;
                }
            } else {
                self.clear_approach();
            }
        }
    }

    /// A local 0x15 outside interaction range ends the approach. Use the first server position after
    /// the press, since unit ids can be reused on the next level.
    /// Discard the pending interaction when its target is no longer available. Retail D2R parity
    /// remains unverified. `D2R_PLACEMENT_ENDS_APPROACH=0` disables this check.
    fn placement_ends_approach(&mut self, event: &WorldEvent, action: &Action, unit: Unit, started: u64) {
        if !placement_ends_approach() {
            return;
        }
        let key = (unit.identity(), started);
        if self.approach.press_at.is_none_or(|(k, s, _)| (k, s) != key) {
            self.approach.press_at = self.approach_unit(action).map(|(_, at, _)| (key.0, key.1, at));
        }
        let WorldEvent::Position { unit_type: 0, id, position } = event else { return };
        let Some((_, _, at)) = self.approach.press_at else { return };
        if Some(*id) == self.world.player_id && placed_away(unit, *position, at) {
            eprintln!("approach: the local placement on ({}, {}) ends the approach to {unit:?} at {at:?}", position.x, position.y);
            self.clear_approach();
        }
    }

    /// The player subtile used by the existing approach range check.
    fn approach_player(&self, now: u64) -> Option<[i32; 2]> {
        self.movement.request_focus(now).map(cell).or_else(|| self.world.position.map(|p| [i32::from(p.x), i32::from(p.y)]))
    }

    /// Whether the ground item `item_id` is in the 1.14d immediate pickup reach
    /// ([`ITEM_RANGE`], free line) of the server-confirmed hero and of the hero's request focus (the drawn walk).
    pub(super) fn auto_gold_reach(&mut self, item_id: u32, now: u64) -> bool {
        let Some(crate::live_items::Place::Ground { x, y }) = self.world.items.get(item_id).map(|i| i.place) else { return false };
        let (Some(confirmed), Some(focus)) = (self.world.position.map(coords), self.approach_player(now)) else { return false };
        let (unit, at) = (Unit::Item { id: item_id }, [i32::from(x), i32::from(y)]);
        unit.in_range(confirmed, at) && unit.in_range(focus, at) && self.free_line(unit, confirmed, at, now)
    }

    /// The unit of a press and its position for the range check.
    fn approach_unit(&mut self, action: &Action) -> Option<(Unit, [i32; 2], Option<ActorIdentity>)> {
        match *action {
            Action::InteractNpc { npc } => {
                let id = crate::npc_pick::interact_target(&self.world, npc)?;
                let u = self.world.monsters.get(npc.id)?;
                let mut at = coords(u.position);
                // npc-first-click: a 0x67 walk keeps `position` on the point the NPC left; its place now is along
                // the walk (the drawn actor, else the walk at its speed), as the server's NPC walks on.
                if super::npc_approach::on()
                    && let Some((place, _, kind)) = self.movement.units.reach_place(id, self.now_ms(), None)
                    && matches!(kind, super::movement::units::PlaceKind::Drawn | super::movement::units::PlaceKind::Walks)
                {
                    at = [i32::from(place[0]), i32::from(place[1])];
                }
                Some((Unit::Npc { id, size: u.class.size_x.unwrap_or(PLAYER_SIZE) }, at, Some(ActorIdentity::TownNpc)))
            }
            Action::OperateStash { object } => {
                let portal = self.pointer.portals_mut().press(object);
                if let Some((t, id)) = portal && u32::from(t) == UNIT_WARP {
                    return self.approach.warps.get(&id).map(|at| (Unit::Warp { id }, *at, None));
                }
                let stash = self.pointer.stash();
                if portal.is_none() && self.pointer.door_press(object).is_none()
                    && stash.waypoint_request(object).is_none()
                    && stash.open_request(object, crate::stash_pick::WorldFacts::of(&self.world)).is_none()
                {
                    return None;
                }
                let (record, at) = *self.approach.objects.get(&object.guid)?;
                let size = self.approach.object_size(record)?;
                Some((Unit::Object { id: object.guid, size }, at, None))
            }
            Action::PickUpGroundItem { item_id, spawn, .. } => match self.world.items.get(item_id)? {
                i if i.spawn == spawn => match i.place {
                    crate::live_items::Place::Ground { x, y } => Some((Unit::Item { id: item_id }, [i32::from(x), i32::from(y)], None)),
                    _ => None,
                },
                _ => None,
            },
            Action::InteractPlayer { player, .. } => {
                let u = self.movement.players.units.get(&player)?;
                let actor = ActorIdentity::player(u.generation, u.life, u.corpse_of, self.world.player_id)?;
                Some((Unit::Player { id: player }, coords(u.confirmed), Some(actor)))
            }
            Action::PointerCast(press) => self.corpse_cast_unit(press),
            _ => None,
        }
    }

    /// Find a valid corpse for Find Potion, Find Item or Grim Ward. Out of melee reach, queue the
    /// skill and walk or run to the corpse (0x02 / 0x04) before casting.
    fn corpse_cast_unit(&self, press: crate::casts::PointerCast) -> Option<(Unit, [i32; 2], Option<ActorIdentity>)> {
        use crate::casts::{active_skill_costs, melee_corpse_skill, CastAim, PointerDispatch};
        use d2_gs::skill_casts::CastHand;
        if !corpse_approach_on() {
            return None;
        }
        let current = match press.hand {
            CastHand::Left => self.world.hud.left_skill,
            CastHand::Right => self.world.hud.right_skill,
        };
        if !melee_corpse_skill(active_skill_costs(), current) {
            return None;
        }
        let PointerDispatch::Cast(CastAim::Unit { unit_id, .. }) = press.route_pointer(current, &self.pointer, &self.world, true) else {
            return None;
        };
        let (key, death) = press.corpse_target()?;
        let u = self.world.monsters.get(key.id).filter(|u| {
            key.id.0 == unit_id
                && u.spawn == key.spawn
                && u.mode == d2_gs::monsters::mode::DEAD
                && u.corpse_presentation.allows_selection()
        })?;
        let death = death.filter(|&rev| u.death_revision() == Some(rev))?;
        let size = u.class.size_x.unwrap_or(PLAYER_SIZE);
        Some((Unit::Corpse { id: unit_id, size }, coords(u.position), Some(ActorIdentity::Corpse { spawn: u.spawn, death })))
    }

    /// Some when this module took the action (the arms do not run).
    pub(super) fn approach_intercept(&mut self, action: &Action, now: u64) -> Option<std::io::Result<bool>> {
        if let Action::ApproachRun { run } = *action {
            self.approach.run = run;
            return Some(Ok(true));
        }
        if !self.approach.on || self.approach.replaying {
            return None;
        }
        let corpse_press = matches!(action, Action::PointerCast(_)) && self.approach_unit(action).is_some();
        if !corpse_press && self.approach.cancel_for_press(action) {
            self.movement.end_npc_approach();
            return None;
        }
        let actor_press = corpse_press || matches!(action, Action::InteractNpc { .. } | Action::InteractPlayer { .. });
        let Some((unit, at, actor)) = self.approach_unit(action) else {
            // The raw other-player interaction takes a GUID; a vanished actor must not reach it.
            if actor_press {
                // The dropped press is logged.
                eprintln!("approach: press {action:?} has no unit to act on; nothing sent");
                self.clear_approach();
            }
            return actor_press.then_some(Ok(true));
        };
        // A warp press within 500 ms of the last does nothing; one that is taken starts the next 500 ms.
        if matches!(unit, Unit::Warp { .. }) && !self.approach.warp_press(now) {
            eprintln!("approach: {unit:?} pressed within {WARP_PRESS_MS} ms of the last warp press; nothing sent");
            return Some(Ok(true));
        }
        // Avoid repeating an approach to an already queued item.
        if matches!(unit, Unit::Item { .. }) && self.approach.pending.as_ref().is_some_and(|p| p.unit == unit) {
            return Some(Ok(true));
        }
        self.clear_approach();
        if !self.approach.npc_rewalk_replay {
            self.approach.npc_rewalks = 0; // A new press starts a new count
        }
        let origin = self.world.position;
        let player = if actor_press {
            let Some(player) = origin.filter(|_| self.world.player_id.is_some() && self.movement.life == LifeState::Alive) else {
                // The dropped press is logged.
                eprintln!("approach: press {action:?} dropped (origin {}, player id {}, life {:?})", origin.is_some(), self.world.player_id.is_some(), self.movement.life);
                return Some(Ok(true));
            };
            coords(player)
        } else {
            self.approach_player(now)?
        };
        // In range with the line blocked is out of range (`movement` module note "Free line").
        // ZIP 44 pickup-in-range-no-walk: for a ground item, also check the server-confirmed hero position so a
        // 1-subtile rounding difference while settling never emits an unnecessary walk to an already-in-range item.
        let item_confirmed_in_range = matches!(unit, Unit::Item { .. })
            && std::env::var("D2R_PICKUP_NO_WALK").map_or(true, |v| v.trim() != "0")
            && origin.is_some_and(|o| unit.in_range(coords(o), at) && self.free_line(unit, coords(o), at, now));
        let in_range = item_confirmed_in_range || (unit.in_range(player, at) && self.free_line(unit, player, at, now));
        if in_range || self.held().busy() {
            if let Unit::Object { id, .. } = unit {
                let order = if in_range { "in range at the press" } else { "a held move is busy at the press" };
                self.approach.watch = Some(Watch { id, pressed_ms: now, written_ms: now, arrival_ms: now, order });
                // An in-range press of a portal-binding object may take the classic walk if unanswered.
                self.approach.rewalk = None;
                if in_range
                    && trapdoor_rewalk_on()
                    && let Action::OperateStash { object } = *action
                    && self.pointer.portals_mut().press(object).is_some()
                {
                    self.approach.rewalk = Some(Rewalk { id, action: *action, at, written_ms: now, walked_ms: None });
                }
            }
            // npc-first-click: an NPC in range of the server's last point gets its 0x13 now and keeps a queue for its
            // 0x27 (that point may be old: the queue asks and walks when no answer comes).
            if in_range && !self.held().busy() && matches!(unit, Unit::Npc { .. }) && super::npc_approach::on() {
                return Some(self.npc_press_in_range(action, unit, actor, now));
            }
            return None; // the owner's arm interacts (or refuses) at once
        }

        let run = self.approach.run && self.world.hud.stamina != Some(0);
        self.movement_context();
        // An object more than 18 sub-tiles away that the server's own path cannot reach is
        // walked to in far detour legs first; the interaction follows in reach (`far_object_leg`).
        self.approach.far_legs = 0;
        if !actor_press && matches!(unit, Unit::Object { .. }) {
            self.movement.unit_rewalk_reset();
            if self.far_object_leg(unit, player, at, now) {
                let drawn_walk = self.movement.drawn_point_request();
                self.approach.pending = Some(Pending { action: *action, unit, started_ms: now, actor: None, rooms: Vec::new(), reassigned_in_range: false, pressed: false, drawn_walk, arrived_ms: None, npc: None, answered: false });
                return Some(Ok(true));
            }
        }
        // An object or a warp out of range gets its interaction at the press (`movement` module
        // notes "Object press" and "Warp press")
        if !actor_press
            && let Some(done) = self.object_press(action, unit, player, at, now)
        {
            return Some(done);
        }
        let stop = match unit.wire() {
            None => server_stop(self.movement.planner.as_ref(), unit, player, at),
            Some(_) => None,
        };
        let toward = position(stop.unwrap_or_else(|| stop_point(unit, player, at)))?;
        let requested = match unit.wire() {
            // The walk to a unit is drawn locally (`movement` module note "Walk to a unit")
            Some((kind, id)) => {
                let target = super::movement::UnitTarget { presence: matches!(unit, Unit::Npc { .. }).then_some(id), at: position(at)?, size: unit.size_x(), own: None };
                self.movement.request_unit_walk(kind, id, target, toward, run, self.world.player_id, origin, now)
            }
            None => {
                let passable = matches!(unit, Unit::Object { id, .. } if self.movement.object_is_passable(id));
                self.movement.request_passable_object_move(position(at)?, toward, passable, run, self.world.player_id, origin, now)
            }
        };
        let command = match requested {
            Ok(command) => command,
            Err(why) => {
                eprintln!("approach: no move to {unit:?} ({why:?})");
                return actor_press.then_some(Ok(true));
            }
        };
        let stop_from = if stop.is_some() { "server path" } else { "line" };
        eprintln!("approach: {command:?} to {unit:?} at {at:?} from {player:?} (stop {toward:?}, {stop_from}) at {now} ms");
        if actor_press {
            if let Unit::Npc { id, .. } = unit {
                if let Some(stop) = self.wire.npc_stop(&self.world, id) {
                    if let Err(e) = self.session.send_message(&stop) {
                        eprintln!("approach: could not send the NPC 0x59: {e}");
                    }
                }
            }
            // Only a successful movement write can arm the later interaction.
            if let Err(e) = self.session.send_move(&command) {
                self.movement.end_npc_approach();
                eprintln!("movement: could not send {command:?}: {e}");
                return Some(Ok(true));
            }
            if let Some(script) = self.movement_script.as_mut() {
                script.sent(&command);
            }
            if super::movement::move_trace_on() {
                eprintln!("move: wire {} ms C2S {:#04x} {command:?}", self.now_ms(), command.opcode());
                if matches!(unit, Unit::Npc { .. }) {
                    eprintln!("move: npc approach {now} ms: {unit:?}, confirmed {player:?}, target {at:?}, range goal {toward:?}, confirmed-only display");
                }
            }
        } else {
            self.send_moves(vec![command]);
        }
        let rooms = if actor_press { self.world.room_set() } else { Vec::new() };
        let drawn_walk = !actor_press && self.movement.drawn_point_request();
        // npc-first-click: the walk is written; the 0x13 waits for the server's hero (`super::npc_approach`).
        let npc = (matches!(unit, Unit::Npc { .. }) && super::npc_approach::on()).then(|| super::npc_approach::NpcApproach::walked(now));
        self.approach.pending = Some(Pending { action: *action, unit, started_ms: now, actor, rooms, reassigned_in_range: false, pressed: false, drawn_walk, arrived_ms: None, npc, answered: false });
        Some(Ok(true))
    }

    /// The press `action` on the object
    /// or warp `unit` on `at`, out of range of the hero on `player`: the owner's arm writes the interaction now and
    /// the server's run to the unit is drawn. None: the classic order goes on (another unit kind, switch off, no
    /// plan collision, the units more than [`OBJECT_PRESS_DISTANCE`] apart, or no drawn run).
    fn object_press(&mut self, action: &Action, unit: Unit, player: [i32; 2], at: [i32; 2], now: u64) -> Option<std::io::Result<bool>> {
        let (kind, id, on) = match unit {
            Unit::Object { id, .. } => (UNIT_OBJECT, id, self.movement.object_press_on()),
            Unit::Warp { id } => (UNIT_WARP, id, self.movement.warp_press_on()),
            _ => return None,
        };
        let point = position(at)?;
        let apart = crate::monster_motion::unit_range(at[0] - player[0], at[1] - player[1], unit.size_x(), PLAYER_SIZE);
        // the server's own run to the unit needs the unit in the hero's room or a near one (`movement` module note
        // "A run two rooms away is not run")
        let reach = i32::from(super::movement::command_reach());
        let axis = (at[0] - player[0]).abs().max((at[1] - player[1]).abs());
        if !on || apart > OBJECT_PRESS_DISTANCE || axis > reach {
            if super::movement::move_trace_on() {
                eprintln!("approach: trace {now} the press on {unit:?} keeps the classic order: press-first {} ({}), {apart} apart (at most {OBJECT_PRESS_DISTANCE}), {axis} on an axis (at most {reach})",
                    if on { "on" } else { "off" }, self.movement.press_state());
            }
            return None;
        }
        let run = self.world.hud.stamina != Some(0);
        let own = if kind == UNIT_OBJECT { self.movement.object_own(id) } else { None };
        let target = super::movement::UnitTarget { presence: None, at: point, size: unit.size_x(), own };
        self.movement.unit_rewalk_reset();
        if let Err(why) = self.movement.request_unit_walk(kind, id, target, point, run, self.world.player_id, self.world.position, now) {
            eprintln!("approach: no drawn run to {unit:?} ({why:?}); the classic order");
            return None;
        }
        let (run_ms, end) = self.movement.request_end().unwrap_or((0, point));
        let before = self.session.commands_written();
        self.approach.replaying = true;
        self.approach.press_run_ms = run_ms;
        let done = self.on_action(*action);
        self.approach.replaying = false;
        self.approach.press_run_ms = 0;
        if done.is_err() || self.session.commands_written() == before {
            self.movement.drop_request(now);
            eprintln!("approach: the press on {unit:?} at {at:?} wrote nothing; the hero stays");
            return Some(done.map(|_| true));
        }
        eprintln!("approach: 0x13 at the press to {unit:?} at {at:?} from {player:?}, {apart} apart: the server runs to it and interacts; drawn to {end:?} in {run_ms} ms at {now} ms");
        if kind == UNIT_OBJECT {
            self.approach.watch = Some(Watch { id, pressed_ms: now, written_ms: now, arrival_ms: now + run_ms, order: "at the press" });
        }
        let drawn_walk = self.movement.drawn_point_request();
        self.approach.pending = Some(Pending { action: *action, unit, started_ms: now, actor: None, rooms: Vec::new(), reassigned_in_range: false, pressed: true, drawn_walk, arrived_ms: None, npc: None, answered: false });
        Some(Ok(true))
    }

    /// The line (mask 0x804) between the hero on `player` and
    /// `unit` on `at` is free, or cannot be tested. A warp has no line test; the classic press on a town NPC walks
    /// the line from the NPC.
    fn free_line(&mut self, unit: Unit, player: [i32; 2], at: [i32; 2], now: u64) -> bool {
        let (Some(hero), Some(to)) = (position(player), position(at)) else { return true };
        let (hero, to) = ([hero.x, hero.y], [to.x, to.y]);
        let hit = match unit {
            Unit::Warp { .. } => return true,
            Unit::Object { id, .. } => self.movement.object_line_hit(hero, to, unit.size_x(), id),
            Unit::Npc { .. } => self.movement.line_hit(hero, to, unit.size_x(), true, None),
            Unit::Item { .. } | Unit::Player { .. } | Unit::Corpse { .. } => self.movement.line_hit(hero, to, unit.size_x(), false, None),
        };
        self.movement.line_note(hero, to, &unit, hit, now);
        hit.is_none()
    }

    /// Beyond 18 subtiles, a direct 0x13 or 0x04 can stop at an obstacle before reaching the
    /// object. Shorter paths allow A* detours. When
    /// the object `unit` on `at` is more than 18 sub-tiles from the hero on `player` and the server's own path to it
    /// is empty or ends out of range, a 0x01 / 0x03 run to the next far detour leg end
    /// (`d2r_game::click_path::far_detour_leg`, under 18 sub-tiles, a leg the server's own path repeats) is
    /// written and drawn; the queued interaction follows when the object is in reach. At most [`FAR_LEGS_MAX`]
    /// legs a press. `D2R_FAR_OBJECT_DETOUR=0`: off (the single WalkToUnit). Returns whether a leg was written.
    fn far_object_leg(&mut self, unit: Unit, player: [i32; 2], at: [i32; 2], now: u64) -> bool {
        if !matches!(unit, Unit::Object { .. }) || !d2r_game::click_path::far_object_detour_on() || self.approach.far_legs >= FAR_LEGS_MAX {
            return false;
        }
        let (Some(hero), Some(to)) = (position(player), position(at)) else { return false };
        let (hero, to) = ([hero.x, hero.y], [to.x, to.y]);
        let Some(planner) = self.movement.planner.as_ref() else { return false };
        let (dx, dy) = (i64::from(at[0] - player[0]), i64::from(at[1] - player[1]));
        if dx * dx + dy * dy <= 18 * 18 {
            return false;
        }
        // The server's own path to the object: a path that ends in range needs no detour.
        let Some(source) = planner.server_path(hero, to) else { return false };
        if source.points.last().is_some_and(|e| unit.in_range([i32::from(e[0]), i32::from(e[1])], at)) {
            return false;
        }
        let Some(leg) = planner.far_detour_leg(hero, to) else {
            eprintln!("approach: {unit:?} at {at:?} is {dx}/{dy} from {player:?} with a short server path ({} points) and no far detour leg", source.points.len());
            return false;
        };
        let run = self.approach.run && self.world.hud.stamina != Some(0);
        match self.movement.request_move(Position { x: leg[0], y: leg[1] }, run, self.world.player_id, self.world.position, now) {
            Ok(command) => {
                self.approach.far_legs += 1;
                eprintln!("approach: far object detour leg {} to {leg:?} for {unit:?} at {at:?} from {player:?} (server path {} points, ends {:?}): {command:?} at {now} ms",
                    self.approach.far_legs, source.points.len(), source.points.last());
                self.send_moves(vec![command]);
                true
            }
            Err(why) => {
                eprintln!("approach: no far detour leg to {leg:?} for {unit:?} ({why:?})");
                false
            }
        }
    }

    /// The move to the object or warp
    /// `unit` on `at` ended out of its range: a walk or run to the unit itself (0x02 / 0x04, unit type 2 or 5) is
    /// written and drawn; again only when the hero stands on another sub-tile than at the last one.
    /// Returns whether it was written; the queued interaction then waits again.
    fn object_rewalk(&mut self, unit: Unit, at: [i32; 2], now: u64) -> bool {
        let (kind, id) = match unit {
            Unit::Object { id, .. } => (UNIT_OBJECT, id),
            Unit::Warp { id } if self.movement.warp_press_on() => (UNIT_WARP, id),
            _ => return false,
        };
        let Some(point) = position(at) else { return false };
        let hero = self.approach_player(now).and_then(position).map(|p| [p.x, p.y]);
        if !self.movement.object_rewalk_start(id, hero) {
            return false;
        }
        let run = self.approach.run && self.world.hud.stamina != Some(0);
        self.movement_context();
        // Still more than 18 sub-tiles out of the server's reach: the next far detour leg.
        if let Some(from) = hero
            && kind == UNIT_OBJECT
            && self.far_object_leg(unit, [i32::from(from[0]), i32::from(from[1])], at, now)
        {
            return true;
        }
        let own = if kind == UNIT_OBJECT { self.movement.object_own(id) } else { None };
        let target = super::movement::UnitTarget { presence: None, at: point, size: unit.size_x(), own };
        match self.movement.request_unit_walk(kind, id, target, point, run, self.world.player_id, self.world.position, now) {
            Ok(command) => {
                eprintln!("approach: the move to {unit:?} at {at:?} ended out of range: {command:?} before the interaction at {now} ms");
                self.send_moves(vec![command]);
                true
            }
            Err(why) => {
                eprintln!("approach: no second move to {unit:?} ({why:?})");
                false
            }
        }
    }

    /// An actor's queued interaction needs confirmed range and the same target.
    /// The unanswered in-range press of a portal-binding object walks the hero
    /// to the object's subtile once, then writes the 0x13 again after the hero stops. Dropped by the answer, a queued
    /// approach, the object's removal or the hero leaving its surroundings (a warp).
    fn rewalk_tick(&mut self, now: u64) -> std::io::Result<()> {
        let Some(r) = self.approach.rewalk else { return Ok(()) };
        let watched = self.approach.watch.is_some_and(|w| w.id == r.id);
        let near = self.world.position.map(coords).is_some_and(|h| (h[0] - r.at[0]).abs().max((h[1] - r.at[1]).abs()) <= REWALK_NEAR);
        if !watched || !near || self.approach.pending.is_some() || !self.approach.objects.contains_key(&r.id) {
            self.approach.rewalk = None;
            return Ok(());
        }
        let moving = self.movement.moving() || self.movement.drawn_moving(now);
        match r.walked_ms {
            None => {
                if moving || now.saturating_sub(r.written_ms) < REWALK_GRACE_MS {
                    return Ok(());
                }
                let Some(point) = position(r.at) else {
                    self.approach.rewalk = None;
                    return Ok(());
                };
                let passable = self.movement.object_is_passable(r.id);
                let run = self.approach.run && self.world.hud.stamina != Some(0);
                self.movement_context();
                match self.movement.request_passable_object_move(point, point, passable, run, self.world.player_id, self.world.position, now) {
                    Ok(command) => {
                        eprintln!("approach: trapdoor object {} unanswered {} ms after the in-range 0x13, hero {:?} still: {command:?} to its subtile {:?} (classic out-of-range branch) at {now} ms",
                            r.id, now.saturating_sub(r.written_ms), self.world.position, r.at);
                        self.send_moves(vec![command]);
                        self.approach.rewalk = Some(Rewalk { walked_ms: Some(now), ..r });
                    }
                    Err(why) => {
                        eprintln!("approach: trapdoor object {} unanswered; no move to its subtile ({why:?})", r.id);
                        self.approach.rewalk = None;
                    }
                }
            }
            Some(walked) => {
                if moving || now.saturating_sub(walked) < REWALK_SETTLE_MS {
                    return Ok(());
                }
                self.approach.rewalk = None;
                eprintln!("approach: trapdoor 0x13 again to object {} after the walk, hero {:?} at {now} ms", r.id, self.world.position);
                self.approach.watch = Some(Watch { id: r.id, pressed_ms: r.written_ms, written_ms: now, arrival_ms: now, order: "trapdoor walk retry" });
                self.approach.replaying = true;
                let done = self.on_action(r.action);
                self.approach.replaying = false;
                done?;
            }
        }
        Ok(())
    }

    /// npc-first-click (`super::npc_approach`): the press on an NPC in range of the server's last point writes
    /// its 0x13 now (the owner's arm) and keeps a queue for the 0x27: an old point is found out by the ask.
    fn npc_press_in_range(&mut self, action: &Action, unit: Unit, actor: Option<ActorIdentity>, now: u64) -> std::io::Result<bool> {
        self.clear_approach();
        self.approach.replaying = true;
        let done = self.on_action(*action);
        self.approach.replaying = false;
        eprintln!("approach: npc {unit:?} in range of the server's last point {:?} at the press: the 0x13 now, its 0x27 awaited at {now} ms",
            self.approach.confirmed);
        let rooms = self.world.room_set();
        let npc = Some(super::npc_approach::NpcApproach::sent(now));
        self.approach.pending = Some(Pending { action: *action, unit, started_ms: now, actor, rooms, reassigned_in_range: false, pressed: false, drawn_walk: false, arrived_ms: None, npc, answered: false });
        done.map(|_| true)
    }

    /// npc-first-click (`super::npc_approach`): 0x59 and the walk / run to the NPC `unit` on its current point
    /// `at`, drawn from the server's last point. False: nothing was written.
    fn npc_walk(&mut self, unit: Unit, at: [i32; 2], now: u64) -> bool {
        let Unit::Npc { id, .. } = unit else { return false };
        let origin = self.world.position;
        let Some(player) = origin.map(coords) else { return false };
        let (Some(toward), Some(point)) = (position(stop_point(unit, player, at)), position(at)) else { return false };
        let run = self.approach.run && self.world.hud.stamina != Some(0);
        self.movement_context();
        let target = super::movement::UnitTarget { presence: Some(id), at: point, size: unit.size_x(), own: None };
        let command = match self.movement.request_unit_walk(UNIT_MONSTER, id, target, toward, run, self.world.player_id, origin, now) {
            Ok(command) => command,
            Err(why) => {
                eprintln!("approach: npc no walk to {unit:?} ({why:?})");
                return false;
            }
        };
        if let Some(stop) = self.wire.npc_stop(&self.world, id)
            && let Err(e) = self.session.send_message(&stop)
        {
            eprintln!("approach: could not send the NPC 0x59: {e}");
        }
        if let Err(e) = self.session.send_move(&command) {
            self.movement.end_npc_approach();
            eprintln!("movement: could not send {command:?}: {e}");
            return false;
        }
        if let Some(script) = self.movement_script.as_mut() {
            script.sent(&command);
        }
        eprintln!("approach: npc {command:?} to {unit:?} at {at:?} from the server's point {player:?} (stop {toward:?}) at {now} ms");
        true
    }

    /// npc-first-click (`super::npc_approach`): one tick of an NPC press: the decision on the server's hero, then
    /// its write.
    fn npc_tick(&mut self, mut p: Pending, mut state: super::npc_approach::NpcApproach, now: u64) -> std::io::Result<()> {
        use super::npc_approach::{server_range, NpcFacts, NpcStep};
        let Some((unit, at, actor)) = self.approach_unit(&p.action) else {
            self.movement.end_npc_approach();
            eprintln!("approach: npc {:?} is gone; the queued interaction is dropped at {now} ms", p.unit);
            return Ok(());
        };
        let Unit::Npc { size, .. } = unit else { return Ok(()) };
        if !p.answered {
            let why = if actor != p.actor {
                Some("the NPC is no longer the pressed one")
            } else if self.world.player_id.is_none() || self.movement.life != LifeState::Alive {
                Some("the hero is not alive")
            } else if self.held().busy() {
                Some("an interaction is held")
            } else {
                None
            };
            if let Some(why) = why {
                self.movement.end_npc_approach();
                eprintln!("approach: npc {unit:?}: {why}; the queued interaction is dropped at {now} ms");
                return Ok(());
            }
        }
        let facts = NpcFacts {
            now,
            confirmed: self.approach.confirmed,
            npc: at,
            npc_size: size,
            drawn: self.movement.request_focus(now).map(cell),
            drawn_moving: self.movement.drawn_moving(now),
            answered: p.answered,
            rtt: self.movement.round_trip(),
        };
        let step = state.step(&facts);
        state.apply(step, &facts);
        if step != NpcStep::Wait {
            let server = facts.confirmed.map_or("none".to_string(), |(c, t)| {
                format!("{c:?} ({} server range, {} ms old)", server_range(c, at, size), now.saturating_sub(t))
            });
            eprintln!("approach: npc {step:?} for {unit:?} at {at:?}: server point {server}, drawn {:?} moving {}, walks {} asks {} sends {}, {} ms after the press at {now} ms",
                facts.drawn, facts.drawn_moving, state.walks, state.asks, state.sends, now.saturating_sub(state.pressed_ms));
        }
        p.npc = Some(state);
        let action = p.action;
        match step {
            NpcStep::Wait => self.approach.pending = Some(p),
            NpcStep::Done => self.movement.end_npc_approach(),
            NpcStep::Drop { why } => {
                self.movement.end_npc_approach();
                eprintln!("approach: npc {unit:?}: {why}; the queued interaction is dropped at {now} ms");
                if state.sends >= super::npc_approach::SENDS && facts.confirmed.is_some_and(|(c, _)| server_range(c, at, size) <= super::npc_approach::SERVER_BEGIN) {
                    // Report unanswered 0x13 attempts when the confirmed hero is in range and no 0x27 arrived.
                    eprintln!("approach: npc SERVER REPORT: {} 0x13 to {unit:?} at {at:?} with the server's hero on {:?} ({:?} server range) got no 0x27 (level {:?}, game seed in the join log)",
                        state.sends, facts.confirmed, facts.confirmed.map(|(c, _)| server_range(c, at, size)), crate::npc_pick::interaction_town_level(&self.world));
                }
            }
            NpcStep::Ask => {
                if let Some(me) = self.world.player_id {
                    self.write_move(&d2_gs::movement::MoveCommand::RequestReassign { unit_type: 0, unit_id: me });
                }
                self.approach.pending = Some(p);
            }
            NpcStep::Walk { .. } => {
                if self.npc_walk(unit, at, now) {
                    self.approach.pending = Some(p);
                } else {
                    self.movement.end_npc_approach();
                    eprintln!("approach: npc {unit:?}: no walk was written; the queued interaction is dropped at {now} ms");
                }
            }
            NpcStep::Interact { .. } => {
                // An earlier 0x13 of this press (before a walk, or unanswered) must not hold the new one back.
                if let Action::InteractNpc { npc } = action {
                    self.npc_press.release_for_resend(npc);
                }
                self.approach.replaying = true;
                let done = self.on_action(action);
                self.approach.replaying = false;
                self.approach.pending = Some(p);
                done?;
            }
        }
        Ok(())
    }

    pub(super) fn approach_tick(&mut self, now: u64) -> std::io::Result<()> {
        if trapdoor_rewalk_on() {
            self.rewalk_tick(now)?;
        }
        let Some(p) = self.approach.pending.take() else { return Ok(()) };
        // npc-first-click: an NPC press decided on the server's hero (mode B: it is kept when the drawn walk ends).
        if let Some(state) = p.npc {
            return self.npc_tick(p, state, now);
        }
        if matches!(p.unit, Unit::Npc { .. }) && !self.movement.approaching_npc() {
            // Said (it was silent), for the ZIP 47e first NPC press with no menu
            eprintln!("approach: the walk to {:?} is no longer an NPC approach; its queued interaction is dropped at {now} ms", p.unit);
            return Ok(());
        }
        let Some((unit, at, actor)) = self.approach_unit(&p.action) else {
            self.movement.end_npc_approach();
            eprintln!("approach: {:?} is gone; the queued interaction is dropped", p.unit);
            return Ok(());
        };
        let player = if p.actor.is_some() {
            if self.world.player_id.is_none() || self.movement.life != LifeState::Alive || self.held().busy() {
                self.movement.end_npc_approach();
                return Ok(());
            }
            // A locally drawn walk to the unit is in range where the drawn hero is
            if self.movement.unit_walk_drawn() { self.approach_player(now) } else { self.world.position.map(coords) }
        } else {
            self.approach_player(now)
        };
        // In range with the line blocked is out of range (`movement` module note "Free line")
        let in_range = player.is_some_and(|me| unit.in_range(me, at) && self.free_line(unit, me, at, now));
        let drawn_end = p.actor.is_none() && approach_drawn_end_on();
        let moving = if drawn_end { self.movement.drawn_moving(now) } else { self.movement.moving() };
        let step = p.step(actor, in_range, moving, drawn_end, now);
        if step != PendingStep::Wait {
            self.movement.end_npc_approach();
        }
        if step != PendingStep::Wait && matches!(p.unit, Unit::Npc { .. }) && super::movement::move_trace_on() {
            eprintln!("move: npc approach {now} ms: {:?} from {} ms, {step:?}, confirmed {player:?}, target {at:?}, confirmed range {in_range}, moving {moving}", p.unit, p.started_ms);
        }
        match step {
            PendingStep::Wait => self.approach.pending = Some(p),
            // If the NPC moved out of range, retry the approach up to `NPC_REWALKS` times.
            PendingStep::Cancel if npc_rewalk_on()
                && npc_rewalk_rule(p.unit, p.actor, actor, in_range, moving, self.approach.npc_rewalks) =>
            {
                self.approach.npc_rewalks += 1;
                eprintln!("approach: the walk to {:?} ended out of range at {player:?} (target {at:?}) {} ms after the press; pressing it again ({}/{NPC_REWALKS}) at {now} ms",
                    p.unit, now.saturating_sub(p.started_ms), self.approach.npc_rewalks);
                self.approach.npc_rewalk_replay = true;
                let done = self.on_action(p.action);
                self.approach.npc_rewalk_replay = false;
                done?;
            }
            PendingStep::Cancel => eprintln!("approach: {:?} is no longer eligible or in flight; the queued interaction is dropped", p.unit),
            // The interaction was written at the press and the server interacts at the end of its
            // own run (`movement` module note "Object press"). ZIP 44 (`D2R_SHRINE_APPROACH`): if the drawn
            // arrival finishes in range and the server still has not answered (`watch` still armed after RTT
            // grace), resend one in-range `0x13` so distant shrines and early waypoint clicks always activate in 1 click.
            PendingStep::Interact if p.pressed && in_range => {
                if shrine_approach_on()
                    && let Unit::Object { id, .. } = unit
                    && self.approach.watch.is_some_and(|w| w.id == id)
                {
                    if moving {
                        self.approach.pending = Some(p);
                        return Ok(());
                    }
                    let arrived = p.arrived_ms.unwrap_or(now);
                    let grace = self.movement.round_trip().clamp(150, 350);
                    if now.saturating_sub(arrived) < grace {
                        self.approach.pending = Some(Pending { arrived_ms: Some(arrived), ..p });
                        return Ok(());
                    }
                    eprintln!("approach: object {id} unanswered {} ms after drawn arrival in range; resending 0x13 at {now} ms",
                        now.saturating_sub(arrived));
                    self.approach.watch = Some(Watch { id, pressed_ms: p.started_ms, written_ms: now, arrival_ms: now, order: "arrival retry in range" });
                    self.approach.replaying = true;
                    let done = self.on_action(p.action);
                    self.approach.replaying = false;
                    done?;
                    return Ok(());
                }
                if super::movement::move_trace_on() {
                    eprintln!("move: trace {now} unit press: {:?} in range at {player:?}, {} ms after the press; nothing more is written", p.unit, now.saturating_sub(p.started_ms));
                }
            }
            PendingStep::Interact => {
                // An object's or a warp's move that ended out of range runs to the unit before the
                // interaction (`movement` module notes "Walk to an object" and "Warp press")
                if !in_range && self.object_rewalk(unit, at, now) {
                    let drawn_walk = self.movement.drawn_point_request();
                    self.approach.pending = Some(Pending { started_ms: now, pressed: false, drawn_walk, arrived_ms: None, ..p });
                    return Ok(());
                }
                if matches!(unit, Unit::Warp { .. }) {
                    self.approach.warp_next_ms = now + WARP_PRESS_MS; // Restart the cooldown for the pending interaction.
                    // The write is logged with its place
                    eprintln!("approach: 0x13 to {unit:?} {} ms after the press ({}), hero {player:?}, moving {moving} at {now} ms", now.saturating_sub(p.started_ms), if in_range { "in range of the drawn hero" } else { "the move ended out of range" });
                }
                if let Unit::Object { id, .. } = unit {
                    let arrival_ms = self.movement.arrival_ms().unwrap_or(now);
                    self.approach.watch = Some(Watch { id, pressed_ms: p.started_ms, written_ms: now, arrival_ms, order: if in_range { "in range of the drawn hero" } else { "the move ended" } });
                    eprintln!("approach: 0x13 to {unit:?} {} ms after the press ({}), hero {player:?}, moving {moving} at {now} ms", now.saturating_sub(p.started_ms), if in_range { "in range of the drawn hero" } else { "the move ended out of range" });
                }
                self.approach.replaying = true;
                let done = self.on_action(p.action);
                self.approach.replaying = false;
                done?;
                // If the walk-first arrival sent `0x13` in drawn range,
                // keep one RTT-grace retry armed so a 1-subtile server arrival lag never drops the shrine activation.
                if shrine_approach_on()
                    && in_range
                    && matches!(unit, Unit::Object { .. })
                    && self.approach.watch.is_some()
                {
                    self.approach.pending = Some(Pending { pressed: true, arrived_ms: Some(now), ..p });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(d2r_private_overlay)]
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/play/_hook_approach_tests.rs"));

    #[test]
    fn an_npc_walk_that_ended_short_walks_again_twice() {
        let npc = Unit::Npc { id: 5, size: 2 };
        let gheed = Some(ActorIdentity::TownNpc);
        assert!(npc_rewalk_rule(npc, gheed, gheed, false, false, 0), "r68b: ended 12 sub-tiles short");
        assert!(npc_rewalk_rule(npc, gheed, gheed, false, false, 1));
        assert!(!npc_rewalk_rule(npc, gheed, gheed, false, false, NPC_REWALKS), "bounded");
        assert!(!npc_rewalk_rule(npc, gheed, gheed, true, false, 0), "in range interacts");
        assert!(!npc_rewalk_rule(npc, gheed, gheed, false, true, 0), "still walking");
        assert!(!npc_rewalk_rule(npc, gheed, None, false, false, 0), "the NPC is gone");
        assert!(!npc_rewalk_rule(Unit::Item { id: 1 }, gheed, gheed, false, false, 0), "NPCs only");
    }

    /// NPC and warp ranges are 2 and 4 respectively. Object range depends on its footprint.
    #[test]
    fn the_press_ranges_follow_the_classic_tests() {
        let npc = Unit::Npc { id: 1, size: 2 };
        assert!(npc.in_range([100, 100], [101, 101]));
        assert!(npc.in_range([100, 100], [102, 100]));
        // the near table: 4 subtiles apart is range 2, 5 apart range 4
        assert!(npc.in_range([100, 100], [104, 100]));
        assert!(!npc.in_range([100, 100], [105, 100]));
        assert!(!npc.in_range([100, 100], [110, 100]));
        let warp = Unit::Warp { id: 1 };
        assert!(warp.in_range([100, 100], [103, 103]));
        assert!(!warp.in_range([100, 100], [106, 100]));
        // a 2 x 2 object (a waypoint is larger): inside the size box plus one subtile
        let obj = Unit::Object { id: 1, size: [2, 2] };
        assert!(obj.in_range([100, 100], [100, 100]));
        assert!(obj.in_range([100, 102], [100, 100]));
        assert!(obj.in_range([98, 100], [100, 100]));
        assert!(!obj.in_range([96, 100], [100, 100]));
        assert!(!obj.in_range([100, 105], [100, 100]));
        // a size 0 object: the 3 x 3 around it
        assert!(object_in_range([101, 99], [100, 100], [0, 0]));
        assert!(!object_in_range([102, 100], [100, 100], [0, 0]));
        // a ground item: distance 4 or less with the point size 1
        let item = Unit::Item { id: 1 };
        assert!(item.in_range([100, 100], [100, 100]) && item.in_range([100, 100], [103, 102]));
        assert!(!item.in_range([100, 100], [108, 100]));
        let stop = stop_point(item, [100, 100], [130, 100]);
        assert!(item.in_range(stop, [130, 100]) && !item.in_range([stop[0] - 1, 100], [130, 100]), "{stop:?}");
        // another player (size 2 against size 2): distance 4 or less, the near table as for a size 2 NPC
        let player = Unit::Player { id: 1 };
        assert!(player.in_range([100, 100], [100, 100]) && player.in_range([100, 100], [105, 100]));
        assert!(!player.in_range([100, 100], [107, 100]) && !player.in_range([100, 100], [120, 100]));
        let stop = stop_point(player, [100, 100], [140, 100]);
        assert!(player.in_range(stop, [140, 100]) && !player.in_range([stop[0] - 1, 100], [140, 100]), "{stop:?}");
    }

    /// Approach a corpse outside the default melee reach before casting.
    #[test]
    fn a_melee_corpse_skill_needs_melee_range() {
        let corpse = Unit::Corpse { id: 7, size: 2 };
        assert_eq!(corpse.wire(), Some((UNIT_MONSTER, 7)));
        assert!(corpse.in_range([100, 100], [100, 100]) && corpse.in_range([100, 100], [103, 100]));
        assert!(corpse.in_range([100, 100], [103, 101]));
        assert!(!corpse.in_range([100, 100], [104, 100]) && !corpse.in_range([100, 100], [130, 100]));
        // a small (size 1) corpse is one range farther at the same offset
        let small = Unit::Corpse { id: 8, size: 1 };
        assert!(small.in_range([100, 100], [102, 100]) && !small.in_range([100, 100], [103, 101]));
        let stop = stop_point(corpse, [100, 100], [140, 100]);
        assert!(corpse.in_range(stop, [140, 100]) && !corpse.in_range([stop[0] - 1, 100], [140, 100]), "{stop:?}");
    }

    /// A refused warp press does not extend the 500 ms interval.
    #[test]
    fn a_warp_press_is_taken_once_per_500_ms() {
        let mut a = Approach { on: true, ..Approach::default() };
        assert!(a.warp_press(1_000));
        assert!(!a.warp_press(1_001) && !a.warp_press(1_499));
        assert!(a.warp_press(1_500));
        assert!(!a.warp_press(1_999) && a.warp_press(2_000));
    }

    /// The estimated stop is the first subtile in range on the line (module note, HYPOTHESIS).
    #[test]
    fn the_approach_stops_where_the_range_is_reached() {
        let npc = Unit::Npc { id: 1, size: 2 };
        let stop = stop_point(npc, [100, 100], [120, 100]);
        assert!(npc.in_range(stop, [120, 100]) && !npc.in_range([stop[0] - 1, 100], [120, 100]), "{stop:?}");
        assert_eq!(stop_point(npc, [100, 100], [101, 100]), [100, 100], "already in range");
        let warp = Unit::Warp { id: 1 };
        let stop = stop_point(warp, [100, 100], [80, 120]);
        assert!(warp.in_range(stop, [80, 120]) && stop[0] < 100 && stop[1] > 100, "{stop:?}");
    }

    /// With the chest in the plan collision the stop is
    /// the end of the server's path to the chest's sub-tile; without it (or without a planner) the line estimate stays.
    #[test]
    fn an_object_stop_is_the_server_path_end() {
        let chest = Unit::Object { id: 42, size: [1, 1] };
        let at = [5000, 5000];
        let player = [5008, 4998];
        let planner = super::super::movement::test_support::planner(|x, y| [x, y] == at);
        let end = planner.server_path([5008, 4998], [5000, 5000]).unwrap().points.last().map(|&[x, y]| [i32::from(x), i32::from(y)]).unwrap();
        let stop = server_stop(Some(&planner), chest, player, at).expect("a server stop");
        assert_eq!(stop, end);
        assert!(stop != at && chest.in_range(stop, at), "{stop:?}");
        let open = super::super::movement::test_support::planner(|_, _| false);
        assert_eq!(server_stop(Some(&open), chest, player, at), None, "the plan collision lacks the chest");
        assert_eq!(server_stop(None, chest, player, at), None);
    }

    /// The object table follows 0x51 and its removal; an act load clears the queue.
    #[test]
    fn objects_and_warps_follow_the_world() {
        let mut a = Approach { on: true, ..Approach::default() };
        a.insert_object(7, 119, [5000, 5000], [2, 2]);
        assert!(a.objects.contains_key(&7));
        a.on_event(&WorldEvent::Monster(d2_gs::monsters::MonsterPacket::Removed {
            unit: d2_gs::monsters::UnitRef { unit_type: 2, id: d2_gs::monsters::ServerUnitId(7) },
        }));
        assert!(!a.objects.contains_key(&7));
        let warp = d2_gs::d2gs_messages::ServerMessage::AssignWarp(d2_gs::d2gs_messages::s2c::AssignWarp { unit_type: 5, unit_id: 9, class_id: 3, x: 5100, y: 5200 });
        a.on_frame(&warp.encode());
        assert_eq!(a.warps.get(&9), Some(&[5100, 5200]));
        a.pending = Some(Pending { action: Action::ApproachRun { run: true }, unit: Unit::Warp { id: 9 }, started_ms: 0, actor: None, rooms: Vec::new(), reassigned_in_range: false, pressed: false, drawn_walk: false, arrived_ms: None, npc: None, answered: false });
        a.on_event(&WorldEvent::UnloadComplete);
        assert!(a.pending.is_none() && a.warps.is_empty());
    }

    #[test]
    fn s2c08_retained_room_remove_retires_only_the_typed_target() {
        use d2_gs::d2gs::decode_world_typed;
        use crate::monster_view::ActorKey;
        use crate::stash_pick::ObjectKey;
        let event = |bytes: &[u8]| {
            let (event, used) = decode_world_typed(bytes).unwrap().unwrap();
            assert_eq!(used, bytes.len());
            event
        };
        let mut a = Approach { on: true, ..Default::default() };
        let object = ObjectKey { guid: 13, generation: 1 };
        a.pending = Some(Pending {
            action: Action::OperateStash { object }, unit: Unit::Object { id: 13, size: [2, 2] },
            started_ms: 1, actor: None, rooms: vec![], reassigned_in_range: false, pressed: false, drawn_walk: false, arrived_ms: None, npc: None, answered: false,
        });
        // Retained live62 rows 156-159: room, monster 7, object 13, next room.
        let room = [0x08, 0x70, 0x03, 0x90, 0x03, 1];
        a.on_event(&event(&room));
        assert!(a.pending.is_some());
        a.on_event(&event(&[0x0a, 1, 7, 0, 0, 0]));
        a.on_event(&event(&[0x5c, 13, 0, 0, 0]));
        assert!(a.pending.is_some(), "the roster GUID is a different unit type");
        a.on_event(&event(&[0x0a, 2, 13, 0, 0, 0]));
        assert!(a.pending.is_none(), "an exact 0x0A also cancels a point-approached object");
        a.on_event(&event(&[0x07, 0x70, 0x03, 0x90, 0x03, 1]));
        assert!(a.pending.is_none(), "the same room can re-enter without reviving an old target");

        let npc = ActorKey { id: d2_gs::monsters::ServerUnitId(7), spawn: 2 };
        a.pending = Some(Pending { action: Action::InteractNpc { npc }, unit: Unit::Npc { id: 7, size: 2 },
            started_ms: 5, actor: Some(ActorIdentity::TownNpc), rooms: vec![], reassigned_in_range: false, pressed: false, drawn_walk: false, arrived_ms: None, npc: None, answered: false });
        a.on_event(&event(&[0x08, 0x70, 0x03, 0x90, 0x03, 2]));
        a.on_event(&event(&room));
        a.on_event(&event(&[0x5c, 7, 0, 0, 0]));
        assert!(a.pending.is_some(), "neither room origin nor roster GUID substitutes for the current NPC");
    }



    #[test]
    fn s2c08_keeps_held_ground_movement_and_current_roster_generation() {
        use super::super::movement::{MovementLane, Velocities};
        use crate::world::ClientWorld;
        use d2_gs::d2gs::decode_world_typed;

        fn player(id: u8, name: &[u8]) -> [u8; 26] {
            let mut frame = [0; 26];
            frame[..6].copy_from_slice(&[0x59, id, 0, 0, 0, 1]);
            frame[6..6 + name.len()].copy_from_slice(name);
            frame[22..].copy_from_slice(&[0x88, 0x13, 0xec, 0x13]);
            frame
        }
        let mut world = ClientWorld::new("Sage");
        let mut approach = Approach { on: true, ..Default::default() };
        let mut lane = MovementLane::new(Some(Velocities { walk_run: vec![[6, 9]; 2] }), true, false);
        lane.set_context(Some(1), false);
        lane.log = false;
        let apply = |w: &mut ClientWorld, m: &mut MovementLane, a: &mut Approach, bytes: &[u8], now| {
            let (event, used) = decode_world_typed(bytes).unwrap().unwrap();
            assert_eq!(used, bytes.len());
            w.apply(&event);
            m.observe(&event, w.position, w.player_id, now);
            a.on_event(&event);
        };
        let main = [0x07, 0x68, 0x04, 0x50, 0x04, 1];
        let neighbor = [0x07, 0x60, 0x04, 0x58, 0x04, 1];
        let overlap = [0x07, 0x60, 0x04, 0x58, 0x04, 2];
        for frame in [&player(3, b"Sage")[..], &player(7, b"Peer"), &main, &neighbor, &overlap] {
            apply(&mut world, &mut lane, &mut approach, frame, 0);
        }
        let origin = world.position;
        let generation = lane.players.units[&7].generation;
        let walk = Position { x: 5020, y: 5100 };
        lane.request_move(walk, true, world.player_id, origin, 10).unwrap();
        let clock = std::time::Instant::now();
        let before = lane.view(clock);
        // Retained row 193 removes level 1 only. Its same-origin level 2 peer remains.
        apply(&mut world, &mut lane, &mut approach, &[0x08, 0x60, 0x04, 0x58, 0x04, 1], 15);
        assert!(world.room_set().contains(&(2, 0x460, 0x458)));
        assert!(!world.room_set().contains(&(1, 0x460, 0x458)));
        assert_eq!(lane.view(clock), before);
        assert_eq!((world.position, lane.players.units[&7].generation), (origin, generation));

        apply(&mut world, &mut lane, &mut approach, &[0x5c, 7, 0, 0, 0], 20);
        assert!(!lane.players.units.contains_key(&7));
        apply(&mut world, &mut lane, &mut approach, &neighbor, 25);
        apply(&mut world, &mut lane, &mut approach, &player(7, b"Peer"), 30);
        assert!(lane.players.units[&7].generation > generation);
        assert_eq!(lane.view(clock), before);
        assert_eq!(world.position, origin);
        assert!(lane.request_move(Position { x: 5025, y: 5100 }, true, world.player_id, origin, 40).is_ok());
    }

    /// The Den's arrival point is out of the range
    /// of the Blood Moor's warp; a placement beside the warp is not.
    #[test]
    fn a_placement_on_another_level_is_away_from_the_warp() {
        let warp = Unit::Warp { id: 1 };
        assert!(placed_away(warp, Position { x: 7642, y: 5150 }, [4586, 5739]));
        assert!(!placed_away(warp, Position { x: 4588, y: 5740 }, [4586, 5739]));
    }

    /// A locally drawn object / warp approach triggers its follow-up (rewalk or
    /// 0x13) immediately at drawn arrival (even under `SETTLE_MS = 250 ms` and without waiting `RESYNC_GRACE_MS =
    /// 1500 ms` for request expiry), rounds fractional drawn positions to the nearest sub-tile, and keeps confirmed
    /// actor (`Unit::Npc`) semantics unchanged.
    #[test]
    fn drawn_approach_ends_at_arrival_and_rounds_cell() {
        let chest = Unit::Object { id: 25, size: [1, 1] };
        let p = Pending {
            action: Action::ApproachRun { run: true },
            unit: chest,
            started_ms: 1_000,
            actor: None,
            rooms: Vec::new(),
            reassigned_in_range: false,
            pressed: false,
            drawn_walk: true,
            arrived_ms: None, npc: None, answered: false,
        };
        // still walking (short 80 ms walk): waits
        assert_eq!(p.step(None, false, true, true, 1_040), PendingStep::Wait);
        // drawn walk finishes at 1_080 (< SETTLE_MS 250): drawn_end triggers immediately; old behavior waited until 1_250
        assert_eq!(p.step(None, false, false, true, 1_080), PendingStep::Interact);
        assert_eq!(p.step(None, false, false, false, 1_080), PendingStep::Wait);
        assert_eq!(p.step(None, false, false, false, 1_000 + SETTLE_MS), PendingStep::Interact);

        // rounded drawn cell avoids off-by-one miss on fractional arrival coordinates
        let at = [5867, 4861];
        assert_eq!(cell_at([5865.99, 4858.99], true), [5866, 4859]);
        assert_eq!(cell_at([5865.99, 4858.99], false), [5865, 4858]);
        assert!(chest.in_range(cell_at([5865.99, 4858.99], true), at));
        assert!(!chest.in_range(cell_at([5865.99, 4858.99], false), at));

        // confirmed actor approach does not use drawn_end and preserves SETTLE_MS + Cancel out of range
        let npc = Pending {
            action: Action::ApproachRun { run: true },
            unit: Unit::Npc { id: 7, size: 2 },
            started_ms: 1_000,
            actor: Some(ActorIdentity::TownNpc),
            rooms: Vec::new(),
            reassigned_in_range: false,
            pressed: false,
            drawn_walk: false,
            arrived_ms: None, npc: None, answered: false,
        };
        assert_eq!(npc.step(Some(ActorIdentity::TownNpc), false, false, false, 1_080), PendingStep::Wait);
        assert_eq!(npc.step(Some(ActorIdentity::TownNpc), false, false, false, 1_000 + SETTLE_MS), PendingStep::Cancel);
    }
}
