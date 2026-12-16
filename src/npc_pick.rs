//! npc_pick: identified town NPCs for the non-combat pointer path. Game-state side only: this
//! module reads `ClientWorld` (the live monster registry and the town state) and sends nothing. The renderer, the
//! hover and the window belong to grassref (`stash_pick::pick_world`, `world_feed`) and presentation-client
//! (`presentation/window.rs`, `Action`).
//!
//! # Data flow
//!
//! - `TownNpcViews::publish` supplies the confirmed identities for the frame's ordinary world pick.
//! - `world_pointer::ordinary_target` and the window queue `Action::InteractNpc` for the actor they drew.
//! - `world_pointer::NpcPress` rechecks that key and binds confirmation to the successfully written 0x13.
//! - `TownNpcMenu` keeps the accepted spawn and town level while the menu is open. Quest offers and queued
//!   Talk actions lose that interaction when the spawn or town identity is lost.
//!
//! # Identity rules (AUTHORED, CPU only)
//!
//! An [`ActorKey`] is an identified town NPC only while all of these hold:
//! - **Live, exact instance.** The registry holds a unit with this server id and this `spawn`
//!   (`monsters::MonsterRegistry`). The key is the renderer's own instance key (`monster_view::ActorKey`), so the hover
//!   and the check agree on one identity.
//!   - A removal (0x0A) drops the unit: the key no longer resolves.
//!   - A reused GUID is a new `0xAC`: the registry raises `spawn` (also after a missed 0x0A), so the old key never
//!     resolves to the new unit's class, and the new key never to the old one.
//!   - An act load (`WorldEvent::ActLoaded` -> `MonsterRegistry::reset_act`) drops every unit and keeps the spawn
//!     counters, so a GUID the next act assigns again is a new key.
//! - **Alive.** `MonsterUnit::alive` (not DEATH / DEAD).
//! - **In town or confirmed non-town quest NPC.** Town NPCs require the player and NPC to resolve to the current
//!   act's town via the server's revealed rooms (0x07 / 0x08) and the installed town table. Friendly non-town
//!   quest/side NPCs (`crate::wire::greeting::SIDE_NPCS`, such as Worldstone Chamber Tyrael, Tal Rasha's Chamber
//!   Tyrael, Tristram Deckard Cain, Izual's Spirit, Hadriel, Frozen River Anya, and Arreat Summit Ancient Statues)
//!   are eligible in any confirmed area level while alive, never hostile monsters.
//! - **NPC class with a menu.** The class from `0xAC` must have a `d2_gs::npc_menu::menu_of` record (and when the
//!   installed monster catalog resolved the class, both `npc` and `interact` flags must be set).
//!   `NpcMenuSession::on_npc_info` uses the same table when the server sends 0x27.
//!
//! The server checks life, the monstats `interact` flag and distance on 0x13. The client leaves
//! distance to the server. Town-only classes remain excluded outside town.
//!
//! In the installed monstats.txt, town NPCs in all five acts have `npc`, `interact` and `inTown` set.
//! The 47 distinct classes in `npc_menu::NPC_MENUS` (48 entries, class 257 twice) match the 47 rows
//! with `interact` set. D2R parity remains unverified for the interaction rules, out-of-town behavior,
//! menu entries added at runtime, the 1.14d table and the NPC hover cursor and name color.

use std::sync::Arc;

use d2_gs::d2gs::WorldEvent;
use d2_gs::monsters::ServerUnitId;
use d2_gs::npc_menu::{menu_of, MenuEntry, NpcCommand, NpcInfo, NpcMenuSession, UNIT_MONSTER};

use crate::monster_view::ActorKey;
use crate::monsters::MonsterUnit;
use crate::world::ClientWorld;

/// One identified town NPC (module rules).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TownNpc {
    /// The renderer's instance key: server id plus the registry's spawn counter.
    pub key: ActorKey,
    /// Server GUID (the 0x13 / 0x2F / 0x30 unit id).
    pub guid: u32,
    /// monstats row, from the unit's `0xAC`.
    pub class: u16,
    /// Localized class name from the registry (`MonsterClassView::name`); `None`: unresolved, no title.
    pub title: Option<String>,
    /// The original menu entries of the class (`npc_menu::NPC_MENUS`), before the run-time additions.
    pub menu: &'static [MenuEntry],
}

/// The identified town NPCs of one snapshot, ascending by key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TownNpcList {
    pub npcs: Vec<TownNpc>,
}

impl TownNpcList {
    /// The identified NPC of this exact instance key (the window's pointer result), if any.
    pub fn get(&self, key: ActorKey) -> Option<&TownNpc> {
        self.npcs.binary_search_by(|n| n.key.cmp(&key)).ok().map(|i| &self.npcs[i])
    }
}

struct NpcTown {
    level: u16,
    mixed_rooms: Vec<(u8, u16, u16)>,
}

impl NpcTown {
    fn from_world(world: &ClientWorld) -> Option<Self> {
        if let Some(level) = world.town_level() {
            return Some(Self { level, mixed_rooms: Vec::new() });
        }

        // The near-room set can include wilderness while the player and NPC still stand in town.
        // Use the same position-based room resolution as the cast guard in that case.
        let town_levels = world.towns.as_deref()?;
        let act = usize::from(world.monsters.act()?);
        let level = *crate::casts::TOWN_LEVELS.get(act)?;
        let position = world.position?;
        let rooms = world.room_set();
        if !town_levels.contains(level)
            || !rooms.iter().any(|room| u16::from(room.0) == level)
            || !rooms.iter().any(|room| !town_levels.contains(u16::from(room.0)))
            || crate::portal_pick::level_at(&rooms, (position.x, position.y)) != Some(level)
        {
            return None;
        }
        Some(Self { level, mixed_rooms: rooms })
    }

    fn contains(&self, unit: &MonsterUnit) -> bool {
        let position = unit.position;
        self.mixed_rooms.is_empty()
            || crate::portal_pick::level_at(&self.mixed_rooms, (position.x, position.y)) == Some(self.level)
    }
}

/// The player's town for ordinary town-NPC checks (`None` outside town).
pub fn interaction_town_level(world: &ClientWorld) -> Option<u16> {
    NpcTown::from_world(world).map(|town| town.level)
}

/// The player's confirmed area level for NPC requests and reply lifetime checks (town or non-town).
pub fn interaction_level(world: &ClientWorld) -> Option<u16> {
    if let Some(town) = NpcTown::from_world(world) {
        return Some(town.level);
    }
    if let Some(level) = world.current_level() {
        return Some(level);
    }
    let position = world.position?;
    let rooms = world.room_set();
    (!rooms.is_empty()).then(|| crate::portal_pick::level_at(&rooms, (position.x, position.y))).flatten()
}

/// True for friendly non-town quest/side NPC classes (`SIDE_NPCS`: Worldstone Chamber Tyrael,
/// Tal Rasha's Chamber Tyrael, Tristram Deckard Cain, Izual's Spirit, Hadriel, Frozen River Anya,
/// Arreat Summit Ancient Statues, Flavie, Act II guards).
fn is_side_npc(class: u16) -> bool {
    crate::wire::greeting::SIDE_NPCS.contains(&class)
}

