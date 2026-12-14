//! Convert offline confirmed combat results into the client handoff for the original miss effect.

use d2_gs::d2gs::WorldEvent;
use d2_gs::monsters::{ServerUnitId, UNIT_MONSTER, UnitRef};

const UNIT_PLAYER: u8 = 0;

/// One eligible failure addressed to a confirmed live monster spawn. The consumer owns the effect lookup and draw.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfirmedAttackMiss {
    pub attacker: UnitRef,
    pub target: UnitRef,
    /// The registry spawn number distinguishes a replacement monster reusing this server GUID.
    pub target_spawn: u32,
    /// Original packed hit class and element byte.
    pub hit_class: u8,
}

/// Sample the applied option, local identity and town state at receipt. `live_spawn` resolves the current
/// living monster's spawn number. The local offline slice supports monster targets. Unknown town state is held.
pub fn confirmed_local_miss(
    event: &WorldEvent,
    enabled: bool,
    local_player: Option<u32>,
    in_town: Option<bool>,
    live_spawn: impl FnOnce(ServerUnitId) -> Option<u32>,
) -> Option<ConfirmedAttackMiss> {
    let WorldEvent::CombatResult(result) = event else { return None };
    if !enabled || in_town != Some(false) || result.landed
        || result.attacker.unit_type != UNIT_PLAYER || local_player != Some(result.attacker.id.0)
        || result.target.unit_type != UNIT_MONSTER
    {
        return None;
    }
    Some(ConfirmedAttackMiss {
        attacker: result.attacker,
        target: result.target,
        target_spawn: live_spawn(result.target.id)?,
        hit_class: result.hit_class,
    })
}

#[cfg(test)]
mod tests {
    use d2_gs::area_state::{AreaState, TownLevels};
    use d2_gs::combat_results::decode_offline_world;

    use super::*;

    const LOCAL: u32 = 0x35;
    const TARGET: ServerUnitId = ServerUnitId(0x62);
    const PLAYER_MISS: [u8; 12] = [0xAD, 0x35, 0, 0, 0, 0x62, 0, 0, 0, 0x08, 0, 0xA6];

    fn event(bytes: &[u8]) -> WorldEvent {
        let (event, consumed) = decode_offline_world(bytes).unwrap().unwrap();
        assert_eq!(consumed, bytes.len());
        event
    }

    fn room(area: &mut AreaState, opcode: u8, x: u8, level: u8) {
        let WorldEvent::Room(room) = event(&[opcode, x, 0, 3, 0, level]) else { panic!("expected a room") };
        area.on_room(&room);
    }

    #[test]
    fn confirmed_miss_requires_the_local_player_and_a_living_monster_spawn() {
        let miss = event(&PLAYER_MISS);
        let lookup = |id| (id == TARGET).then_some(3);
        let wanted = ConfirmedAttackMiss {
            attacker: UnitRef { unit_type: 0, id: ServerUnitId(LOCAL) },
            target: UnitRef { unit_type: 1, id: TARGET },
            target_spawn: 3,
            hit_class: 0xA6,
        };
        assert_eq!(confirmed_local_miss(&miss, true, Some(LOCAL), Some(false), lookup), Some(wanted));
        assert_eq!(confirmed_local_miss(&miss, true, Some(LOCAL), Some(false), |_| Some(4)),
            Some(ConfirmedAttackMiss { target_spawn: 4, ..wanted }));
        assert_eq!(confirmed_local_miss(&miss, true, Some(LOCAL), Some(false), |_| None), None, "target gone or dead");
        let rejected = |_| panic!("an ineligible outcome must not resolve a target");
        assert_eq!(confirmed_local_miss(&miss, false, Some(LOCAL), Some(false), rejected), None, "off");
        assert_eq!(confirmed_local_miss(&miss, true, None, Some(false), rejected), None, "unassigned");
        assert_eq!(confirmed_local_miss(&miss, true, Some(LOCAL + 1), Some(false), rejected), None, "another player");
        for flags in [0x09, 0x00, 0x10, 0x48, 0xC8] {
            let mut frame = PLAYER_MISS;
            frame[9] = flags;
            assert_eq!(confirmed_local_miss(&event(&frame), true, Some(LOCAL), Some(false), rejected), None, "flags {flags:#04x}");
        }
        let mut frame = PLAYER_MISS;
        frame[9] |= 0x80;
        assert_eq!(confirmed_local_miss(&event(&frame), true, Some(LOCAL), Some(false), lookup), Some(wanted));
        assert_eq!(confirmed_local_miss(&WorldEvent::LoadComplete, true, Some(LOCAL), Some(false), rejected), None);
    }

    #[test]
    fn confirmed_miss_uses_the_room_set_and_town_table_after_travel() {
        let miss = event(&PLAYER_MISS);
        let towns = TownLevels::from_tables(b"town\n1\n40\n75\n103\n109\n",
            b"Name\tId\nTown A\t1\nTown B\t40\nTown C\t75\nTown D\t103\nTown E\t109\n").unwrap();
        let mut area = AreaState::new();
        let cue = |area: &AreaState, towns| confirmed_local_miss(&miss, true, Some(LOCAL), area.in_town(towns), |_| Some(1));
        for level in [1, 40, 75, 103, 109] {
            area.on_act_load(u16::from(level));
            assert_eq!(cue(&area, Some(&towns)), None, "room set cleared at act load");
            room(&mut area, 0x07, 1, level);
            assert_eq!(area.in_town(Some(&towns)), Some(true));
            assert_eq!(cue(&area, Some(&towns)), None, "town {level}");
        }
        room(&mut area, 0x07, 2, 110);
        assert_eq!(area.in_town(Some(&towns)), None, "mixed rooms are unknown");
        assert_eq!(cue(&area, Some(&towns)), None);
        room(&mut area, 0x08, 1, 109);
        assert_eq!(area.in_town(Some(&towns)), Some(false));
        assert!(cue(&area, Some(&towns)).is_some());
        assert_eq!(cue(&area, None), None, "town data unavailable");
    }
}
