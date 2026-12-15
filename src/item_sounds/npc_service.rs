//! Nonlocal NPC service audio from S2C `0x2C` (`PlaySound`) scoped to the confirmed service actor.
//!
//! 1.14d protocol:
//! - When Akara (monstats class `0x94` = 148) heals or cures a player or pet, the server attaches
//!   `0x2C` unit sound event `10` (`0x0A`) to Akara's monster unit (`unit_type == 1`) with no
//!   restricted recipient so clients with Akara visible hear it positionally from her actor.
//! - The installed `sounds.txt` row is `akara_act1_q4_instructions` (redirects to
//!   `akara_act1_q4_instructions_hd`), positional and nonlooping.
//! - The active voice belongs to the confirmed `(id, spawn)` actor: it re-places as Akara or the
//!   local listener moves, respects Options -> NPC Speech (`TextOnly` stays silent), and retires
//!   cleanly when that actor is removed or replaced, when Town leaves the revealed room set, or
//!   when the act unloads / resets.

use d2_gs::monsters::ServerUnitId;

use crate::monster_view::ActorKey;
use crate::world::ClientWorld;

use super::ItemSounds;
use super::npc_talk;

/// Akara's monstats class id (`0x94`).
pub const AKARA_CLASS: u16 = 0x94;
/// S2C `0x2C` monster unit sound event emitted by Akara after healing/curing.
pub const NPC_SERVICE_HEAL_EVENT: u16 = 10;
/// Installed `sounds.txt` row for Akara's heal/cure service voice.
pub const AKARA_SERVICE_VOICE: &str = "akara_act1_q4_instructions";
/// Act I Rogue Encampment level id (used only when installed town tables are unavailable).
const ROGUE_ENCAMPMENT_LEVEL: u8 = 1;

#[derive(Clone, Debug, PartialEq)]
struct ActiveServiceVoice {
    actor: ActorKey,
    voice: u64,
    member: String,
    path: String,
    emitter: [f32; 2],
    listener: [f32; 2],
}

/// Active nonlocal NPC service voice owned by [`ItemSounds`].
#[derive(Default)]
pub struct NpcServiceVoice {
    active: Option<ActiveServiceVoice>,
}

impl NpcServiceVoice {
    #[cfg(test)]
    pub(crate) fn active_actor(&self) -> Option<ActorKey> {
        self.active.as_ref().map(|a| a.actor)
    }

    #[cfg(test)]
    pub(crate) fn active_voice(&self) -> Option<u64> {
        self.active.as_ref().map(|a| a.voice)
    }
}

/// True when the revealed room set includes a town level (including mixed town + wilderness
/// border room sets near a camp exit).
pub fn has_town_room(world: &ClientWorld) -> bool {
    if let Some(towns) = world.towns.as_deref() {
        world.area.revealed_rooms().any(|room| towns.contains(u16::from(room.level)))
    } else {
        world.area.revealed_rooms().any(|room| room.level == ROGUE_ENCAMPMENT_LEVEL)
    }
}

fn confirmed_akara(world: &ClientWorld, id: ServerUnitId) -> Option<(ActorKey, [f32; 2])> {
    let unit = world.monsters.get(id)?;
    if !unit.alive() || unit.class.class.0 != AKARA_CLASS {
        return None;
    }
    Some((ActorKey { id: unit.id, spawn: unit.spawn }, [f32::from(unit.position.x), f32::from(unit.position.y)]))
}

impl ItemSounds {
    /// Handle a nonlocal NPC service `0x2C` (`PlaySound`) event when it targets a confirmed service actor.
    /// Returns `true` when the `(unit_type, event)` pair belongs to this path (whether spoken or gated silent).
    pub fn npc_service_event(&mut self, unit_type: u8, guid: u32, event: u16, world: &ClientWorld) -> bool {
        self.npc_service_event_with(unit_type, guid, event, world, npc_talk::npc_speech_audio())
    }

