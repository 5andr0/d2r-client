//! fx-stage 1311: the 1.14d server messages the stand-in server writes. Every frame is built by the d2-gs encoders
//! (the same crate the client decodes with), so the stage feeds the client exactly what a 1.14d game server would.
//!
//! Join order (as a 1.14d server sends it for a game entry, `d2_gs::d2gs::enter` and the world stream):
//! `0xAF 0` (no compression) - the client's 0x68 - `0x01` game flags, `0x00` ready - the client's 0x6B - `0x02`
//! load successful; then `0x03` load act, `0x07` one room of the scene level, `0x59` the hero, optional `0x94` skills,
//! `0xAA` initial hero states and `0x04` load complete.

use d2_gs::d2gs_messages::{s2c, ServerMessage};
use d2_gs::skill_casts::CastPacket;
use d2r_stage_scene::scene::Scene;

/// Unit types of the wire.
pub const PLAYER: u8 = 0;
pub const MONSTER: u8 = 1;
pub const OBJECT: u8 = 2;

/// The bootstrap until the client's 0x68: the uncompressed greeting.
pub fn greeting() -> Vec<u8> {
    ServerMessage::CompressionInfo(s2c::CompressionInfo { mode: 0, data: Vec::new() }).encode()
}

/// After the client's 0x68: the game flags and "ready" (the client then answers 0x6B).
pub fn flags_and_ready(difficulty: u8) -> Vec<u8> {
    let mut out = ServerMessage::GameFlags(s2c::GameFlags { difficulty, arena_flags: 0, expansion: 1, ladder: 0 }).encode();
    out.extend(ServerMessage::GameLoading(s2c::GameLoading {}).encode());
    out
}

/// After the client's 0x6B.
pub fn load_successful() -> Vec<u8> {
    ServerMessage::LoadSuccessful(s2c::LoadSuccessful {}).encode()
}

/// The act and level entry and the hero: the client opens its world from this (seed, level of the room, hero point).
pub fn enter_world(scene: &Scene, hero_id: u32, hero: [u16; 2]) -> Vec<u8> {
    const TOWNS: [u16; 5] = [1, 40, 75, 103, 109];
    let (act, seed, level) = (scene.act, scene.seed, scene.level);
    let mut out = ServerMessage::LoadAct(s2c::LoadAct { act, game_seed: seed, town_area: TOWNS[usize::from(act.min(4))], object_seed: seed }).encode();
    // One room of the scene level under the hero (act tiles), so the room feed confirms exactly that level.
    let tile = |s: u16| (s / 5) & !7;
    out.extend(ServerMessage::RoomAdd(s2c::RoomAdd { x: tile(hero[0]), y: tile(hero[1]), area: u8::try_from(level).unwrap_or(u8::MAX) }).encode());
    out.extend(player(hero_id, scene.hero.class, &scene.hero.name, hero));
    let skills = scene.hero_skills();
    if !skills.is_empty() {
        out.extend(skill_list(hero_id, &skills));
    }
    // The hero starts with no states (0xFF ends the list). UnitStates needs this snapshot to confirm later deltas.
    out.extend(ServerMessage::AddState(s2c::AddState { unit_type: PLAYER, unit_id: hero_id, stats: vec![0xFF] }).encode());
    out.extend(ServerMessage::LoadComplete(s2c::LoadComplete {}).encode());
    out
}

/// 0x59: a player in view (the hero when the name is the logged-on character's).
pub fn player(id: u32, class: u8, name: &str, at: [u16; 2]) -> Vec<u8> {
    ServerMessage::CreatePlayer(s2c::CreatePlayer { unit_id: id, class_id: class, name: name.as_bytes().to_vec(), x: at[0], y: at[1] }).encode()
}

/// A 1.14d server sends another player's stats with 0x20 (here level, stat 12).
/// The client keeps that player's states only once it knows the unit from those stats
/// (`wire::unit_facts` `remote_players`, `state_cues::known`).
pub fn player_stat(id: u32, stat: u8, value: i32) -> Vec<u8> {
    ServerMessage::UnitStat(s2c::UnitStat { unit_id: id, stat, value }).encode()
}