fn confirmed_npc_unit<'a>(
    world: &'a ClientWorld,
    town: Option<&NpcTown>,
    area_level: Option<u16>,
    key: ActorKey,
) -> Option<(&'a MonsterUnit, &'static [MenuEntry])> {
    let unit = world.monsters.get(key.id).filter(|u| u.spawn == key.spawn && u.alive())?;
    // When a monster catalog resolved this class, require both `npc` and `interact` flags
    // so hostile monsters can never become interactable.
    if unit.class.id.is_some() && !(unit.class.npc && unit.class.interact) {
        return None;
    }
    let class = unit.class.class.0;
    let menu = menu_of(class)?;
    if town.is_some_and(|t| t.contains(unit)) {
        return Some((unit, menu));
    }
    if is_side_npc(class) && area_level.is_some() {
        return Some((unit, menu));
    }
    None
}

fn npc_in(
    world: &ClientWorld,
    town: Option<&NpcTown>,
    area_level: Option<u16>,
    key: ActorKey,
) -> Option<TownNpc> {
    let (unit, menu) = confirmed_npc_unit(world, town, area_level, key)?;
    Some(TownNpc { key, guid: key.id.0, class: unit.class.class.0, title: unit.class.name.clone(), menu })
}

/// The identified interactable NPC of `key` in `world` now, else `None` (module rules).
pub fn town_npc(world: &ClientWorld, key: ActorKey) -> Option<TownNpc> {
    let town = NpcTown::from_world(world);
    let area_level = town.as_ref().map(|t| t.level).or_else(|| interaction_level(world));
    npc_in(world, town.as_ref(), area_level, key)
}

/// Every identified interactable NPC of `world` now (town NPCs in town, plus confirmed non-town
/// quest/side NPCs in non-town areas), ascending by key.
pub fn town_npcs(world: &ClientWorld) -> Vec<TownNpc> {
    let town = NpcTown::from_world(world);
    let area_level = town.as_ref().map(|t| t.level).or_else(|| interaction_level(world));
    if town.is_none() && area_level.is_none() {
        return Vec::new();
    }
    let mut npcs: Vec<TownNpc> = world.monsters.units().filter_map(|unit| {
        npc_in(world, town.as_ref(), area_level, ActorKey { id: unit.id, spawn: unit.spawn })
    }).collect();
    npcs.sort_by_key(|npc| npc.key);
    npcs
}

/// The window asked to interact with `key`: the GUID for `NpcMenuSession::interact` only if `key` is still an
/// identified interactable NPC (module rules), else `None` and nothing is sent.
pub fn interact_target(world: &ClientWorld, key: ActorKey) -> Option<u32> {
    let town = NpcTown::from_world(world);
    let area_level = town.as_ref().map(|t| t.level).or_else(|| interaction_level(world));
    confirmed_npc_unit(world, town.as_ref(), area_level, key).map(|_| key.id.0)
}

/// The spawn behind the current menu, including later quest offers from that same interaction.
#[derive(Default)]
pub struct TownNpcMenu {
    open: Option<(ActorKey, u16)>,
    closing: Option<(ActorKey, u16)>,
    initializing: Option<PendingNpcInit>,
}

struct PendingNpcInit {
    key: ActorKey,
    level: u16,
    info: NpcInfo,
    menu: NpcMenuSession,
}

/// Commit local NPC close (`retire`) and services
/// ONLY AFTER the outgoing `C->S 0x30` write succeeds (`Ok(true)`). `D2R_NPC_CLOSE_AFTER_WRITE=0`
/// restores legacy pre-write retirement.
pub fn npc_close_after_write_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_NPC_CLOSE_AFTER_WRITE").map_or(true, |v| v.trim() != "0"))
}

impl TownNpcMenu {
    pub fn on_info(
        &mut self,
        press: &mut crate::world_pointer::NpcPress,
        world: &mut ClientWorld,
        menu: &NpcMenuSession,
        info: &NpcInfo,
        held: crate::world_pointer::HeldInteraction,
    ) -> bool {
        if info.unit_type != UNIT_MONSTER {
            world.apply(&WorldEvent::NpcInfo(*info));
            return false;
        }
        if let Some((key, level)) = self.open
            && info.guid == key.id.0
            && menu.open().is_some_and(|open| open.npc == info.guid)
            && Self::is_current(world, key, level)
        {
            // The initial handshake already ran. A quest follow-up updates the offer in this menu.
            world.apply(&WorldEvent::NpcInfo(*info));
            return false;
        }
        if self.initializing.is_some() || self.closing.is_some() {
            // Said, as the other 0x27 refusals (`NpcPress::on_info`)
            eprintln!("npc menu: 0x27 for NPC {} ignored: a menu is still {}", info.guid,
                if self.initializing.is_some() { "initializing" } else { "closing" });
            return false;
        }
        // NpcPress checks the exact clicked spawn. Prepare the menu on a copy until the init is written.
        let mut next_menu = *menu;
        if press.on_info(world, &mut next_menu, info, held).is_none() {
            return false;
        }
        let (Some(level), Some(unit)) = (interaction_level(world), world.monsters.get(ServerUnitId(info.guid))) else {
            return false;
        };
        let key = ActorKey { id: unit.id, spawn: unit.spawn };
        self.initializing = Some(PendingNpcInit { key, level, info: *info, menu: next_menu });
        true
    }

    pub fn init_pending(&self) -> bool {
        self.initializing.is_some()
    }

    pub fn flush_init(
        &mut self,
        world: &mut ClientWorld,
        menu: &mut NpcMenuSession,
        held: crate::world_pointer::HeldInteraction,
        write: impl FnOnce(u32) -> std::io::Result<bool>,
    ) -> std::io::Result<Option<u32>> {
        let Some(init) = self.initializing.take() else { return Ok(None) };
        if held.busy() || menu.open().is_some() || self.closing.is_some()
            || !Self::is_current(world, init.key, init.level)
        {
            return Ok(None);
        }
        let npc = init.key.id.0;
        if !write(npc)? {
            self.initializing = Some(init);
            return Ok(None);
        }
        self.open = Some((init.key, init.level));
        *menu = init.menu;
        world.apply(&WorldEvent::NpcInfo(init.info));
        Ok(Some(npc))
    }

    /// The exact accepted NPC behind this open menu, if it is still live in the same area.
    pub fn confirmed_key(&self, world: &ClientWorld, menu: &NpcMenuSession) -> Option<ActorKey> {
        let open = menu.open()?;
        let (key, level) = self.open?;
        let town = NpcTown::from_world(world);
        let area_level = town.as_ref().map(|t| t.level).or_else(|| interaction_level(world))?;
        if key.id.0 != open.npc || area_level != level {
            return None;
        }
        let (unit, _) = confirmed_npc_unit(world, town.as_ref(), Some(area_level), key)?;
        (unit.class.class.0 == open.class).then_some(key)
    }

