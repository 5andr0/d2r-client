//! Negotiated TCP/IP snapshots and live successes. Session supplies the checked opcode and the complete frame.
//! The classic catalogue and its raw replay path never decode these messages.

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use d2_gs::d2gs::{Position, WorldEvent};
use d2_gs::d2r::{
    ALL_CAPABILITIES, CAP_MONSTER_STATUS, CAP_TERROR_ZONES, CAP_WARLOCK, Event, MONSTER_STATUS,
    REQUIRED_CAPABILITIES, TerrorZone, WarlockState,
};
use d2_gs::hirelings::PetPacket;
use d2_gs::monsters::{MonsterPacket, ServerUnitId};
use d2_gs::movement::ServerMotion;
use d2_gs::party_roster::RosterPacket;

use super::{Wire, npc_services};
use crate::monsters::MonsterRegistry;

// Session tags these opcodes as Other after negotiating the corresponding feature.
pub(super) const TERROR_ZONE: u8 = 0xE0;
pub(super) const WARLOCK_STATE: u8 = 0xE1;
pub(super) const WARLOCK_SUCCESS: u8 = 0xE2;

pub(super) fn event_capability(op: u8) -> Option<u32> {
    match op {
        TERROR_ZONE => Some(CAP_TERROR_ZONES),
        WARLOCK_STATE | WARLOCK_SUCCESS => Some(CAP_WARLOCK),
        MONSTER_STATUS => Some(CAP_MONSTER_STATUS),
        _ => None,
    }
}

/// The server's full status for this observer, independent of any particular attack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonsterStatus {
    /// Zero is a reported level, distinct from an absent status.
    pub level: u8,
    /// Bits 0..=5 are physical, magic, fire, lightning, cold and poison.
    pub immunities: u8,
    /// Compare with the drawn monster's spawn before using a snapshot.
    pub spawn: u32,
}

// Latest-wins snapshots may skip several 64-frame Play batches.
const SUCCESS_HISTORY: usize = 256;
const RECENT_REMOVALS: usize = 256;

/// One authoritative live success, captured before later frames can change its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WarlockSuccess {
    pub owner_id: u32,
    pub skill_id: u16,
    /// Strictly increasing across all owners in this game. Gaps are valid.
    pub serial: u32,
    /// The original monster GUID, or u32::MAX when the server has no target.
    pub target_id: u32,
    /// Last confirmed subtiles of that monster, never a replacement minion or caster.
    pub target_position: Option<Position>,
    /// Spawn generation paired with target_id for the exact original drawable instance.
    pub target_spawn: Option<u32>,
    pub received: Instant,
}

#[derive(Default)]
pub(super) struct WarlockFeed {
    last_serial: u32,
    live: Option<WarlockSuccess>,
    removed: VecDeque<(ServerUnitId, u32, Position)>,
}

impl WarlockFeed {
    // A removal can arrive ahead of its confirmation. Save the last confirmed point
    // while ClientWorld still has it, keyed by monster GUID, independent of pet ownership.
    pub(super) fn remember_removed(&mut self, monsters: &MonsterRegistry, id: ServerUnitId) {
        if let Some(unit) = monsters.get(id) {
            if self.removed.len() == RECENT_REMOVALS {
                self.removed.pop_front();
            }
            self.removed.push_back((id, unit.spawn, unit.position));
        }
    }

    fn accepts(&self, skill_id: u16, serial: u32) -> bool {
        matches!(skill_id, 379 | 381 | 382) && serial > self.last_serial
    }

    fn target(&self, monsters: &MonsterRegistry, target_id: u32) -> Option<(u32, Position)> {
        if target_id == u32::MAX {
            return None;
        }
        let id = ServerUnitId(target_id);
        monsters.get(id).map(|u| (u.spawn, u.position)).or_else(|| {
            self.removed
                .iter()
                .rev()
                .find(|(old, _, _)| *old == id)
                .map(|(_, spawn, p)| (*spawn, *p))
        })
    }
}

/// Server-owned presentation data for one join. Ordinary pet and monster events still own units.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeView {
    /// Last full announcement, including disabled or empty rotations and the server's UTC expiry.
    pub terror_zone: Option<TerrorZone>,
    /// Latest nonempty minion profile for each owner.
    pub warlock_state: BTreeMap<u32, WarlockState>,
    /// Recent successes in session order. Consume only serials newer than the last seen.
    pub warlock_successes: VecDeque<WarlockSuccess>,
    /// Current assigned monsters by server GUID, scoped to this observer.
    pub monster_status: BTreeMap<u32, MonsterStatus>,
}

pub(super) fn caps() -> u32 {
    // The ruleset returns zero in classic mode and before a successful game profile.
    checked_caps(crate::ruleset::negotiated_caps())
}

fn checked_caps(bits: u32) -> u32 {
    if bits & REQUIRED_CAPABILITIES == REQUIRED_CAPABILITIES && bits & !ALL_CAPABILITIES == 0 {
        bits
    } else {
        0
    }
}

fn active_levels(zone: &TerrorZone) -> Vec<(u32, i32)> {
    if !zone.enabled {
        return Vec::new();
    }
    zone.levels
        .iter()
        .map(|level| (u32::from(level.level_id), i32::from(level.terror_level)))
        .collect()
}