    pub(crate) fn npc_service_event_with(
        &mut self,
        unit_type: u8,
        guid: u32,
        event: u16,
        world: &ClientWorld,
        speech_audio: bool,
    ) -> bool {
        if unit_type != 1 || event != NPC_SERVICE_HEAL_EVENT {
            return false;
        }
        let Some((actor, emitter)) = confirmed_akara(world, ServerUnitId(guid)) else {
            self.say(format!("item sounds: 0x2C service event {event} for unconfirmed monster {guid}: silent"));
            return true;
        };
        if !has_town_room(world) {
            self.say(format!("item sounds: 0x2C service event {event} for Akara {guid} outside town: silent"));
            return true;
        }
        let Some(player) = world.position else {
            return true;
        };
        if !speech_audio {
            return true;
        }
        let listener = [f32::from(player.x), f32::from(player.y)];
        self.stop_npc_service();
        if let Some((voice, member, path)) = self.play_loop_at(AKARA_SERVICE_VOICE, emitter, listener) {
            self.npc_service.active = Some(ActiveServiceVoice { actor, voice, member, path, emitter, listener });
        }
        true
    }

    /// Keep an active nonlocal NPC service voice bound to its confirmed `(id, spawn)` actor and town
    /// presence, re-placing it when emitter or listener moves and retiring it when the actor disappears,
    /// is replaced, dies, leaves town, or the act unloads.
    pub fn follow_npc_service(&mut self, world: &ClientWorld) {
        let Some(active) = self.npc_service.active.clone() else { return };
        let current = confirmed_akara(world, active.actor.id).filter(|(key, _)| *key == active.actor);
        let (Some((_, emitter)), Some(player)) = (current, world.position) else {
            self.stop_npc_service();
            return;
        };
        if !has_town_room(world) {
            self.stop_npc_service();
            return;
        }
        let listener = [f32::from(player.x), f32::from(player.y)];
        if emitter != active.emitter || listener != active.listener {
            if self.place_voice(active.voice, &active.member, &active.path, emitter, listener) {
                if let Some(slot) = self.npc_service.active.as_mut() {
                    slot.emitter = emitter;
                    slot.listener = listener;
                }
            } else {
                self.npc_service.active = None;
            }
        } else if self.mixer.as_ref().and_then(|m| m.lock().ok()).is_some_and(|m| !m.playing(active.voice)) {
            self.npc_service.active = None;
        }
    }