    /// The accepted interaction stays current while its chosen service replaces the visible menu.
    pub fn confirmed_interaction(&self, world: &ClientWorld) -> Option<ActorKey> {
        let (key, level) = self.open?;
        Self::is_current(world, key, level).then_some(key)
    }

    /// An explicit close transfers the accepted binding out of the local UI.
    /// With `D2R_NPC_CLOSE_AFTER_WRITE` (default on), local retirement is deferred until
    /// `flush_close_commit` confirms the outgoing `C->S 0x30` write returned `Ok(true)`.
    pub fn begin_close(&mut self, world: &mut ClientWorld, menu: &mut NpcMenuSession, npc: u32) -> bool {
        let Some(binding) = self.open.filter(|&(key, level)| key.id.0 == npc && Self::is_current(world, key, level)) else {
            return false;
        };
        if !npc_close_after_write_on() {
            self.retire(world, menu, npc);
        }
        self.closing = Some(binding);
        true
    }

    pub fn close_pending(&self) -> bool {
        self.closing.is_some()
    }

    /// Retain the intent only when the writer confirms it is safe to retry the whole frame.
    #[allow(dead_code)]
    pub(crate) fn flush_close(
        &mut self,
        world: &ClientWorld,
        write: impl FnOnce(u32) -> std::io::Result<bool>,
    ) -> std::io::Result<()> {
        self.revalidate_close(world);
        let Some((key, _)) = self.closing else { return Ok(()) };
        match write(key.id.0) {
            Ok(false) => Ok(()),
            result => {
                self.closing = None;
                result.map(|_| ())
            }
        }
    }

    /// Write `C->S 0x30` and commit local retirement
    /// (`self.retire`) ONLY AFTER the write returns `Ok(true)`.
    /// - `Ok(Some)`: write succeeded and local menu/binding retired (caller should retire services).
    /// - `Ok(None)`: nothing pending or write returned `Ok(false)` (would-block; local state preserved for retry).
    /// - `Err(e)`: write failed; local `open` / `menu` preserved intact, `closing` cleared so caller can report/retry.
    pub fn flush_close_commit(
        &mut self,
        world: &mut ClientWorld,
        menu: &mut NpcMenuSession,
        write: impl FnOnce(u32) -> std::io::Result<bool>,
    ) -> std::io::Result<Option<u32>> {
        self.revalidate_close(world);
        let Some((key, _)) = self.closing else { return Ok(None) };
        let npc = key.id.0;
        match write(npc) {
            Ok(true) => {
                self.closing = None;
                if npc_close_after_write_on() {
                    self.retire(world, menu, npc);
                }
                Ok(Some(npc))
            }
            Ok(false) => Ok(None),
            Err(e) => {
                self.closing = None;
                Err(e)
            }
        }
    }

    fn is_current(world: &ClientWorld, key: ActorKey, level: u16) -> bool {
        let town = NpcTown::from_world(world);
        let area_level = town.as_ref().map(|t| t.level).or_else(|| interaction_level(world));
        area_level == Some(level) && confirmed_npc_unit(world, town.as_ref(), area_level, key).is_some()
    }

    fn revalidate_close(&mut self, world: &ClientWorld) {
        self.closing = self.closing.filter(|&(key, level)| Self::is_current(world, key, level));
    }

    /// Retire the menu and its quest offer as soon as the confirmed spawn or town level is lost.
    /// Report the retired binding even if the session has already closed its menu.
    pub fn revalidate(&mut self, world: &mut ClientWorld, menu: &mut NpcMenuSession) -> Option<u32> {
        self.revalidate_close(world);
        if self.initializing.as_ref().is_some_and(|init| !Self::is_current(world, init.key, init.level)) {
            self.initializing = None;
        }
        let (key, level) = self.open?;
        let guid = key.id.0;
        if Self::is_current(world, key, level) {
            return None;
        }
        self.retire(world, menu, guid);
        Some(guid)
    }

    /// S2C 0x62 type 1 ends the active ordinary NPC UI even if its wire GUID cannot resolve.
    /// Retire the local UI's confirmed owner. The packet does not remove a world unit.
    pub fn on_interaction_stop(
        &mut self,
        unit_type: u8,
        world: &mut ClientWorld,
        menu: &mut NpcMenuSession,
        store: &mut d2_gs::merchant::MerchantStock,
    ) -> Option<u32> {
        if unit_type != UNIT_MONSTER {
            return None;
        }
        self.closing = None;
        self.initializing = None;
        let npc = menu.open().map(|m| m.npc).or_else(|| store.npc())
            .or_else(|| self.open.map(|(key, _)| key.id.0))?;
        store.close();
        self.retire(world, menu, npc);
        Some(npc)
    }

    fn retire(&mut self, world: &mut ClientWorld, menu: &mut NpcMenuSession, guid: u32) {
        self.open = None;
        world.quest_texts.on_removed(UNIT_MONSTER, guid);
        menu.on_removed(UNIT_MONSTER, guid);
    }
}

/// `snapshot` with its click (`PointerUnit::interact`) kept only on identified town NPCs of `world`; hover, depth and
/// titles are unchanged. Wrap `world_pointer::PointerSnapshot::build` of the same world state with it.
pub fn gate_pointer(mut snapshot: crate::world_pointer::PointerSnapshot, world: &ClientWorld) -> crate::world_pointer::PointerSnapshot {
    let npcs = TownNpcList { npcs: town_npcs(world) };
    for unit in &mut snapshot.units {
        unit.interact &= npcs.get(unit.key).is_some();
    }
    snapshot
}

/// The game state owner's published list: one `Arc` per change.
#[derive(Default)]
pub struct TownNpcViews {
    cache: Option<Arc<TownNpcList>>,
}