pub(super) fn show_zone(zone: Option<&TerrorZone>) {
    if let Some(zone) = zone {
        crate::server_caps::replace_terror_zones(&active_levels(zone), zone.expires_at);
    } else {
        crate::server_caps::reset_terror_zones();
    }
}

impl NativeView {
    pub(super) fn remove_unit(&mut self, unit_type: u8, id: u32) -> bool {
        // 0x0A can mean either the owner or the pet left view. Only monster
        // status is spawn-scoped. The roster need not repeat on room re-entry.
        unit_type == npc_services::UNIT_MONSTER && self.monster_status.remove(&id).is_some()
    }

    // Loss of pet ownership alone does not remove a visible monster.
    fn remove_minion(&mut self, id: u32) -> bool {
        let mut changed = false;
        self.warlock_state.retain(|_, state| {
            let before = state.minions.len();
            state.minions.retain(|m| m.unit_id != id);
            changed |= before != state.minions.len();
            !state.minions.is_empty()
        });
        changed
    }

    fn replace_owner(&mut self, state: WarlockState) -> bool {
        let owner = state.owner_id;
        if state.minions.is_empty() {
            return self.warlock_state.remove(&owner).is_some();
        }
        if self.warlock_state.get(&owner) == Some(&state) {
            return false;
        }
        self.warlock_state.insert(owner, state);
        true
    }
}

impl Wire {
    /// Play consumes each accepted success once, immediately after the corresponding step.
    /// Snapshot publication and owner-list refreshes never enqueue live callbacks.
    pub fn take_warlock_success(&mut self) -> Option<WarlockSuccess> {
        self.warlock.live.take()
    }

    pub(super) fn reset_monster_status(&mut self, unloaded: bool) -> bool {
        // ClientWorld keeps the previous registry until the next act arrives.
        self.monster_status_unloaded = unloaded;
        let changed = !self.native.monster_status.is_empty();
        self.native.monster_status.clear();
        changed
    }

    fn clear_warlock_events(&mut self) -> bool {
        // Only a new session can restart the serial.
        self.warlock.live = None;
        self.warlock.removed.clear();
        let changed = !self.native.warlock_successes.is_empty();
        self.native.warlock_successes.clear();
        changed
    }

    pub(super) fn retain_native(&mut self, caps: u32, show: impl FnOnce(Option<&TerrorZone>)) {
        let mut changed = false;
        if caps & CAP_TERROR_ZONES == 0 && self.native.terror_zone.take().is_some() {
            show(None);
            changed = true;
        }
        if caps & CAP_MONSTER_STATUS == 0 && !self.native.monster_status.is_empty() {
            self.native.monster_status.clear();
            changed = true;
        }
        if caps & CAP_WARLOCK == 0 {
            changed |= self.clear_warlock_events() || !self.native.warlock_state.is_empty();
            self.native.warlock_state.clear();
        }
        if changed {
            self.bump();
        }
    }

    pub(super) fn observe_native(
        &mut self,
        event: &WorldEvent,
        raw: &[u8],
        caps: u32,
        monsters: &MonsterRegistry,
        mut show: impl FnMut(Option<&TerrorZone>),
    ) {
        self.warlock.live = None;
        self.native_terminated |= matches!(event, WorldEvent::Motion(ServerMotion::Terminated));
        if self.native_terminated || self.units.session_end.is_some() {
            self.retain_native(0, show);
            return;
        }
        self.retain_native(caps, &mut show);
        let changed = match event {
            WorldEvent::UnloadComplete | WorldEvent::ActLoaded { .. } => {
                let changed =
                    self.reset_monster_status(matches!(event, WorldEvent::UnloadComplete));
                self.clear_warlock_events() || changed
            }
            // Even a second assignment without an intervening removal is a fresh spawn.
            WorldEvent::Monster(MonsterPacket::Assign(assign)) => {
                self.native.monster_status.remove(&assign.id.0).is_some()
            }
            WorldEvent::Roster(RosterPacket::Left { player }) => {
                self.native.warlock_state.remove(player).is_some()
            }
            // Live removals also reach on_message through RAW_OPCODES. Typed replay may lack the frame.
            WorldEvent::Monster(MonsterPacket::Removed { unit }) if raw.is_empty() => {
                self.native.remove_unit(unit.unit_type, unit.id.0)
            }
            WorldEvent::Pet(PetPacket::Update {
                added: false, pet, ..
            }) => self.native.remove_minion(*pet),
            // The extension rides Other only on the negotiated session. Require the event, frame
            // and capability to agree before passing the whole packet to the protocol decoder.
            WorldEvent::Other(op) => {
                let Some(required) = event_capability(*op) else {
                    return;
                };
                if caps & required == 0 || raw.first() != Some(op) {
                    self.refused += 1;
                    return;
                }
                match Event::decode(raw) {
                    Ok(Event::TerrorZone(zone)) if *op == TERROR_ZONE => {
                        if self.native.terror_zone.as_ref() == Some(&zone) {
                            return;
                        }
                        show(Some(&zone));
                        self.native.terror_zone = Some(zone);
                        true
                    }
                    Ok(Event::MonsterStatus {
                        unit_id,
                        level,
                        immunities,
                    }) if *op == MONSTER_STATUS => {
                        if self.monster_status_unloaded {
                            return;
                        }
                        let Some(unit) = monsters.get(ServerUnitId(unit_id)) else {
                            // Never queue an unseen unit's status for a future use of the GUID.
                            return;
                        };
                        let status = MonsterStatus {
                            level,
                            immunities,
                            spawn: unit.spawn,
                        };
                        self.native.monster_status.insert(unit_id, status) != Some(status)
                    }
                    Ok(Event::WarlockState(state)) if *op == WARLOCK_STATE => {
                        self.native.replace_owner(state)
                    }
                    Ok(Event::WarlockSkillSuccess {
                        owner_id,
                        skill_id,
                        serial,
                        target_id,
                    }) if *op == WARLOCK_SUCCESS => {
                        if !self.warlock.accepts(skill_id, serial) {
                            return;
                        }
                        let (target_spawn, target_position) =
                            self.warlock.target(monsters, target_id).unzip();
                        let success = WarlockSuccess {
                            owner_id,
                            skill_id,
                            serial,
                            target_id,
                            target_position,
                            target_spawn,
                            received: Instant::now(),
                        };
                        self.warlock.last_serial = serial;
                        self.warlock.live = Some(success);
                        if self.native.warlock_successes.len() == SUCCESS_HISTORY {
                            self.native.warlock_successes.pop_front();
                        }
                        self.native.warlock_successes.push_back(success);
                        true
                    }
                    _ => {
                        self.refused += 1;
                        return;
                    }
                }
            }
            _ => false,
        };
        if changed {
            self.bump();
        }
    }
}