    /// Stop any active nonlocal NPC service voice cleanly.
    pub fn stop_npc_service(&mut self) {
        if let Some(active) = self.npc_service.active.take() {
            self.stop_voice(active.voice);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::area_state::RoomMessage;
    use d2_gs::d2gs::{Position, WorldEvent};
    use d2_gs::monsters::{Life128, MonsterAssign, MonsterClassId, MonsterPacket, UnitRef};

    fn world_with_akara(guid: u32, class: u16, akara_pos: Position, player_pos: Position, level: u8) -> ClientWorld {
        let mut world = ClientWorld::new("AuditHero");
        world.apply(&WorldEvent::PlayerAssigned {
            id: 1,
            class: 1,
            name: b"AuditHero\0".to_vec(),
            position: player_pos,
        });
        world.apply(&WorldEvent::Room(RoomMessage { added: true, tile_x: 100, tile_y: 100, level }));
        world.apply(&WorldEvent::Monster(MonsterPacket::Assign(MonsterAssign {
            id: ServerUnitId(guid),
            class: MonsterClassId(class),
            position: akara_pos,
            life: Life128(128),
            raw_tail: Vec::new(),
        })));
        world
    }

    #[test]
    fn akara_service_event_requires_confirmed_actor_and_town_room() {
        let mut sounds = ItemSounds::silent("test");
        let akara_pos = Position { x: 5794, y: 4503 };
        let player_pos = Position { x: 5790, y: 4500 };

        // Unrelated unit type or event is not claimed.
        let world = world_with_akara(6, AKARA_CLASS, akara_pos, player_pos, 1);
        assert!(!sounds.npc_service_event_with(0, 6, NPC_SERVICE_HEAL_EVENT, &world, true));
        assert!(!sounds.npc_service_event_with(1, 6, 12, &world, true));
        assert!(sounds.resolved_sounds().is_empty());

        // Unknown GUID, wrong NPC class, outside town, or TextOnly stay silent.
        assert!(sounds.npc_service_event_with(1, 99, NPC_SERVICE_HEAL_EVENT, &world, true));
        assert!(sounds.resolved_sounds().is_empty());

        let wrong_class = world_with_akara(6, 0x9A, akara_pos, player_pos, 1);
        assert!(sounds.npc_service_event_with(1, 6, NPC_SERVICE_HEAL_EVENT, &wrong_class, true));
        assert!(sounds.resolved_sounds().is_empty());

        let wilderness = world_with_akara(6, AKARA_CLASS, akara_pos, player_pos, 2);
        assert!(sounds.npc_service_event_with(1, 6, NPC_SERVICE_HEAL_EVENT, &wilderness, true));
        assert!(sounds.resolved_sounds().is_empty());

        assert!(sounds.npc_service_event_with(1, 6, NPC_SERVICE_HEAL_EVENT, &world, false));
        assert!(sounds.resolved_sounds().is_empty());

        // Confirmed Akara in mixed town + wilderness rooms triggers akara_act1_q4_instructions.
        let mut mixed = world;
        mixed.apply(&WorldEvent::Room(RoomMessage { added: true, tile_x: 101, tile_y: 100, level: 2 }));
        assert!(has_town_room(&mixed));
        assert!(sounds.npc_service_event_with(1, 6, NPC_SERVICE_HEAL_EVENT, &mixed, true));
        assert_eq!(sounds.resolved_sounds(), [AKARA_SERVICE_VOICE]);
    }

    #[test]
    fn akara_service_voice_retires_on_removal_respawn_leave_town_and_unload() {
        let akara_pos = Position { x: 5794, y: 4503 };
        let player_pos = Position { x: 5790, y: 4500 };

        let seed_active = |sounds: &mut ItemSounds, spawn: u32| {
            sounds.npc_service.active = Some(ActiveServiceVoice {
                actor: ActorKey { id: ServerUnitId(6), spawn },
                voice: 42,
                member: "akara_act1_q4_instructions_hd".to_owned(),
                path: "act1\\akara\\aka_act1_q4_instructions.flac".to_owned(),
                emitter: [f32::from(akara_pos.x), f32::from(akara_pos.y)],
                listener: [f32::from(player_pos.x), f32::from(player_pos.y)],
            });
        };

        // Actor removal (0x0A) retires the voice.
        let mut world = world_with_akara(6, AKARA_CLASS, akara_pos, player_pos, 1);
        let mut sounds = ItemSounds::silent("test");
        seed_active(&mut sounds, 1);
        sounds.follow_npc_service(&world);
        assert_eq!(sounds.npc_service.active_voice(), Some(42));
        world.apply(&WorldEvent::Monster(MonsterPacket::Removed {
            unit: UnitRef { unit_type: 1, id: ServerUnitId(6) },
        }));
        sounds.follow_npc_service(&world);
        assert_eq!(sounds.npc_service.active_actor(), None);

        // Same-GUID replacement (new spawn generation) retires the old voice.
        let mut world = world_with_akara(6, AKARA_CLASS, akara_pos, player_pos, 1);
        let mut sounds = ItemSounds::silent("test");
        seed_active(&mut sounds, 1);
        world.apply(&WorldEvent::Monster(MonsterPacket::Assign(MonsterAssign {
            id: ServerUnitId(6),
            class: MonsterClassId(AKARA_CLASS),
            position: akara_pos,
            life: Life128(128),
            raw_tail: Vec::new(),
        })));
        sounds.follow_npc_service(&world);
        assert_eq!(sounds.npc_service.active_actor(), None);

        // Leaving Town (removing the town room while wilderness remains) retires the voice.
        let mut world = world_with_akara(6, AKARA_CLASS, akara_pos, player_pos, 1);
        world.apply(&WorldEvent::Room(RoomMessage { added: true, tile_x: 101, tile_y: 100, level: 2 }));
        let mut sounds = ItemSounds::silent("test");
        seed_active(&mut sounds, 1);
        world.apply(&WorldEvent::Room(RoomMessage { added: false, tile_x: 100, tile_y: 100, level: 1 }));
        sounds.follow_npc_service(&world);
        assert_eq!(sounds.npc_service.active_actor(), None);

        // Act unload retires the voice.
        let mut world = world_with_akara(6, AKARA_CLASS, akara_pos, player_pos, 1);
        let mut sounds = ItemSounds::silent("test");
        seed_active(&mut sounds, 1);
        world.apply(&WorldEvent::UnloadComplete);
        sounds.follow_npc_service(&world);
        assert_eq!(sounds.npc_service.active_actor(), None);
    }
}