/// 0xAC: a monster in view in `mode`. Its bitstream carries the mode (the writer sends SKILL1, SKILL2, DEAD and DEATH
/// as they are and every other mode as NEUTRAL) and no components, unique data, owner or stats.
pub fn monster(id: u32, class: u16, at: [u16; 2], mode: u8) -> Vec<u8> {
    let sent = match mode {
        0 | 8 | 9 | 12 => mode,
        _ => 1,
    };
    ServerMessage::AssignNpc(s2c::AssignNpc { unit_id: id, class_id: class, x: at[0], y: at[1], life: 128, bits: vec![sent] }).encode()
}

/// The untargeted action code of monster mode `mode` (0x69), as the 1.14d writer's table gives it.
pub fn monster_action(mode: u8) -> Option<u8> {
    (0..=63u8).find(|&a| d2_gs::monsters::modes_for_action(a, false).any(|m| m == mode))
}

/// 0x69: a monster mode change in place. DT and DD carry the path direction in the mode data byte; the others the
/// life (full).
pub fn monster_mode(id: u32, at: [u16; 2], mode: u8, dir: u8) -> Option<Vec<u8>> {
    let message = monster_action(mode)?;
    let life = if matches!(mode, 0 | 12) { dir & 63 } else { 128 };
    Some(ServerMessage::NpcState(s2c::NpcState { unit_id: id, message, x: at[0], y: at[1], life, hit_class: 0 }).encode())
}

/// 0x51: an object in view in `mode` (the object parameter byte) with its interaction byte.
pub fn object(id: u32, class: u16, at: [u16; 2], mode: u8, interact: u8) -> Vec<u8> {
    ServerMessage::WorldObject(s2c::WorldObject { unit_type: OBJECT, unit_id: id, object: class, x: at[0], y: at[1], object_param: mode, interact_type: interact }).encode()
}

/// 0x0E: an object mode change (message 3, targetable, as the live server sends it).
pub fn object_mode(id: u32, mode: u8) -> Vec<u8> {
    CastPacket::ObjectState { unit_type: OBJECT, unit_id: id, message: 3, targetable: true, anim_mode: u32::from(mode) }.encode()
}

/// 0x82: the portal's owner record (the owner's name and the portal pair).
pub fn portal_owner(owner_id: u32, owner_name: &str, portal_id: u32, target_portal_id: u32) -> Vec<u8> {
    ServerMessage::PortalOwner(s2c::PortalOwner { owner_id, owner_name: owner_name.as_bytes().to_vec(), portal_id, target_portal_id }).encode()
}

/// 0x4C: a skill on a unit.
pub fn skill_on_unit(unit_type: u8, id: u32, skill: u16, level: u8, target_type: u8, target_id: u32) -> Vec<u8> {
    CastPacket::OnUnit { queued: false, unit_type, unit_id: id, skill, level, target_type, target_id, item_effect: 0 }.encode()
}

/// 0x4D: a skill at a point.
pub fn skill_at(unit_type: u8, id: u32, skill: u16, level: u8, at: [u16; 2]) -> Vec<u8> {
    CastPacket::AtPoint { queued: false, unit_type, unit_id: id, skill: u32::from(skill), level, x: at[0], y: at[1], item_effect: 0 }.encode()
}

/// 0x94: the hero's skill list (hard ranks), as the join sends it after the hero's 0x59.
pub fn skill_list(hero_id: u32, skills: &[(u16, u8)]) -> Vec<u8> {
    let skills = skills.iter().map(|&(skill, level)| s2c::SkillLevel { skill, level }).collect();
    ServerMessage::BaseSkillLevels(s2c::BaseSkillLevels { unit_id: hero_id, skills }).encode()
}

/// 0x23: a player's right hand (hand 0) confirmed on an own skill (no item: owner u32::MAX), the server's answer to
/// the client's 0x3C select.
pub fn right_hand(player_id: u32, skill: u16) -> Vec<u8> {
    ServerMessage::SetSkill(s2c::SetSkill { unit_type: PLAYER, unit_id: player_id, hand: 0, skill, owner_id: u32::MAX }).encode()
}