#[cfg(test)]
mod observer_tests;
#[cfg(test)]
mod warlock_accept_tests;

#[cfg(all(test, feature = "world"))]
mod native_tzcheck;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::wire::Facts;
    use crate::world::ClientWorld;
    use d2_gs::d2gs_messages::{ServerMessage, s2c};
    use d2_gs::d2r::{TerrorLevel, WarlockMinion};

    const ZONES: u32 = REQUIRED_CAPABILITIES | CAP_TERROR_ZONES;
    const WARLOCK: u32 = REQUIRED_CAPABILITIES | CAP_WARLOCK;
    const BOTH: u32 = ZONES | WARLOCK;

    fn zone(enabled: bool, levels: &[(u16, u8)]) -> Event {
        Event::TerrorZone(TerrorZone {
            enabled,
            zone_id: 7,
            expires_at: 4_500_000_000,
            levels: levels
                .iter()
                .map(|&(level_id, terror_level)| TerrorLevel {
                    level_id,
                    terror_level,
                })
                .collect(),
        })
    }

    fn owner(owner_id: u32, ids: &[u32]) -> Event {
        Event::WarlockState(WarlockState {
            owner_id,
            minions: ids
                .iter()
                .map(|&unit_id| WarlockMinion {
                    unit_id,
                    class_id: 8,
                    skill_id: 400,
                    skill_level: 3,
                    bound: true,
                })
                .collect(),
        })
    }

    fn success(owner_id: u32, skill_id: u16, serial: u32, target_id: u32) -> Event {
        Event::WarlockSkillSuccess {
            owner_id,
            skill_id,
            serial,
            target_id,
        }
    }

    fn feed(wire: &mut Wire, caps: u32, packet: Event) -> Vec<Option<Vec<(u32, i32)>>> {
        let raw = packet.encode().unwrap();
        let mut updates = Vec::new();
        wire.observe_native(
            &WorldEvent::Other(raw[0]),
            &raw,
            checked_caps(caps),
            &MonsterRegistry::new(None),
            |zone| {
                updates.push(zone.map(active_levels));
            },
        );
        updates
    }

    #[test]
    fn classic_session_ignores_extensions_and_keeps_the_cached_view() {
        let mut wire = Wire::keeping_routes();
        let original = wire.publish();
        let mut world = ClientWorld::new("Sage");
        for packet in [
            zone(true, &[(2, 82)]),
            owner(9, &[3]),
            success(9, 379, 1, 3),
            Event::MonsterStatus {
                unit_id: 3,
                level: 88,
                immunities: 1,
            },
        ] {
            let raw = packet.encode().unwrap();
            assert!(
                wire.session_step(&mut world, &WorldEvent::Other(raw[0]), &raw, 1)
                    .is_none()
            );
        }
        assert!(Arc::ptr_eq(&original, &wire.publish()));
        assert!(wire.routed.is_empty());
        assert_eq!(wire.refused, 0);
    }

    #[test]
    fn requires_a_valid_profile_and_the_individual_capability() {
        for caps in [
            0,
            CAP_TERROR_ZONES | CAP_WARLOCK,
            u32::MAX,
            REQUIRED_CAPABILITIES,
            ZONES,
            WARLOCK,
            BOTH,
        ] {
            let mut wire = Wire::new();
            feed(&mut wire, caps, zone(true, &[(2, 82)]));
            feed(&mut wire, caps, owner(9, &[3]));
            feed(&mut wire, caps, success(9, 381, 1, 3));
            let view = wire.publish_current();
            assert_eq!(
                view.native.terror_zone.is_some(),
                matches!(caps, ZONES | BOTH)
            );
            assert_eq!(
                wire.take_warlock_success().is_some(),
                matches!(caps, WARLOCK | BOTH)
            );
            assert_eq!(
                !view.native.warlock_successes.is_empty(),
                matches!(caps, WARLOCK | BOTH)
            );
            assert_eq!(
                view.native.warlock_state.contains_key(&9),
                matches!(caps, WARLOCK | BOTH)
            );
        }
    }

    #[test]
    fn mismatched_or_incomplete_packets_cannot_replace_state() {
        let mut wire = Wire::new();
        feed(&mut wire, BOTH, zone(true, &[(2, 82)]));
        feed(&mut wire, BOTH, owner(9, &[3]));
        let before = wire.publish_current();
        for packet in [
            zone(true, &[(3, 83)]),
            owner(9, &[4]),
            success(9, 382, 1, 4),
        ] {
            let raw = packet.encode().unwrap();
            let op = raw[0];
            let wrong = if op == TERROR_ZONE {
                WARLOCK_STATE
            } else {
                TERROR_ZONE
            };
            let joined = [raw.as_slice(), raw.as_slice()].concat();
            for (event, bytes) in [
                (WorldEvent::Other(op), &joined[..]),
                (WorldEvent::Other(wrong), &raw[..]),
                (WorldEvent::Other(op), &raw[..raw.len() - 1]),
                (WorldEvent::Other(op), &raw[..0]),
                (WorldEvent::LoadComplete, &raw[..]),
            ] {
                wire.observe_native(&event, bytes, BOTH, &MonsterRegistry::new(None), |_| {
                    panic!("unexpected zone update")
                });
            }
        }
        assert_eq!(wire.refused, 12);
        assert_eq!(wire.take_warlock_success(), None);
        assert!(Arc::ptr_eq(&before, &wire.publish_current()));
    }

    fn assigned_monster(id: u32) -> MonsterPacket {
        use d2_gs::monsters::{Life128, MonsterAssign, MonsterClassId};
        MonsterPacket::Assign(MonsterAssign {
            id: ServerUnitId(id),
            class: MonsterClassId(0),
            position: Position { x: 121, y: 318 },
            life: Life128(128),
            bits: vec![1],
        })
    }

    fn status(id: u32, level: u8, immunities: u8) -> Vec<u8> {
        Event::MonsterStatus {
            unit_id: id,
            level,
            immunities,
        }
        .encode()
        .unwrap()
    }

    fn receive_status(wire: &mut Wire, monsters: &MonsterRegistry, bits: u32, raw: &[u8]) {
        wire.observe_native(
            &WorldEvent::Other(MONSTER_STATUS),
            raw,
            checked_caps(bits),
            monsters,
            |_| panic!("unexpected zone update"),
        );
    }

    #[test]
    fn monster_status_requires_its_capability_and_a_valid_complete_frame() {
        let mut monsters = MonsterRegistry::new(None);
        monsters.apply(&assigned_monster(7));
        let raw = status(7, 91, 0x24);
        for caps in [0, CAP_MONSTER_STATUS, BOTH, ALL_CAPABILITIES | 0x8000_0000] {
            let mut wire = Wire::new();
            receive_status(&mut wire, &monsters, caps, &raw);
            assert!(wire.publish_current().native.monster_status.is_empty());
            assert_eq!(wire.refused, 1);
        }
        let mut wire = Wire::new();
        let caps = REQUIRED_CAPABILITIES | CAP_MONSTER_STATUS;
        receive_status(&mut wire, &monsters, caps, &raw);
        let before = wire.publish_current();
        assert_eq!(before.native.monster_status[&7].immunities, 0x24);
        for mask in [0x40, 0x80, 0xff] {
            let mut invalid = status(7, 88, 0);
            *invalid.last_mut().unwrap() = mask;
            receive_status(&mut wire, &monsters, caps, &invalid);
        }
        receive_status(&mut wire, &monsters, caps, &raw[..6]);
        receive_status(&mut wire, &monsters, caps, &[raw.as_slice(), &[0]].concat());
        receive_status(
            &mut wire,
            &monsters,
            caps,
            &success(7, 382, 1, 7).encode().unwrap(),
        );
        wire.observe_native(
            &WorldEvent::Other(WARLOCK_SUCCESS),
            &raw,
            ALL_CAPABILITIES,
            &monsters,
            |_| panic!(),
        );
        assert_eq!(wire.refused, 7);
        assert!(Arc::ptr_eq(&before, &wire.publish_current()));
        assert_eq!(wire.take_warlock_success(), None);
    }

    #[test]
    fn monster_status_replaces_both_fields_and_keeps_duplicate_views_cached() {
        let mut wire = Wire::new();
        let mut monsters = MonsterRegistry::new(None);
        let caps = ALL_CAPABILITIES;
        let id = 0xfe12_3456;
        let first = status(id, 0, 0);
        receive_status(&mut wire, &monsters, caps, &first);
        assert!(wire.native.monster_status.is_empty());
        let assign = assigned_monster(id);
        monsters.apply(&assign);
        let spawn = monsters.get(ServerUnitId(id)).unwrap().spawn;
        assert!(wire.publish_current().native.monster_status.is_empty());
        receive_status(&mut wire, &monsters, caps, &first);
        let initial = wire.publish_current();
        assert_eq!(
            initial.native.monster_status[&id],
            MonsterStatus {
                level: 0,
                immunities: 0,
                spawn
            }
        );
        let mut previous = Arc::clone(&initial);
        for (level, immunities) in [(255, 0), (255, 0x3f), (91, 0x24), (91, 0)] {
            let raw = status(id, level, immunities);
            receive_status(&mut wire, &monsters, caps, &raw);
            let current = wire.publish_current();
            assert!(!Arc::ptr_eq(&previous, &current));
            assert_eq!(
                current.native.monster_status[&id],
                MonsterStatus {
                    level,
                    immunities,
                    spawn
                }
            );
            receive_status(&mut wire, &monsters, caps, &raw);
            assert!(Arc::ptr_eq(&current, &wire.publish_current()));
            previous = current;
        }
        // The registry assigns a new generation even if the old removal was missed.
        monsters.apply(&assign);
        wire.observe_native(
            &WorldEvent::Monster(assign),
            &[],
            caps,
            &monsters,
            |_| panic!(),
        );
        assert!(wire.publish_current().native.monster_status.is_empty());
        receive_status(&mut wire, &monsters, caps, &first);
        assert_ne!(wire.native.monster_status[&id].spawn, spawn);
        assert_eq!(initial.native.monster_status[&id].spawn, spawn);
    }

    #[test]
    fn monster_status_only_retires_with_the_monster_or_its_scope() {
        let mut wire = Wire::new();
        let mut world = ClientWorld::new("Sage");
        let caps = ALL_CAPABILITIES;
        world.monsters.apply(&assigned_monster(7));
        let monsters = &world.monsters;
        let raw = status(7, 90, 0x12);
        feed(&mut wire, caps, owner(9, &[7]));
        feed(&mut wire, caps, success(9, 382, 1, 7));
        assert!(wire.take_warlock_success().is_some());
        receive_status(&mut wire, monsters, caps, &raw);
        let pet = WorldEvent::Pet(PetPacket::Update {
            added: false,
            pet_type: 0,
            monster_class: 0,
            owner: 9,
            pet: 7,
        });
        wire.observe_native(&pet, &[], caps, monsters, |_| panic!());
        assert!(wire.native.warlock_state.is_empty());
        assert_eq!(wire.native.warlock_successes.len(), 1);
        assert_eq!(wire.take_warlock_success(), None);
        let facts = Facts {
            world: &world,
            now_ms: 0,
        };
        let remove = |unit_type| {
            ServerMessage::RemoveUnit(s2c::RemoveUnit {
                unit_type,
                unit_id: 7,
            })
        };
        wire.on_message(&remove(0), &facts);
        assert!(
            wire.publish_current()
                .native
                .monster_status
                .contains_key(&7)
        );
        wire.on_message(&remove(1), &facts);
        assert!(wire.publish_current().native.monster_status.is_empty());

        receive_status(&mut wire, monsters, caps, &raw);
        wire.retain_native(BOTH, |_| panic!());
        assert!(wire.publish_current().native.monster_status.is_empty());
        assert_eq!(wire.native.warlock_successes.len(), 1);
        receive_status(&mut wire, monsters, caps, &raw);
        wire.observe_native(
            &WorldEvent::UnloadComplete,
            &[],
            caps,
            monsters,
            |_| panic!(),
        );
        receive_status(&mut wire, monsters, caps, &raw);
        assert!(wire.publish_current().native.monster_status.is_empty());
        let act = WorldEvent::ActLoaded {
            act: 1,
            area: 40,
            seed: 1,
        };
        wire.observe_native(&act, &[], caps, monsters, |_| panic!());
        receive_status(&mut wire, monsters, caps, &raw);
        assert!(
            wire.publish_current()
                .native
                .monster_status
                .contains_key(&7)
        );
        wire.observe_native(&act, &[], caps, monsters, |_| panic!());
        assert!(wire.publish_current().native.monster_status.is_empty());
        receive_status(&mut wire, monsters, caps, &raw);
        wire.observe_native(
            &WorldEvent::Motion(ServerMotion::Terminated),
            &[],
            caps,
            monsters,
            |_| panic!(),
        );
        receive_status(&mut wire, monsters, caps, &raw);
        assert!(wire.publish_current().native.monster_status.is_empty());
    }

    #[test]
    fn successes_are_once_per_session_across_owners_skills_and_refreshes() {
        let mut wire = Wire::new();
        assert!(!wire.warlock.accepts(379, 0));
        for other in [378, 380, 383, u16::MAX] {
            assert!(!wire.warlock.accepts(other, 1));
        }
        let mut accepted = Vec::new();
        for (owner_id, skill_id, serial, fresh) in [
            (9, 379, 1, true),
            (9, 379, 1, false),
            (7, 381, 1, false),
            (7, 381, 4, true),
            (9, 382, 2, false),
            (9, 382, u32::MAX, true),
            (7, 379, 1, false),
        ] {
            let before = wire.publish_current();
            feed(
                &mut wire,
                WARLOCK,
                success(owner_id, skill_id, serial, u32::MAX),
            );
            let after = wire.publish_current();
            assert_eq!(Arc::ptr_eq(&before, &after), !fresh);
            let live = wire.take_warlock_success();
            assert_eq!(live.is_some(), fresh);
            if let Some(event) = live {
                assert_eq!(
                    (event.owner_id, event.skill_id, event.serial),
                    (owner_id, skill_id, serial)
                );
                assert_eq!(
                    (event.target_id, event.target_spawn, event.target_position),
                    (u32::MAX, None, None)
                );
                accepted.push(event);
            }
            assert_eq!(wire.take_warlock_success(), None);
            feed(&mut wire, WARLOCK, owner(owner_id, &[5]));
            feed(&mut wire, WARLOCK, owner(owner_id, &[]));
            assert_eq!(wire.take_warlock_success(), None);
            assert!(
                wire.publish_current()
                    .native
                    .warlock_successes
                    .iter()
                    .eq(accepted.iter())
            );
        }
        let mut next = Wire::new();
        feed(&mut next, WARLOCK, success(9, 379, 1, 4));
        assert_eq!(next.take_warlock_success().unwrap().serial, 1);
    }

    #[test]
    fn original_monster_subtiles_survive_removal_and_later_id_reuse() {
        use d2_gs::monsters::{Life128, MonsterAssign, MonsterClassId, MonsterPacket, UnitRef};
        let mut wire = Wire::new();
        let mut monsters = MonsterRegistry::new(None);
        let id = ServerUnitId(0xf000_0042);
        let assign = |position| {
            MonsterPacket::Assign(MonsterAssign {
                id,
                class: MonsterClassId(0),
                position,
                life: Life128(128),
                bits: vec![1],
            })
        };
        let original = Position { x: 121, y: 318 };
        let replacement = Position { x: 132, y: 441 };
        let receive = |wire: &mut Wire, monsters: &MonsterRegistry, serial, target| {
            let raw = success(12, 382, serial, target).encode().unwrap();
            assert_eq!(raw[0], WARLOCK_SUCCESS);
            wire.observe_native(
                &WorldEvent::Other(WARLOCK_SUCCESS),
                &raw,
                WARLOCK,
                monsters,
                |_| panic!(),
            );
            let event = wire.take_warlock_success().unwrap();
            assert_eq!(event.target_id, target);
            (event.target_spawn, event.target_position)
        };
        monsters.apply(&assign(original));
        let first = monsters.get(id).unwrap().spawn;
        assert_eq!(
            receive(&mut wire, &monsters, 1, id.0),
            (Some(first), Some(original))
        );
        wire.warlock.remember_removed(&monsters, id);
        monsters.apply(&MonsterPacket::Removed {
            unit: UnitRef {
                unit_type: npc_services::UNIT_MONSTER,
                id,
            },
        });
        assert!(monsters.get(id).is_none());
        feed(&mut wire, WARLOCK, owner(12, &[77]));
        assert_eq!(
            receive(&mut wire, &monsters, 2, id.0),
            (Some(first), Some(original))
        );
        assert_eq!(receive(&mut wire, &monsters, 3, 77), (None, None));
        monsters.apply(&assign(replacement));
        let second = monsters.get(id).unwrap().spawn;
        assert_ne!(first, second);
        assert_eq!(
            receive(&mut wire, &monsters, 4, id.0),
            (Some(second), Some(replacement))
        );
        let view = wire.publish_current();
        for event in view.native.warlock_successes.iter().take(2) {
            assert_eq!(event.target_position, Some(original));
            assert_eq!(event.target_spawn, Some(first));
        }
        wire.observe_native(
            &WorldEvent::UnloadComplete,
            &[],
            WARLOCK,
            &monsters,
            |_| panic!(),
        );
        assert!(wire.warlock.removed.is_empty());
        assert!(wire.publish_current().native.warlock_successes.is_empty());
    }

    #[test]
    fn bounded_history_and_reset_do_not_rearm_a_success() {
        let mut wire = Wire::new();
        let monsters = MonsterRegistry::new(None);
        let last = SUCCESS_HISTORY as u32 + 3;
        for serial in 1..=last {
            let raw = success(42, 379, serial, 1).encode().unwrap();
            wire.observe_native(
                &WorldEvent::Other(WARLOCK_SUCCESS),
                &raw,
                WARLOCK,
                &monsters,
                |_| panic!(),
            );
            assert_eq!(wire.take_warlock_success().unwrap().serial, serial);
        }
        let view = wire.publish_current();
        assert_eq!(view.native.warlock_successes.len(), SUCCESS_HISTORY);
        assert_eq!(view.native.warlock_successes.front().unwrap().serial, 4);
        assert_eq!(view.native.warlock_successes.back().unwrap().serial, last);
        let act = WorldEvent::ActLoaded {
            act: 1,
            area: 40,
            seed: 1,
        };
        wire.observe_native(&act, &[], WARLOCK, &monsters, |_| panic!());
        feed(&mut wire, WARLOCK, success(42, 379, last, 1));
        assert!(wire.publish_current().native.warlock_successes.is_empty());
        feed(&mut wire, WARLOCK, success(42, 381, last + 1, 1));
        assert_eq!(wire.publish_current().native.warlock_successes.len(), 1);
        wire.retain_native(ZONES, |_| panic!());
        assert_eq!(wire.take_warlock_success(), None);
        feed(&mut wire, WARLOCK, success(42, 381, last + 1, 1));
        assert!(wire.publish_current().native.warlock_successes.is_empty());
        feed(&mut wire, WARLOCK, success(42, 382, last + 2, 1));
        wire.observe_native(
            &WorldEvent::Motion(ServerMotion::Terminated),
            &[],
            WARLOCK,
            &monsters,
            |_| panic!(),
        );
        feed(&mut wire, WARLOCK, success(42, 379, last + 3, 1));
        assert_eq!(wire.take_warlock_success(), None);
        assert!(wire.publish_current().native.warlock_successes.is_empty());
    }

    #[test]
    fn rotation_replaces_levels_and_preserves_server_expiry_across_acts() {
        let mut wire = Wire::new();
        let first = zone(true, &[(2, 82), (3, 83)]);
        assert_eq!(
            feed(&mut wire, ZONES, first.clone()),
            [Some(vec![(2, 82), (3, 83)])]
        );
        let before = wire.publish_current();
        assert_eq!(
            before.native.terror_zone.as_ref().unwrap().expires_at,
            4_500_000_000
        );
        assert!(feed(&mut wire, ZONES, first).is_empty());
        for event in [
            WorldEvent::UnloadComplete,
            WorldEvent::ActLoaded {
                act: 1,
                area: 40,
                seed: 1,
            },
        ] {
            wire.observe_native(&event, &[], ZONES, &MonsterRegistry::new(None), |_| {
                panic!("unexpected reset")
            });
        }
        assert!(Arc::ptr_eq(&before, &wire.publish_current()));
        assert_eq!(
            feed(&mut wire, ZONES, zone(true, &[(5, 85)])),
            [Some(vec![(5, 85)])]
        );
        assert_eq!(feed(&mut wire, ZONES, zone(true, &[])), [Some(vec![])]);
        assert_eq!(
            feed(&mut wire, ZONES, zone(false, &[(6, 86)])),
            [Some(vec![])]
        );
        assert!(
            !wire
                .publish_current()
                .native
                .terror_zone
                .as_ref()
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn owner_and_peer_keep_rosters_across_independent_room_reveals() {
        const ASSIGN: [u8; 14] = [0xac, 23, 0, 0, 0, 0xe6, 2, 121, 0, 133, 0, 128, 14, 1];
        const HIDE: [u8; 6] = [0x0a, 1, 23, 0, 0, 0];

        fn receive(wire: &mut Wire, world: &mut ClientWorld, raw: &[u8]) {
            let (event, used) = d2_gs::d2gs::decode_world_typed(raw).unwrap().unwrap();
            assert_eq!(used, raw.len());
            world.apply(&event);
            wire.observe_native(&event, raw, ALL_CAPABILITIES, &world.monsters, |_| panic!());
            if crate::wire::RAW_OPCODES.contains(&raw[0]) {
                let _ = wire.on_frame(raw, &Facts { world, now_ms: 0 });
            }
        }

        let grant = WarlockState {
            owner_id: 9,
            minions: vec![WarlockMinion {
                unit_id: 23,
                class_id: 742,
                skill_id: 373,
                skill_level: 1,
                bound: false,
            }],
        };
        for player in [9, 10] {
            let mut world = ClientWorld::new("Ash");
            world.player_id = Some(player);
            let mut wire = Wire::new();
            if player == 9 {
                receive(&mut wire, &mut world, &ASSIGN);
                assert!(wire.publish_current().native.warlock_state.is_empty());
            }
            feed(
                &mut wire,
                ALL_CAPABILITIES,
                Event::WarlockState(grant.clone()),
            );
            if player != 9 {
                assert!(world.monsters.get(ServerUnitId(23)).is_none());
                receive(&mut wire, &mut world, &ASSIGN);
                receive(&mut wire, &mut world, &[0x0a, 0, 9, 0, 0, 0]);
            }
            let first = world.monsters.get(ServerUnitId(23)).unwrap().spawn;
            receive_status(
                &mut wire,
                &world.monsters,
                ALL_CAPABILITIES,
                &status(23, 91, 1),
            );
            assert_eq!(
                wire.publish_current().native.monster_status[&23].spawn,
                first
            );
            receive(&mut wire, &mut world, &HIDE);
            assert!(world.monsters.get(ServerUnitId(23)).is_none());
            let hidden = wire.publish_current();
            assert!(hidden.native.monster_status.is_empty());
            assert_eq!(hidden.native.warlock_state[&9], grant);

            receive(&mut wire, &mut world, &ASSIGN);
            assert_ne!(world.monsters.get(ServerUnitId(23)).unwrap().spawn, first);
            let visible = wire.publish_current();
            assert_eq!(visible.native.warlock_state[&9], grant);
            assert!(visible.native.monster_status.is_empty());
            assert!(visible.native.warlock_successes.is_empty());

            // Unlisting or owner departure while hidden ends membership even
            // when the same GUID and monster class subsequently reappear.
            receive(&mut wire, &mut world, &HIDE);
            if player == 9 {
                receive(
                    &mut wire,
                    &mut world,
                    &[0x7a, 0, 0, 0, 0, 0, 0, 0, 0, 23, 0, 0, 0],
                );
            } else {
                receive(&mut wire, &mut world, &[0x5c, 9, 0, 0, 0]);
            }
            assert!(wire.publish_current().native.warlock_state.is_empty());
            receive(&mut wire, &mut world, &ASSIGN);
            assert!(wire.publish_current().native.warlock_state.is_empty());
        }
    }

    #[test]
    fn per_owner_replacement_and_removal_keep_other_profiles_intact() {
        let mut wire = Wire::new();
        feed(&mut wire, WARLOCK, owner(9, &[2, 3]));
        feed(&mut wire, WARLOCK, owner(3, &[7]));
        let before = wire.publish_current();
        feed(&mut wire, WARLOCK, owner(9, &[2, 3]));
        assert!(Arc::ptr_eq(&before, &wire.publish_current()));
        feed(&mut wire, WARLOCK, owner(9, &[3, 4]));
        let announced = wire.publish_current();
        let world = ClientWorld::new("Sage");
        let facts = Facts {
            world: &world,
            now_ms: 0,
        };
        wire.on_message(
            &ServerMessage::RemoveUnit(s2c::RemoveUnit {
                unit_type: 1,
                unit_id: 3,
            }),
            &facts,
        );
        let after = wire.publish_current();
        assert_eq!(after.native.warlock_state, announced.native.warlock_state);
        assert_eq!(
            after.native.warlock_state[&3],
            before.native.warlock_state[&3]
        );
        let removed = WorldEvent::Pet(PetPacket::Update {
            added: false,
            pet_type: 0,
            monster_class: 0,
            owner: 0,
            pet: 4,
        });
        wire.observe_native(&removed, &[], WARLOCK, &world.monsters, |_| panic!());
        assert_eq!(wire.native.warlock_state[&9].minions.len(), 1);
        assert_eq!(wire.native.warlock_state[&9].minions[0].unit_id, 3);
        feed(&mut wire, WARLOCK, owner(9, &[5]));
        let replacement = wire.publish_current();
        assert_eq!(replacement.native.warlock_state[&9].minions[0].unit_id, 5);
        for (unit_type, id) in [(0, 9), (1, 5)] {
            let hidden = WorldEvent::Monster(MonsterPacket::Removed {
                unit: d2_gs::monsters::UnitRef {
                    unit_type,
                    id: ServerUnitId(id),
                },
            });
            wire.observe_native(&hidden, &[], WARLOCK, &world.monsters, |_| panic!());
            assert_eq!(
                wire.publish_current().native.warlock_state,
                replacement.native.warlock_state
            );
        }
        feed(&mut wire, WARLOCK, owner(9, &[]));
        assert_eq!(wire.native.warlock_state.len(), 1);
        wire.observe_native(
            &WorldEvent::Roster(RosterPacket::Left { player: 3 }),
            &[],
            WARLOCK,
            &world.monsters,
            |_| panic!(),
        );
        assert!(wire.publish_current().native.warlock_state.is_empty());
    }

    #[test]
    fn lost_caps_and_termination_retire_snapshots_without_revival() {
        for remaining in [WARLOCK, ZONES, 0] {
            let mut wire = Wire::new();
            feed(&mut wire, BOTH, zone(true, &[(2, 82)]));
            feed(&mut wire, BOTH, owner(9, &[3]));
            let before = wire.publish_current();
            let mut resets = 0;
            wire.retain_native(remaining, |zone| {
                assert!(zone.is_none());
                resets += 1;
            });
            wire.retain_native(BOTH, |_| panic!());
            let reduced = wire.publish_current();
            assert!(!Arc::ptr_eq(&before, &reduced));
            assert_eq!(reduced.native.terror_zone.is_some(), remaining == ZONES);
            assert_eq!(
                !reduced.native.warlock_state.is_empty(),
                remaining == WARLOCK
            );
            wire.observe_native(
                &WorldEvent::Motion(ServerMotion::Terminated),
                &[],
                BOTH,
                &MonsterRegistry::new(None),
                |zone| {
                    assert!(zone.is_none());
                    resets += 1;
                },
            );
            assert_eq!(resets, 1);
            assert!(feed(&mut wire, BOTH, zone(true, &[(2, 82)])).is_empty());
            feed(&mut wire, BOTH, owner(9, &[3]));
            assert_eq!(wire.publish_current().native, NativeView::default());
        }
    }

    #[test]
    fn exit_and_publication_without_another_frame_clear_cached_owners() {
        let world = ClientWorld::new("Sage");
        let mut wire = Wire::new();
        feed(&mut wire, WARLOCK, owner(9, &[3]));
        assert!(!wire.publish_current().native.warlock_state.is_empty());
        assert!(wire.publish().native.warlock_state.is_empty());
        feed(&mut wire, WARLOCK, owner(9, &[3]));
        wire.on_message(
            &ServerMessage::GameExitSuccessful(s2c::GameExitSuccessful {}),
            &Facts {
                world: &world,
                now_ms: 0,
            },
        );
        assert!(wire.publish_current().native.warlock_state.is_empty());
        feed(&mut wire, WARLOCK, owner(9, &[3]));
        assert!(wire.publish_current().native.warlock_state.is_empty());
    }
}