impl TownNpcViews {
    /// The identified town NPCs of `world`; the cached `Arc` while the list is unchanged (a walk or a mode change of
    /// an NPC changes nothing here).
    pub fn publish(&mut self, world: &ClientWorld) -> Arc<TownNpcList> {
        let now = TownNpcList { npcs: town_npcs(world) };
        if let Some(list) = &self.cache
            && **list == now
        {
            return list.clone();
        }
        let list = Arc::new(now);
        self.cache = Some(list.clone());
        list
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic 0xAC, 0x0A, 0x07 and 0x03 events and a two-act town table exercise menu classes
    //! 148 (Akara) and 154 (Charsi) and class 0 without a menu. No catalog is loaded, so titles are `None`.
    use super::*;
    use d2_gs::area_state::{RoomMessage, TownLevels};
    use d2_gs::d2gs::{Position, WorldEvent};
    use d2_gs::monsters::{mode, Life128, MonsterAssign, MonsterClassId, MonsterPacket, ServerUnitId, UnitRef};

    const AKARA: u16 = 148;
    const CHARSI: u16 = 154;

    fn world() -> ClientWorld {
        let levels = b"Name\tId\nAct 1 - Town\t1\nAct 1 - Wilderness 1\t2\nAct 2 - Town\t40\n";
        let actinfo = b"act\ttown\n0\tAct 1 - Town\n1\tAct 2 - Town\n";
        let mut w = ClientWorld::new("Sage");
        w.towns = Some(Arc::new(TownLevels::from_tables(actinfo, levels).unwrap()));
        w
    }

    fn room(id: u8, x: u16, level: u8) -> WorldEvent {
        let [x0, x1] = x.to_le_bytes();
        WorldEvent::Room(RoomMessage::parse(&[id, x0, x1, 7, 0, level]).unwrap())
    }

    fn assign(guid: u32, class: u16, unit_mode: u8) -> WorldEvent {
        WorldEvent::Monster(MonsterPacket::Assign(MonsterAssign {
            id: ServerUnitId(guid),
            class: MonsterClassId(class),
            position: Position { x: 5000, y: 5100 },
            life: Life128(128),
            bits: vec![unit_mode],
        }))
    }

    fn removed(unit_type: u8, guid: u32) -> WorldEvent {
        WorldEvent::Monster(MonsterPacket::Removed { unit: UnitRef { unit_type, id: ServerUnitId(guid) } })
    }

    fn key(guid: u32, spawn: u32) -> ActorKey {
        ActorKey { id: ServerUnitId(guid), spawn }
    }

    fn listed(v: &mut TownNpcViews, w: &ClientWorld) -> Vec<(u32, u32, u16)> {
        v.publish(w).npcs.iter().map(|n| (n.guid, n.key.spawn, n.class)).collect()
    }

    // Synthetic 0x62 frames vary the seventh byte and include nonzero values.
    fn stop_type(unit_type: u8, guid: u32, tail: u8) -> u8 {
        let [a, b, c, d] = guid.to_le_bytes();
        let frame = [0x62, unit_type, a, b, c, d, tail];
        let decode = d2_gs::d2gs::decode_world_typed;
        assert!(decode(&frame[..6]).unwrap().is_none());
        let (event, length) = decode(&frame).unwrap().unwrap();
        assert_eq!(length, 7);
        match event {
            WorldEvent::InteractionStopped { unit_type: found, id } => {
                assert_eq!((found, id), (unit_type, guid));
                found
            }
            other => panic!("expected interaction stop, got {other:?}"),
        }
    }

    fn open_npc_menu(
        world: &mut ClientWorld, binding: &mut TownNpcMenu, menu: &mut NpcMenuSession,
    ) -> crate::world_pointer::NpcPress {
        open_with_rows(world, binding, menu, &[(2, 64)])
    }

    fn open_with_rows(
        world: &mut ClientWorld, binding: &mut TownNpcMenu, menu: &mut NpcMenuSession, rows: &[(u8, u16)],
    ) -> crate::world_pointer::NpcPress {
        use crate::world_pointer::{HeldInteraction, NpcPress};
        let held = HeldInteraction::default();
        let mut press = NpcPress::default();
        let actor = key(7, 1);
        press.send(world, actor, held, std::time::Instant::now(), |command| {
            assert_eq!(command, NpcCommand::Interact { npc: 7 });
            Ok(())
        }).unwrap();
        let mut messages = [(0, 0); 8];
        messages[..rows.len()].copy_from_slice(rows);
        let info = NpcInfo { unit_type: UNIT_MONSTER, guid: 7, count: rows.len() as u8, messages };
        assert!(binding.on_info(&mut press, world, menu, &info, held));
        assert_eq!(binding.flush_init(world, menu, held, |_| Ok(true)).unwrap(), Some(7));
        press
    }

    #[test]
    fn wire_s2c62_retires_confirmed_menu_for_exact_unresolved_and_other_guid() {
        use crate::npc_menu_view::{NpcMenuViews, title_of};
        use crate::presentation::Action;
        use d2_gs::merchant::MerchantStock;
        use d2_gs::npc_menu::talk::TalkRow;

        for (guid, pad) in [(7, 0xf4), (0, 0), (999, 0x87), (8, 0x12)] {
            let mut world = world();
            world.apply(&room(0x07, 10, 1));
            world.apply(&assign(7, AKARA, mode::NEUTRAL));
            world.apply(&assign(8, CHARSI, mode::NEUTRAL));
            let mut binding = TownNpcMenu::default();
            let mut menu = NpcMenuSession::new();
            let mut store = MerchantStock::new();
            let mut views = NpcMenuViews::default();
            menu.enable_talk(true);
            open_npc_menu(&mut world, &mut binding, &mut menu);
            menu.talk(7).unwrap();
            let queued = Action::NpcTalkChoose {
                npc: 7, opened: menu.opens(), talk_changes: menu.talk_changes(), row: TalkRow::Gossip,
            };
            assert!(queued.matches_npc_interaction(&menu));
            assert!(views.publish(&menu, title_of(&world.monsters), Default::default()).is_some());
            assert!(world.quest_texts.offer().is_some());
            assert_eq!(binding.revalidate(&mut world, &mut menu), None, "the current actor is still valid");

            let kind = stop_type(UNIT_MONSTER, guid, pad);
            assert_eq!(binding.on_interaction_stop(kind, &mut world, &mut menu, &mut store), Some(7));
            assert_eq!(binding.on_interaction_stop(kind, &mut world, &mut menu, &mut store), None);
            assert!(binding.open.is_none() && menu.open().is_none() && menu.talk_open().is_none());
            assert!(views.publish(&menu, title_of(&world.monsters), Default::default()).is_none());
            assert!(!queued.matches_npc_interaction(&menu));
            assert!(world.quest_texts.offer().is_none());
            assert_eq!(interact_target(&world, key(7, 1)), Some(7));
            assert_eq!(interact_target(&world, key(8, 1)), Some(8));
        }
    }

    #[test]
    fn wire_s2c62_store_close_preserves_late_trade_order_and_item_authority() {
        use crate::merchant_trade::{TradeDesk, require_store_open, store_open};
        use crate::merchant_view::MerchantViews;
        use d2_gs::merchant::{MerchantStock, StoreMode};
        use d2_gs::merchant_trade::{TradeCommand, TradeResult};

        let mut world = world();
        world.apply(&room(0x07, 10, 1));
        world.apply(&assign(7, CHARSI, mode::NEUTRAL));
        let mut binding = TownNpcMenu::default();
        let mut menu = NpcMenuSession::new();
        let mut store = MerchantStock::new();
        let mut views = MerchantViews::default();
        let mut trade = TradeDesk::new();
        open_npc_menu(&mut world, &mut binding, &mut menu);
        let (npc, row) = menu.choose(7, MenuEntry::TradeRepair).unwrap();
        assert_eq!(row.mode, StoreMode::Trade);
        store.open(npc, row.mode);
        store.set_repair(row.repair);
        let opened = store.opens();
        let command = TradeCommand::RepairAll { npc };
        trade.sent(command, opened, 0);
        assert!(views.publish(&store, &mut world.items).is_some());
        assert!(trade.notice(store_open(&store)).is_some());
        let item_revision = world.items.revision();
        let attributes = world.hud.attributes.clone();

        let kind = stop_type(UNIT_MONSTER, npc, 0xff);
        assert_eq!(binding.on_interaction_stop(kind, &mut world, &mut menu, &mut store), Some(npc));
        assert!(views.publish(&store, &mut world.items).is_none());
        assert!(!store.repair() && require_store_open(&store, opened).is_err());
        assert!(trade.notice(store_open(&store)).is_none());
        let revision = store.revision();
        assert_eq!(binding.on_interaction_stop(kind, &mut world, &mut menu, &mut store), None);
        assert_eq!(store.revision(), revision);

        // A newer store has its own wait. The late result must consume the old entry in send order.
        store.open(npc, StoreMode::Trade);
        trade.sent(command, store.opens(), 1);
        let result = TradeResult { transaction_type: 0, result: 9, unknown: 0, unit_guid: u32::MAX, gold: 999 };
        let (event, n) = d2_gs::d2gs::decode_world_typed(&result.encode()).unwrap().unwrap();
        assert_eq!(n, result.encode().len());
        let WorldEvent::TradeResult(result) = event else { panic!("expected trade result") };
        let done = trade.on_result(&result, store_open(&store));
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].opened, opened);
        assert!(!done[0].current);
        assert_eq!(trade.pending(), Some(command));
        assert!(matches!(trade.notice(store_open(&store)), Some(crate::merchant_trade::TradeNotice::Waiting { .. })));
        assert_eq!(world.items.revision(), item_revision);
        assert_eq!(world.hud.attributes, attributes);
    }

    #[test]
    fn wire_s2c62_keeps_unrelated_panels_and_pending_new_npc_press() {
        use crate::stash_view::StashSession;
        use crate::world_pointer::HeldInteraction;
        use d2_gs::cube_commands::{CubeSession, UNIT_ITEM, UPDATEUI_OPENCUBE};
        use d2_gs::merchant::MerchantStock;

        let mut world = world();
        world.apply(&room(0x07, 10, 1));
        world.apply(&assign(7, AKARA, mode::NEUTRAL));
        world.apply(&assign(8, CHARSI, mode::NEUTRAL));
        let mut binding = TownNpcMenu::default();
        let mut menu = NpcMenuSession::new();
        let mut store = MerchantStock::new();
        let mut press = open_npc_menu(&mut world, &mut binding, &mut menu);
        for other in [0, 2, 3, 4, 5, 6, 0xff] {
            assert_eq!(binding.on_interaction_stop(stop_type(other, 7, 0), &mut world, &mut menu, &mut store), None);
            assert_eq!(menu.open().map(|open| open.npc), Some(7));
        }
        assert_eq!(menu.cancel(), Some(NpcCommand::Cancel { npc: 7 }));
        let free = HeldInteraction::default();
        press.send(&world, key(8, 1), free, std::time::Instant::now(), |_| Ok(())).unwrap();
        let ordinary = stop_type(UNIT_MONSTER, 7, 0);
        assert_eq!(binding.on_interaction_stop(ordinary, &mut world, &mut menu, &mut store), Some(7));
        let info = NpcInfo { unit_type: UNIT_MONSTER, guid: 8, count: 0, messages: [(0, 0); 8] };
        assert!(binding.on_info(&mut press, &mut world, &mut menu, &info, free));
        assert_eq!(binding.flush_init(&mut world, &mut menu, free, |_| Ok(true)).unwrap(), Some(8));
        assert_eq!(binding.on_interaction_stop(ordinary, &mut world, &mut menu, &mut store), Some(8));

        let mut stash = StashSession::default();
        stash.on_trade_ui(16);
        let mut cube = CubeSession::default();
        cube.on_trade_ui(UPDATEUI_OPENCUBE);
        assert_eq!(binding.on_interaction_stop(ordinary, &mut world, &mut menu, &mut store), None);
        cube.on_interaction_stop(ordinary);
        assert!(cube.is_open() && stash.is_open());
        let item = stop_type(UNIT_ITEM, 7, 0x62);
        assert_eq!(binding.on_interaction_stop(item, &mut world, &mut menu, &mut store), None);
        cube.on_interaction_stop(item);
        assert!(!cube.is_open() && stash.is_open());
    }

    /// Town gate, class gate and the exact instance key, through a removal, a GUID reuse with another class, a
    /// missed 0x0A and an act change.
    #[test]
    fn town_npc_identity_follows_removal_reuse_and_act_change() {
        assert!(menu_of(AKARA).is_some() && menu_of(CHARSI).is_some() && menu_of(0).is_none(), "fixture classes");
        let mut w = world();
        let mut v = TownNpcViews::default();
        w.apply(&WorldEvent::ActLoaded { act: 0, area: 1, seed: 1 });
        w.apply(&assign(7, AKARA, mode::NEUTRAL));
        w.apply(&assign(8, 0, mode::NEUTRAL));
        assert_eq!((w.in_town(), interact_target(&w, key(7, 1))), (None, None), "town unknown: nothing");
        assert!(v.publish(&w).npcs.is_empty());

        w.apply(&room(0x07, 10, 1));
        assert_eq!(w.in_town(), Some(true));
        assert_eq!(listed(&mut v, &w), [(7, 1, AKARA)], "class 0 has no menu record");
        let a = v.publish(&w);
        let npc = a.get(key(7, 1)).unwrap();
        let title = w.monsters.get(ServerUnitId(7)).and_then(|unit| unit.class.name.as_deref());
        assert_eq!((npc.guid, npc.class, npc.title.as_deref(), npc.menu), (7, AKARA, title, menu_of(AKARA).unwrap()));
        assert_eq!((interact_target(&w, key(7, 1)), interact_target(&w, key(8, 1)), interact_target(&w, key(7, 2))), (Some(7), None, None));

        // A walk or a mode change of the NPC: same list, same Arc (the change key holds).
        w.apply(&WorldEvent::Monster(MonsterPacket::Stop { id: ServerUnitId(7), position: Position { x: 5001, y: 5100 }, life: Life128(128) }));
        assert!(Arc::ptr_eq(&a, &v.publish(&w)));

        // Out of town (mixed room set, then wilderness only): nothing, and the old key is refused.
        w.apply(&room(0x07, 12, 2));
        assert_eq!((w.in_town(), interact_target(&w, key(7, 1))), (None, None));
        w.apply(&room(0x08, 10, 1));
        assert_eq!((w.in_town(), v.publish(&w).npcs.len()), (Some(false), 0));
        w.apply(&room(0x08, 12, 2));
        w.apply(&room(0x07, 10, 1));

        // Removal: another unit type with the same id changes nothing; the monster's 0x0A drops it.
        w.apply(&removed(2, 7));
        assert_eq!(interact_target(&w, key(7, 1)), Some(7));
        w.apply(&removed(1, 7));
        assert_eq!((interact_target(&w, key(7, 1)), v.publish(&w).npcs.len()), (None, 0), "removed");

        // GUID reuse with another class: a new spawn; the old key resolves to nothing, the new key to Charsi.
        w.apply(&assign(7, CHARSI, mode::NEUTRAL));
        assert_eq!(listed(&mut v, &w), [(7, 2, CHARSI)]);
        assert_eq!((interact_target(&w, key(7, 1)), interact_target(&w, key(7, 2))), (None, Some(7)));
        // Reuse without a 0x0A (missed removal) of a class without a menu: spawn 3, nothing identified.
        w.apply(&assign(7, 0, mode::NEUTRAL));
        assert_eq!((interact_target(&w, key(7, 2)), interact_target(&w, key(7, 3)), v.publish(&w).npcs.len()), (None, None, 0));
        w.apply(&assign(7, AKARA, mode::DEATH));
        assert_eq!(interact_target(&w, key(7, 4)), None, "not alive");
        w.apply(&assign(7, AKARA, mode::NEUTRAL));
        assert_eq!(interact_target(&w, key(7, 5)), Some(7));

        // Act change: every unit drops, the town is unknown until the new rooms; the same GUID is a new key.
        w.apply(&WorldEvent::ActLoaded { act: 1, area: 40, seed: 2 });
        assert_eq!((w.in_town(), interact_target(&w, key(7, 5)), v.publish(&w).npcs.len()), (None, None, 0));
        w.apply(&room(0x07, 3, 40));
        w.apply(&assign(7, CHARSI, mode::NEUTRAL));
        assert_eq!(listed(&mut v, &w), [(7, 6, CHARSI)], "act II town, same GUID, new spawn");
        assert_eq!((interact_target(&w, key(7, 5)), interact_target(&w, key(7, 6))), (None, Some(7)));

        // A new game is a new world: nothing carries over.
        assert_eq!(interact_target(&world(), key(7, 6)), None);
    }

    #[test]
    fn mixed_rooms_publish_only_current_menu_actors_in_the_players_town() {
        const FALLEN: u16 = 19;
        const TOWN_ROGUE: u16 = 152;
        let mut w = world();
        let mut views = TownNpcViews::default();
        let at = |tile_y: u16| Position { x: 868 * 5 + 2, y: tile_y * 5 + 2 };
        let spawn = |guid, class, position| {
            let WorldEvent::Monster(MonsterPacket::Assign(mut unit)) = assign(guid, class, mode::NEUTRAL) else {
                unreachable!()
            };
            unit.position = position;
            WorldEvent::Monster(MonsterPacket::Assign(unit))
        };
        let room = |level, tile_y| WorldEvent::Room(RoomMessage { added: true, tile_x: 864, tile_y, level });
        w.apply(&WorldEvent::ActLoaded { act: 0, area: 1, seed: 1 });
        w.apply(&room(2, 888));
        w.apply(&room(1, 896));
        w.apply(&spawn(7, AKARA, at(898)));
        w.apply(&spawn(8, FALLEN, at(898)));
        w.apply(&spawn(9, TOWN_ROGUE, at(898)));
        w.apply(&spawn(10, CHARSI, at(890)));
        assert!(views.publish(&w).npcs.is_empty(), "local position still unknown");

        w.position = Some(at(897));
        assert_eq!((w.in_town_set(), w.town_level()), (None, None), "mixed legacy room set");
        assert_eq!(w.in_town(), Some(true), "the room under the hero decides a mixed set (drharro)");
        assert!(crate::casts::hero_in_town(&w));
        assert_eq!(interaction_town_level(&w), Some(1));
        let published = views.publish(&w);
        assert_eq!(published.npcs.iter().map(|npc| npc.key).collect::<Vec<_>>(), [key(7, 1)]);
        assert_eq!(published.get(key(7, 1)).map(|npc| npc.class), Some(AKARA));
        assert_eq!(interact_target(&w, key(7, 1)), Some(7));
        assert_eq!(interact_target(&w, key(8, 1)), None, "hostile in the town room");
        assert_eq!(interact_target(&w, key(9, 1)), None, "town NPC without a menu");
        assert_eq!(interact_target(&w, key(10, 1)), None, "menu class outside town");
        assert!(Arc::ptr_eq(&published, &views.publish(&w)));

        let town_levels = w.towns.take();
        assert!(views.publish(&w).npcs.is_empty(), "town table absent");
        w.towns = town_levels;
        w.position = Some(at(890));
        assert_eq!(interaction_town_level(&w), None, "player moved into a wilderness room");
        assert!(views.publish(&w).npcs.is_empty());
        w.position = Some(at(897));
        w.apply(&removed(1, 7));
        w.apply(&spawn(7, FALLEN, at(898)));
        assert!(views.publish(&w).npcs.is_empty(), "reused GUID now belongs to a hostile");
        assert_eq!(interact_target(&w, key(7, 1)), None, "stale NPC generation");
        assert_eq!(interact_target(&w, key(7, 2)), None, "current hostile generation");

        w.apply(&spawn(7, AKARA, at(898)));
        assert!(views.publish(&w).get(key(7, 1)).is_none());
        assert!(views.publish(&w).get(key(7, 3)).is_some());
        w.apply(&WorldEvent::UnloadComplete);
        assert!(views.publish(&w).npcs.is_empty(), "room and position retired");
    }

    /// The click's GUID gets the menu of the identified class from the server's 0x27 (`NpcMenuSession::on_npc_info`
    /// with `npc_menu_view::class_of` on the same registry), also after a GUID reuse; the pointer gate keeps the click
    /// only on identified town NPCs. Uses a synthetic 0x27.
    #[test]
    fn the_clicked_npc_opens_its_own_menu_and_the_pointer_click_is_gated() {
        use crate::npc_menu_view::class_of;
        use crate::world_pointer::{PointerSnapshot, PointerUnit};
        use d2_gs::npc_menu::{NpcCommand, NpcInfo, NpcMenuSession, UNIT_MONSTER};
        let info = |guid: u32| NpcInfo { unit_type: UNIT_MONSTER, guid, count: 0, messages: [(0, 0); 8] };
        let mut w = world();
        w.apply(&WorldEvent::ActLoaded { act: 0, area: 1, seed: 1 });
        w.apply(&room(0x07, 10, 1));
        w.apply(&assign(7, AKARA, mode::NEUTRAL));
        w.apply(&assign(8, 0, mode::NEUTRAL));
        let mut s = NpcMenuSession::new();

        let npc = town_npc(&w, key(7, 1)).unwrap();
        let guid = interact_target(&w, npc.key).unwrap();
        assert_eq!(s.interact(guid), NpcCommand::Interact { npc: 7 });
        assert_eq!(s.on_npc_info(&info(guid), class_of(&w.monsters)), Ok(NpcCommand::Init { npc: 7 }));
        assert_eq!(s.open().map(|m| (m.npc, m.class, m.entries)), Some((7, AKARA, npc.menu)), "Akara's own menu");
        assert_eq!(s.cancel(), Some(NpcCommand::Cancel { npc: 7 }));

        w.apply(&removed(UNIT_MONSTER, 7));
        w.apply(&assign(7, CHARSI, mode::NEUTRAL));
        assert_eq!(interact_target(&w, key(7, 1)), None, "the old hover key sends nothing");
        let npc = town_npc(&w, key(7, 2)).unwrap();
        s.interact(interact_target(&w, npc.key).unwrap());
        s.on_npc_info(&info(7), class_of(&w.monsters)).unwrap();
        assert_eq!(s.open().map(|m| (m.class, m.entries)), Some((CHARSI, npc.menu)), "the reused GUID opens Charsi's menu");

        let unit = |guid: u32, spawn: u32| PointerUnit { key: key(guid, spawn), depth: 0., hoverable: true,  corpse: false, allied_pet: false, owned_pet_assignment: None, pet: false, interact: true, title: None };
        let snap = PointerSnapshot { player: None, units: vec![unit(7, 1), unit(7, 2), unit(8, 1)], objects: Vec::new(), ..Default::default() };
        let snap = gate_pointer(snap, &w);
        assert_eq!(snap.units.iter().map(|u| (u.key.spawn, u.interact, u.hoverable)).collect::<Vec<_>>(), [(1, false, true), (2, true, true), (1, false, true)]);
        w.apply(&room(0x07, 12, 2));
        let snap = gate_pointer(snap, &w);
        assert!(snap.units.iter().all(|u| !u.interact && u.hoverable), "town unknown: no click, hover stays");
    }

    fn open_warriv_act_two() -> (ClientWorld, TownNpcMenu, NpcMenuSession) {
        let mut w = world();
        w.apply(&WorldEvent::ActLoaded { act: 1, area: 40, seed: 2 });
        w.apply(&room(0x07, 3, 40));
        w.apply(&assign(7, 175, mode::NEUTRAL));
        let mut binding = TownNpcMenu::default();
        let mut menu = NpcMenuSession::new();
        open_with_rows(&mut w, &mut binding, &mut menu, &[]);
        (w, binding, menu)
    }

    #[test]
    fn go_west_uses_the_confirmed_open_and_commits_one_deferred_close() {
        use crate::presentation::{Action, npc_menu::NpcMenuPresenter};
        use crate::wire::npc_rows::{NpcAfterClose, NpcRows, travel_level};

        let (mut w, mut binding, mut menu) = open_warriv_act_two();
        let source = crate::npc_menu_view::build(&menu, |_| None, Default::default()).unwrap();
        let view = NpcRows::default().publish(Some(Arc::new(source)), None, None, false, None).unwrap();
        let row = view.rows.iter().find(|r| r.entry == MenuEntry::GoWest && r.available).unwrap();
        assert!(!view.rows.iter().any(|r| r.entry == MenuEntry::GoEast));
        let mut presenter = NpcMenuPresenter::default();
        presenter.follow(Some(&view));
        presenter.choose(row.entry, Some(&view));
        presenter.choose(row.entry, Some(&view));
        let requests = presenter.take_requests();
        let [choice @ Action::NpcMenuChoose { npc, entry, .. }] = requests[..] else {
            panic!("expected exactly one travel choice, got {requests:?}");
        };
        assert!(choice.matches_npc_interaction(&menu));
        assert_eq!(binding.confirmed_key(&w, &menu), Some(key(npc, 1)));
        let level = travel_level(view.class, entry).unwrap();
        assert_eq!(level, 1);
        assert!(binding.begin_close(&mut w, &mut menu, npc));
        assert_eq!(binding.flush_close_commit(&mut w, &mut menu, |_| Ok(false)).unwrap(), None);
        assert!(binding.close_pending());
        assert_eq!(w.current_level(), Some(40));

        // The binding supplies the NPC to the follow-up only on a successful close write.
        let closed = binding.flush_close_commit(&mut w, &mut menu, |id| {
            assert_eq!(NpcCommand::Cancel { npc: id }.encode(), [0x30, 1, 0, 0, 0, 7, 0, 0, 0]);
            Ok(true)
        }).unwrap().unwrap();
        assert_eq!(closed, npc);
        assert_eq!(NpcAfterClose::travel(closed, level).message().encode(),
            [0x38, 0, 0, 0, 0, 7, 0, 0, 0, 1, 0, 0, 0]);
        assert!(!choice.matches_npc_interaction(&menu));
        assert_eq!(binding.flush_close_commit(&mut w, &mut menu, |_| panic!("duplicate close")).unwrap(), None);
        assert_eq!(w.current_level(), Some(40), "travel intent cannot confirm arrival");
        w.apply(&WorldEvent::ActLoaded { act: 0, area: 1, seed: 3 });
        assert_eq!(w.current_level(), None);
        w.apply(&room(0x07, 10, 1));
        assert_eq!(w.town_level(), Some(1));
    }

    #[test]
    fn go_west_deferred_close_rejects_a_reused_warriv_guid() {
        let (mut w, mut binding, mut menu) = open_warriv_act_two();
        assert!(!binding.begin_close(&mut w, &mut menu, 8));
        assert!(!binding.close_pending());
        assert!(binding.begin_close(&mut w, &mut menu, 7));
        assert_eq!(binding.flush_close_commit(&mut w, &mut menu, |_| Ok(false)).unwrap(), None);
        w.apply(&removed(UNIT_MONSTER, 7));
        w.apply(&assign(7, 175, mode::NEUTRAL));
        assert_eq!(interact_target(&w, key(7, 2)), Some(7));
        assert_eq!(binding.confirmed_key(&w, &menu), None);
        let result = binding.flush_close_commit(&mut w, &mut menu, |_| panic!("stale close"));
        assert_eq!(result.unwrap(), None);
        assert!(!binding.close_pending());
        binding.revalidate(&mut w, &mut menu);
        assert!(menu.open().is_none());
        assert_eq!(w.current_level(), Some(40));
    }

    #[test]
    fn c2s_30_commits_npc_close_only_after_write_succeeds() {
        let mut w = world();
        w.apply(&room(0x07, 10, 1));
        w.apply(&assign(7, AKARA, mode::NEUTRAL));
        let mut binding = TownNpcMenu::default();
        let mut menu = NpcMenuSession::new();
        open_npc_menu(&mut w, &mut binding, &mut menu);
        assert!(binding.confirmed_key(&w, &menu).is_some());
        assert!(menu.open().is_some());
        assert!(w.quest_texts.offer().is_some());

        // 1. begin_close queues 0x30 WITHOUT retiring local state yet.
        assert!(binding.begin_close(&mut w, &mut menu, 7));
        assert!(binding.close_pending());
        assert!(binding.confirmed_key(&w, &menu).is_some(), "open binding must survive before 0x30 write");
        assert!(menu.open().is_some(), "menu must stay open before 0x30 write");
        assert!(w.quest_texts.offer().is_some(), "quest offer must stay live before 0x30 write");

        // 2. Ok(false) (would-block): keeps closing pending and local state intact.
        assert_eq!(binding.flush_close_commit(&mut w, &mut menu, |_| Ok(false)).unwrap(), None);
        assert!(binding.close_pending());
        assert!(binding.confirmed_key(&w, &menu).is_some());
        assert!(menu.open().is_some());

        // 3. Err (socket error): preserves open menu/binding and clears closing so caller can recover/retry.
        let err = binding
            .flush_close_commit(&mut w, &mut menu, |_| Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "boom")))
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::BrokenPipe);
        assert!(!binding.close_pending());
        assert!(binding.confirmed_key(&w, &menu).is_some(), "failed 0x30 must not desync local menu");
        assert!(menu.open().is_some());

        // 4. Retry begin_close + Ok(true): NOW commits local retirement.
        assert!(binding.begin_close(&mut w, &mut menu, 7));
        assert_eq!(binding.flush_close_commit(&mut w, &mut menu, |id| { assert_eq!(id, 7); Ok(true) }).unwrap(), Some(7));
        assert!(!binding.close_pending());
        assert!(binding.confirmed_key(&w, &menu).is_none());
        assert!(menu.open().is_none());
        assert!(w.quest_texts.offer().is_none());
    }

    #[test]
    fn non_town_quest_npcs_are_selectable_and_interactable_while_hostiles_are_refused() {
        use crate::world_pointer::{HeldInteraction, NpcPress, PointerSnapshot, PointerUnit};

        const TYRAEL_WORLDSTONE: u16 = 521; // tyrael3 (Worldstone Chamber, level 132)
        const TYRAEL_TAL_RASHA: u16 = 251;  // tyrael1 (Tal Rasha's Chamber, level 73)
        const IZUAL_SPIRIT: u16 = 406;      // izualghost (Plains of Despair, level 105)
        const CAIN_TRISTRAM: u16 = 146;     // cain1 (Tristram, level 38)
        const HADRIEL: u16 = 408;           // malachai (River of Flame, level 107)
        const ANYA_FROZEN: u16 = 527;       // drehyaiced (Frozen River, level 114)
        const BAAL: u16 = 544;              // hostile boss
        const FALLEN: u16 = 19;             // hostile monster
        const JAMELLA: u16 = 405;           // town-only vendor

        for (act, level, npc_class, hostile_class) in [
            (4u8, 132u8, TYRAEL_WORLDSTONE, BAAL),
            (1, 73, TYRAEL_TAL_RASHA, FALLEN),
            (3, 105, IZUAL_SPIRIT, FALLEN),
            (0, 38, CAIN_TRISTRAM, FALLEN),
            (3, 107, HADRIEL, FALLEN),
            (4, 114, ANYA_FROZEN, FALLEN),
        ] {
            let mut w = world();
            let mut views = TownNpcViews::default();
            w.apply(&WorldEvent::ActLoaded { act, area: u16::from(level), seed: 100 });
            w.apply(&assign(7, npc_class, mode::NEUTRAL));
            w.apply(&assign(8, hostile_class, mode::NEUTRAL));
            w.apply(&assign(9, JAMELLA, mode::NEUTRAL));

            // Before any room is revealed, nothing is interactable.
            assert_eq!(interaction_level(&w), None);
            assert!(views.publish(&w).npcs.is_empty());
            assert_eq!(interact_target(&w, key(7, 1)), None);

            // Reveal the non-town level room.
            w.apply(&room(0x07, 10, level));
            assert_eq!(interaction_town_level(&w), None, "non-town level {level} is not a town");
            assert_eq!(interaction_level(&w), Some(u16::from(level)));

            // Only the quest NPC is published and interactable; hostile monster and town-only vendor are refused.
            assert_eq!(listed(&mut views, &w), [(7, 1, npc_class)], "level {level} class {npc_class}");
            assert_eq!(interact_target(&w, key(7, 1)), Some(7));
            assert_eq!(interact_target(&w, key(8, 1)), None, "hostile class {hostile_class} must never be interactable");
            assert_eq!(interact_target(&w, key(9, 1)), None, "town-only vendor outside town must stay refused");

            // Pointer gating keeps interact on the quest NPC and strips it from the hostile monster.
            let unit = |guid: u32, spawn: u32| PointerUnit {
                key: key(guid, spawn), depth: 0., hoverable: true, corpse: false,
                allied_pet: false, owned_pet_assignment: None, pet: false, interact: true, title: None,
            };
            let snap = gate_pointer(
                PointerSnapshot { player: None, units: vec![unit(7, 1), unit(8, 1)], objects: Vec::new(), ..Default::default() },
                &w,
            );
            assert_eq!(snap.units.iter().map(|u| (u.key.id.0, u.interact)).collect::<Vec<_>>(), [(7, true), (8, false)]);

            // Full 0x13 -> 0x27 -> 0x2F -> 0x30 (NPC_DEACTIVATE) handshake succeeds outside town.
            let held = HeldInteraction::default();
            let mut press = NpcPress::default();
            let mut binding = TownNpcMenu::default();
            let mut menu = NpcMenuSession::new();
            let mut sent_interact = false;
            press.send(&w, key(7, 1), held, std::time::Instant::now(), |command| {
                assert_eq!(command, NpcCommand::Interact { npc: 7 });
                sent_interact = true;
                Ok(())
            }).unwrap();
            assert!(sent_interact, "0x13 must be written for quest NPC class {npc_class} in level {level}");

            let mut messages = [(0, 0); 8];
            messages[0] = (0, 0x4ECF);
            let info = NpcInfo { unit_type: UNIT_MONSTER, guid: 7, count: 1, messages };
            assert!(binding.on_info(&mut press, &mut w, &menu, &info, held));
            assert_eq!(binding.flush_init(&mut w, &mut menu, held, |_| Ok(true)).unwrap(), Some(7));
            assert_eq!(binding.confirmed_key(&w, &menu), Some(key(7, 1)));
            assert_eq!(binding.revalidate(&mut w, &mut menu), None);

            // Clean deactivation writes C2S 0x30 and retires the open menu.
            assert!(binding.begin_close(&mut w, &mut menu, 7));
            assert_eq!(
                binding.flush_close_commit(&mut w, &mut menu, |id| {
                    assert_eq!(NpcCommand::Cancel { npc: id }.encode(), [0x30, 1, 0, 0, 0, 7, 0, 0, 0]);
                    Ok(true)
                }).unwrap(),
                Some(7)
            );
            assert!(binding.confirmed_key(&w, &menu).is_none());
            assert!(menu.open().is_none());

            // Removing the quest NPC or reusing its GUID with a hostile invalidates interaction.
            w.apply(&removed(UNIT_MONSTER, 7));
            assert_eq!(interact_target(&w, key(7, 1)), None);
            w.apply(&assign(7, hostile_class, mode::NEUTRAL));
            assert_eq!(interact_target(&w, key(7, 2)), None);
        }
    }
}