/// The 0x67 / 0x0F walk and run action codes: a monster's WL / RN untargeted action (`modes_for_action` table) and a
/// player's WALK 0x01 / RUN 0x17 message.
pub const MONSTER_WALK: u8 = 1;
pub const MONSTER_RUN: u8 = 23;
pub const PLAYER_WALK: u8 = 0x01;
pub const PLAYER_RUN: u8 = 0x17;

/// 0x67: a monster walks or runs to `to`. The path bytes are the stage's own (AUTHORED: step count and maximum
/// distance = the Chebyshev distance, path type 2, velocity change 0); the client walks it at the monster's speed.
pub fn monster_move(id: u32, from: [u16; 2], to: [u16; 2], run: bool) -> Vec<u8> {
    let distance = from[0].abs_diff(to[0]).max(from[1].abs_diff(to[1])).min(255) as u8;
    ServerMessage::NpcMove(s2c::NpcMove {
        unit_id: id,
        message: if run { MONSTER_RUN } else { MONSTER_WALK },
        x: to[0],
        y: to[1],
        life: distance,
        hit_class: 0,
        path_type: 2,
        velocity: 0,
        max_distance: distance,
    })
    .encode()
}

/// 0x0F: another player walks or runs from `from` to `to`.
pub fn player_move(id: u32, from: [u16; 2], to: [u16; 2], run: bool) -> Vec<u8> {
    ServerMessage::PlayerMove(s2c::PlayerMove {
        unit_type: PLAYER,
        unit_id: id,
        flags: if run { PLAYER_RUN } else { PLAYER_WALK },
        target_x: to[0],
        target_y: to[1],
        hit_class: 0,
        x: from[0],
        y: from[1],
    })
    .encode()
}

/// 0x15: a unit is put at `to` at once (teleport, warp, resync).
pub fn reassign(unit_type: u8, id: u32, to: [u16; 2]) -> Vec<u8> {
    ServerMessage::Reassign(s2c::Reassign { unit_type, unit_id: id, x: to[0], y: to[1], reassign: 1 }).encode()
}

/// 0xA8 (a state on, with an empty stat list: the 0x1FF end mark) and 0xA9 (the state off).
pub fn state(unit_type: u8, id: u32, state: u8, on: bool) -> Vec<u8> {
    if on {
        ServerMessage::SetState(s2c::SetState { unit_type, unit_id: id, state, stats: vec![0xFF, 0x01] }).encode()
    } else {
        ServerMessage::EndState(s2c::EndState { unit_type, unit_id: id, state }).encode()
    }
}

/// 0x0A: the unit leaves the view.
pub fn remove(unit_type: u8, id: u32) -> Vec<u8> {
    ServerMessage::RemoveUnit(s2c::RemoveUnit { unit_type, unit_id: id }).encode()
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::d2gs::{decode_world_typed, WorldEvent};
    use d2_gs::skill_packets::{SkillEntry, SkillPacket};
    use d2_gs::unit_states::{decode_state_message, UnitStates};
    use d2r_stage_scene::scene::{Action, Cue, NoNames};

    /// Decodes a frame stream with the client's own decoder; every byte must belong to a frame.
    fn events(mut data: &[u8]) -> Vec<WorldEvent> {
        let mut out = Vec::new();
        while !data.is_empty() {
            let (e, n) = decode_world_typed(data).unwrap().unwrap_or_else(|| panic!("incomplete frame {data:02x?}"));
            out.push(e);
            data = &data[n..];
        }
        out
    }

    #[test]
    fn bootstrap_matches_the_live_framing() {
        assert_eq!(greeting(), [0xAF, 0]);
        assert_eq!(flags_and_ready(1), [0x01, 1, 0, 0, 0, 0, 1, 0, 0x00]);
        assert_eq!(load_successful(), [0x02]);
    }

    #[test]
    fn world_entry_decodes_to_act_room_hero_and_load() {
        let scene = Scene::parse(r#"{
            "stage": 1, "name": "entry", "act": 4, "level": 111, "seed": 12345, "duration_ms": 2000,
            "hero": {"class": "barbarian"}, "timeline": [{"at_ms": 1000, "unit": "hero", "skill": 149, "level": 20}]
        }"#, &NoNames).unwrap();
        let ev = events(&enter_world(&scene, 1, [5120, 3210]));
        assert!(matches!(ev[0], WorldEvent::ActLoaded { act: 4, area: 109, seed: 12345 }), "{:?}", ev[0]);
        match &ev[1] {
            WorldEvent::Room(r) => assert_eq!((r.added, r.tile_x, r.tile_y, r.level), (true, 1024, 640, 111)),
            e => panic!("{e:?}"),
        }
        match &ev[2] {
            WorldEvent::PlayerAssigned { id, class, name, position } => {
                assert_eq!((*id, *class, name.as_slice(), position.x, position.y), (1, 4, b"Stage".as_slice(), 5120, 3210));
            }
            e => panic!("{e:?}"),
        }
        assert_eq!(ev[3], WorldEvent::Skill(SkillPacket::List { unit_id: 1, entries: vec![SkillEntry { skill: 149, hard: 20 }] }));
        assert_eq!(ev[4], WorldEvent::UnitState(vec![0xAA, PLAYER, 1, 0, 0, 0, 8, 0xFF]));
        assert!(matches!(ev[5], WorldEvent::LoadComplete));
        assert_eq!(ev.len(), 6);
    }

    #[test]
    fn hero_chill_confirms_empty_cold_freeze_stacked_and_clear() {
        let scene = Scene::parse(include_str!("../../stage/scenes/hero-chill.json"), &NoNames).unwrap();
        let ev = events(&enter_world(&scene, 7, [100, 200]));
        let [WorldEvent::ActLoaded { .. }, WorldEvent::Room(_), WorldEvent::PlayerAssigned { id, .. },
            WorldEvent::UnitState(snapshot), WorldEvent::LoadComplete] = ev.as_slice() else { panic!("{ev:?}") };
        let mut hero = UnitStates::new(PLAYER, *id);
        let apply = |hero: &mut UnitStates, bytes: &[u8]| {
            let (message, len) = decode_state_message(bytes, |_| None).unwrap();
            assert_eq!(len, bytes.len());
            hero.apply(&message);
        };
        let observed = |hero: &UnitStates| [11, 1].map(|s| hero.observe_state(s).map(|state| state.is_some()));
        assert_eq!(observed(&hero), [None, None]);
        apply(&mut hero, snapshot);
        assert_eq!(hero.stats(), Some(vec![]));
        assert_eq!(observed(&hero), [Some(false), Some(false)]);

        // Check after all deltas for a frame, including the switch from cold to freeze alone.
        let cues = scene.cues();
        let mut phases = Vec::new();
        for group in cues.chunk_by(|a, b| a.0 == b.0) {
            for (_, cue) in group {
                if let Cue::Act { unit: None, action: Action::State { state: s, on } } = cue {
                    apply(&mut hero, &state(PLAYER, *id, *s, *on));
                }
            }
            phases.push(observed(&hero));
        }
        assert_eq!(phases, [
            [Some(true), Some(false)],
            [Some(false), Some(true)],
            [Some(true), Some(true)],
            [Some(false), Some(false)],
        ]);
    }

    #[test]
    fn monster_frames_decode_with_the_monster_codec() {
        use d2_gs::monsters::{decode, MonsterPacket};
        let (p, n) = decode(&monster(0x40, 526, [100, 200], 12)).unwrap().unwrap();
        let MonsterPacket::Assign(a) = p else { panic!("{p:?}") };
        assert_eq!((a.id.0, a.class.0, a.position.x, a.position.y, a.mode(), n), (0x40, 526, 100, 200, 12, 14));
        let (p, _) = decode(&monster(0x41, 7, [1, 2], 4)).unwrap().unwrap();
        let MonsterPacket::Assign(a) = p else { panic!("{p:?}") };
        assert_eq!(a.mode(), 1, "A1 is sent as NEUTRAL");
        for (mode, dir) in [(0u8, 8u8), (12, 8), (8, 0), (11, 0), (4, 0)] {
            let frame = monster_mode(0x40, [100, 200], mode, dir).unwrap();
            let (p, _) = decode(&frame).unwrap().unwrap();
            assert!(p.modes().contains(&mode), "mode {mode}: {p:?} modes {:?}", p.modes());
            if matches!(mode, 0 | 12) {
                assert_eq!(p.direction(), Some(dir), "DT / DD carry the direction");
            }
        }
        assert_eq!(monster_action(0), Some(8));
        assert_eq!(monster_action(12), Some(9));
    }

    #[test]
    fn object_portal_cast_and_remove_frames_decode() {
        use d2_gs::d2gs_messages::ServerMessage as M;
        use d2_gs::skill_casts::CastPacket as C;
        let ev = events(&[
            object(9, 59, [10, 20], 1, 1),
            object_mode(9, 2),
            portal_owner(1, "Stage", 9, 10),
            skill_on_unit(PLAYER, 2, 74, 20, MONSTER, 0x40),
            skill_at(MONSTER, 0x40, 162, 1, [11, 21]),
            remove(MONSTER, 0x40),
        ].concat());
        assert!(matches!(&ev[0], WorldEvent::Object(o) if o.guid == 9 && o.class == 59 && (o.position.x, o.position.y, o.mode, o.interact_type) == (10, 20, 1, 1)), "{:?}", ev[0]);
        assert!(matches!(ev[1], WorldEvent::Cast(C::ObjectState { unit_type: 2, unit_id: 9, message: 3, targetable: true, anim_mode: 2 })), "{:?}", ev[1]);
        assert!(matches!(&ev[2], WorldEvent::Message(M::PortalOwner(p)) if p.owner_id == 1 && p.portal_id == 9 && p.target_portal_id == 10), "{:?}", ev[2]);
        assert!(matches!(ev[3], WorldEvent::Cast(C::OnUnit { unit_type: 0, unit_id: 2, skill: 74, level: 20, target_type: 1, target_id: 0x40, .. })), "{:?}", ev[3]);
        assert!(matches!(ev[4], WorldEvent::Cast(C::AtPoint { unit_type: 1, unit_id: 0x40, skill: 162, x: 11, y: 21, .. })), "{:?}", ev[4]);
        assert_eq!(ev.len(), 6, "{ev:?}");
    }

    #[test]
    fn hero_hand_moves_and_states_decode() {
        let ev = events(&[
            skill_list(1, &[(149, 20), (42, 1)]),
            right_hand(1, 149),
            player_move(2, [10, 20], [14, 22], true),
            reassign(MONSTER, 0x40, [30, 40]),
            state(PLAYER, 1, 32, true),
            state(MONSTER, 0x40, 32, false),
        ].concat());
        assert_eq!(ev.len(), 6, "{ev:?}");
        assert!(matches!(ev[1], WorldEvent::SkillSelected { unit_type: 0, id: 1, hand: 0, skill: 149, source: u32::MAX }), "{:?}", ev[1]);
        assert!(matches!(ev[2], WorldEvent::Movement { unit_type: 0, id: 2, mode: 0x17, .. }), "{:?}", ev[2]);
        let text = format!("{ev:?}");
        for needle in ["149", "20", "30", "40"] {
            assert!(text.contains(needle), "{needle} in {text}");
        }
        assert_eq!(state(PLAYER, 1, 32, true), [0xA8, 0, 1, 0, 0, 0, 10, 32, 0xFF, 0x01], "the live 0xA8 layout (d2gs.rs test)");
        assert_eq!(state(MONSTER, 0x40, 32, false), [0xA9, 1, 0x40, 0, 0, 0, 32]);
        use d2_gs::monsters::{decode, MonsterPacket};
        for (run, mode) in [(false, 2u8), (true, 15)] {
            let (p, n) = decode(&monster_move(0x40, [10, 10], [16, 13], run)).unwrap().unwrap();
            assert_eq!(n, 16);
            let MonsterPacket::Move { action, position, steps_or_distance, .. } = p else { panic!("{p:?}") };
            assert_eq!((position.x, position.y, steps_or_distance), (16, 13, 6));
            assert!(d2_gs::monsters::modes_for_action(action, false).any(|m| m == mode), "action {action} is mode {mode}");
        }
    }
}
