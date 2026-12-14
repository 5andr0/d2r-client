use super::{BatchReplay, MonsterRegistry, UNIT_MONSTER, WorldFeed, hireling_pet, host_commands, mode};
use d2_gs::d2gs_messages::{ServerMessage, s2c};
use d2_gs::monsters::ServerUnitId;
use d2_gs::skill_casts::CastPacket;
use d2r_assets::monster_catalog::{self as cat, MonsterCatalog, MonsterFiles};
use d2r_render::map_external_units::ExternalUnits;
use d2r_render::map_units::UnitMode as Mode;
use d2r_render::world_frame::{KindReady, WorldUnit, WorldUnitCommand as C, WorldUnits};
use std::sync::Arc;

type Kind = (u16, &'static str);
const GUARD: Kind = (338, "act2hire");
const HIRELINGS: [Kind; 5] = [
    (271, "roguehire"),
    GUARD,
    (359, "act3hire"),
    (560, "act5hire1"),
    (561, "act5hire2"),
];
const FALLEN: Kind = (19, "fallen1");
const ACTOR: u32 = 2;
const EAST: u32 = 3;
const WEST: u32 = 4;
const ATTACKS: [(u8, Mode); 2] = [(mode::ATTACK1, Mode::Attack1), (mode::ATTACK2, Mode::Attack2)];

// Only the class lookup and drawable entity paths are needed for these CPU replays.
struct Classes;

impl MonsterFiles for Classes {
    fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
        let rows = HIRELINGS.into_iter().chain([FALLEN]);
        match rel {
            cat::MONSTATS => {
                let mut table = String::from("Id\t*hcIdx\tenabled\n");
                for (id, name) in rows {
                    table.push_str(&format!("{name}\t{id}\t1\n"));
                }
                Ok(table.into_bytes())
            }
            cat::HD_MONSTERS => {
                let names: serde_json::Value = rows.map(|(_, name)| (name, name)).collect();
                Ok(names.to_string().into_bytes())
            }
            _ => Err(rel.to_owned()),
        }
    }

    fn contains(&self, rel: &str) -> bool {
        HIRELINGS
            .into_iter()
            .chain([FALLEN])
            .any(|(_, name)| rel == cat::entity_path(cat::EntityFolder::Enemy, name))
    }
}

fn spawn(r: &mut BatchReplay, unit_id: u32, class_id: u16, x: u16, initial_mode: u8) {
    r.bytes(
        &ServerMessage::AssignNpc(s2c::AssignNpc {
            unit_id,
            class_id,
            x,
            y: 5100,
            life: 128,
            bits: vec![initial_mode],
        })
        .encode(),
    );
}

fn attack(r: &mut BatchReplay, attack_mode: u8, target_id: u32) {
    let message = match attack_mode {
        mode::ATTACK1 => 10,
        mode::ATTACK2 => 16,
        _ => unreachable!(),
    };
    r.bytes(
        &ServerMessage::NpcAttack(s2c::NpcAttack {
            unit_id: ACTOR,
            message,
            target_type: UNIT_MONSTER,
            target_id,
            x: 5000,
            y: 5100,
            life: 0,
        })
        .encode(),
    );
}

fn stop(r: &mut BatchReplay) {
    r.bytes(
        &ServerMessage::NpcStop(s2c::NpcStop {
            unit_id: ACTOR,
            x: 5000,
            y: 5100,
            life: 128,
        })
        .encode(),
    );
}

fn life(r: &mut BatchReplay) {
    r.bytes(&d2_gs::d2gs_send::health_update(UNIT_MONSTER, ACTOR, 64));
    assert_eq!(
        r.world.monsters.get(ServerUnitId(ACTOR)).unwrap().life_message,
        Some(64)
    );
}

fn sync(r: &mut BatchReplay, ms: u64) -> Vec<C> {
    r.feed.sync(&r.world.monsters, ms);
    host_commands(r.feed.take_commands())
}

// Reuse the world's installed item tables across cases, starting each with a fresh monster feed.
fn attacking(r: &mut BatchReplay, (class, name): Kind, attack_mode: u8) -> (WorldUnits, WorldUnit) {
    r.feed = WorldFeed::new();
    r.tick = 0;
    r.world.pets = d2_gs::hirelings::PetSession::new();
    r.world.monsters = MonsterRegistry::new(Some(Arc::new(MonsterCatalog::load(&Classes, cat::DEFAULT_LANGUAGE))));
    spawn(r, ACTOR, class, 5000, mode::NEUTRAL);
    spawn(r, EAST, FALLEN.0, 5003, mode::NEUTRAL);
    spawn(r, WEST, FALLEN.0, 4997, mode::NEUTRAL);
    attack(r, attack_mode, EAST);
    let commands = sync(r, 100);
    let C::Spawn(unit) = &commands[0] else {
        panic!("{commands:?}")
    };
    assert_eq!(
        (unit.server_id, unit.monstats.as_str(), unit.monmode),
        (ACTOR, name, attack_mode)
    );
    let first = unit.clone();
    let mut host = WorldUnits::default();
    let result = host.apply(commands, 1.);
    assert_eq!(result.spawned, 3);
    assert!(result.refused.is_empty());
    (host, first)
}

// Each drain supplies just the latest pose. The host can consume two drains at different
// frame times even when both were published in the same millisecond.
fn update(r: &mut BatchReplay, host: &mut WorldUnits, ms: u64, now: f64) -> (WorldUnit, Option<u64>) {
    let commands = sync(r, ms);
    let (unit, jab) = match commands.as_slice() {
        [C::Update(u)] if u.monstats != GUARD.1 => (u.clone(), None),
        [
            C::Update(u),
            C::HirelingJab {
                server_id: ACTOR,
                generation,
                revision,
            },
        ] if u.monstats == GUARD.1 && u.generation == *generation => (u.clone(), *revision),
        _ => panic!("{commands:?}"),
    };
    assert_eq!(unit.server_id, ACTOR);
    assert!(host.apply(commands, now).refused.is_empty());
    (unit, jab)
}

fn stage(host: &WorldUnits, now: f64) -> ExternalUnits {
    let mut staged = ExternalUnits::default();
    host.stage(now, &|_, _| KindReady::Ready, &|_, _| Some(0.), &mut staged);
    staged
}

fn check_clock(host: &WorldUnits, unit: &WorldUnit, now: f64, expected: Mode, age: f32) {
    let staged = stage(host, now);
    let pose = staged.get(unit.key().unwrap()).unwrap();
    assert_eq!((pose.mode, pose.clip_t), (expected, age), "{}", unit.monstats);
}

#[test]
fn retarget_and_life_keep_the_current_swing() {
    let mut r = BatchReplay::new();
    for kind in HIRELINGS {
        for (m, drawn) in ATTACKS {
            let (mut host, first) = attacking(&mut r, kind, m);
            attack(&mut r, m, WEST);
            let (turned, _) = update(&mut r, &mut host, 130, 1.03125);
            assert_ne!(turned.facing.unwrap(), first.facing.unwrap());
            assert_eq!((turned.monmode, turned.mode_token), (m, first.mode_token), "{kind:?}");
            check_clock(&host, &first, 1.0625, drawn, 0.0625);

            life(&mut r);
            let (refresh, _) = update(&mut r, &mut host, 190, 1.09375);
            assert_eq!((refresh.monmode, refresh.mode_token), (m, first.mode_token), "{kind:?}");
            assert_eq!(refresh.facing, turned.facing);
            check_clock(&host, &first, 1.125, drawn, 0.125);
        }
    }
}

#[test]
fn stop_then_same_attack_in_one_drain_restarts_immediately() {
    let mut r = BatchReplay::new();
    for kind in HIRELINGS {
        for (m, drawn) in ATTACKS {
            for ms in [100, 160] {
                let (mut host, first) = attacking(&mut r, kind, m);
                // BatchReplay advances its receipt clock before each event. Deliver the entire
                // burst at one tick, including the first attack when both syncs are at 100.
                let before = if ms == 100 { r.tick - 1 } else { ms - 1 };
                r.tick = before;
                stop(&mut r);
                r.tick = before;
                attack(&mut r, m, EAST);
                r.tick = before;
                life(&mut r);
                let (next, jab) = update(&mut r, &mut host, ms, 1.0625);
                assert_eq!((next.monmode, jab), (m, None));
                assert_ne!(next.mode_token, first.mode_token, "{kind:?} {drawn:?} at {ms}");
                check_clock(&host, &first, 1.0625, drawn, 0.);
                assert!(sync(&mut r, 2100).is_empty());
                check_clock(&host, &first, 3., drawn, 1.9375);
            }
        }
    }
}

#[test]
fn different_attack_and_stop_interrupt_before_the_clip_ends() {
    let mut r = BatchReplay::new();
    for kind in HIRELINGS {
        let (mut host, first) = attacking(&mut r, kind, mode::ATTACK1);
        attack(&mut r, mode::ATTACK2, WEST);
        let (second, _) = update(&mut r, &mut host, 100, 1.03125);
        assert_eq!(second.monmode, mode::ATTACK2);
        assert_ne!(second.mode_token, first.mode_token, "{kind:?}");
        check_clock(&host, &first, 1.03125, Mode::Attack2, 0.);

        attack(&mut r, mode::ATTACK1, EAST);
        attack(&mut r, mode::ATTACK2, WEST);
        let (again, _) = update(&mut r, &mut host, 145, 1.046875);
        assert_eq!(again.monmode, mode::ATTACK2);
        assert_ne!(again.mode_token, second.mode_token, "{kind:?}");
        check_clock(&host, &first, 1.046875, Mode::Attack2, 0.);

        stop(&mut r);
        let (idle, _) = update(&mut r, &mut host, 160, 1.0625);
        assert_eq!((idle.monmode, idle.mode_token), (mode::NEUTRAL, 160));
        check_clock(&host, &first, 1.0625, Mode::Neutral, 0.);
        assert!(sync(&mut r, 2100).is_empty());
        check_clock(&host, &first, 3., Mode::Neutral, 1.9375);
    }
}

#[test]
fn reused_id_starts_a_fresh_swing_and_retires_the_old_generation() {
    let mut r = BatchReplay::new();
    for kind in HIRELINGS {
        let (mut host, first) = attacking(&mut r, kind, mode::ATTACK2);
        stop(&mut r);
        attack(&mut r, mode::ATTACK2, WEST);
        r.bytes(
            &ServerMessage::RemoveUnit(s2c::RemoveUnit {
                unit_type: UNIT_MONSTER,
                unit_id: ACTOR,
            })
            .encode(),
        );
        spawn(&mut r, ACTOR, kind.0, 5000, mode::ATTACK2);
        let commands = sync(&mut r, 100);
        let [
            C::Remove {
                server_id: ACTOR,
                generation: 1,
            },
            C::Spawn(next),
            ..,
        ] = commands.as_slice()
        else {
            panic!("{commands:?}")
        };
        assert_eq!(
            (next.server_id, next.generation, next.monmode),
            (ACTOR, 2, mode::ATTACK2)
        );
        assert_ne!(next.mode_token, first.mode_token, "{kind:?}");
        let token = next.mode_token;
        assert!(host.apply(commands, 1.0625).refused.is_empty());
        assert!(stage(&host, 1.0625).get(first.key().unwrap()).is_none());
        attack(&mut r, mode::ATTACK2, EAST);
        let (current, _) = update(&mut r, &mut host, 190, 1.09375);
        assert_eq!((current.generation, current.mode_token), (2, token));
        check_clock(&host, &current, 1.125, Mode::Attack2, 0.0625);
    }
}

#[test]
fn fallen_keep_the_sync_clock_across_an_unpublished_stop() {
    let mut r = BatchReplay::new();
    for (m, drawn) in ATTACKS {
        let (mut host, first) = attacking(&mut r, FALLEN, m);
        stop(&mut r);
        attack(&mut r, m, WEST);
        let (next, _) = update(&mut r, &mut host, 160, 1.0625);
        assert_eq!((first.mode_token, next.mode_token), (100, 100));
        check_clock(&host, &first, 1.125, drawn, 0.125);
    }
}

fn jab(r: &mut BatchReplay, queued: bool) {
    r.bytes(
        &CastPacket::OnUnit {
            queued,
            unit_type: UNIT_MONSTER,
            unit_id: ACTOR,
            skill: 10,
            level: 1,
            target_type: UNIT_MONSTER,
            target_id: EAST,
            item_effect: 0,
        }
        .encode(),
    );
}

#[test]
fn confirmed_jab_restarts_on_recast_and_queued_jab_never_plays() {
    let mut r = BatchReplay::new();
    let (mut host, first) = attacking(&mut r, GUARD, mode::ATTACK1);
    r.apply(hireling_pet(true, 7, ACTOR));
    jab(&mut r, true);
    assert!(sync(&mut r, 120).is_empty());
    check_clock(&host, &first, 1.03125, Mode::Attack1, 0.03125);
    jab(&mut r, false);
    let (_, cast) = update(&mut r, &mut host, 160, 1.0625);
    let cast = cast.expect("confirmed Jab");
    check_clock(&host, &first, 1.09375, Mode::HirelingJab, 0.03125);
    jab(&mut r, true);
    life(&mut r);
    let (_, held) = update(&mut r, &mut host, 160, 1.09375);
    assert_eq!(held, Some(cast));
    check_clock(&host, &first, 1.125, Mode::HirelingJab, 0.0625);
    jab(&mut r, false);
    let (_, recast) = update(&mut r, &mut host, 160, 1.125);
    assert_ne!(recast.expect("second Jab"), cast);
    check_clock(&host, &first, 1.125, Mode::HirelingJab, 0.);
    attack(&mut r, mode::ATTACK1, WEST);
    let (_, ended) = update(&mut r, &mut host, 250, 1.15625);
    assert_eq!(ended, None);
    check_clock(&host, &first, 1.15625, Mode::Attack1, 0.);
    assert!(sync(&mut r, 2100).is_empty());
    check_clock(&host, &first, 3., Mode::Attack1, 1.84375);
}

#[test]
fn only_accepted_jab_breaks_attack_continuity_between_syncs() {
    let mut r = BatchReplay::new();
    for (owned, queued) in [(true, false), (true, true), (false, false)] {
        let (mut host, first) = attacking(&mut r, GUARD, mode::ATTACK1);
        if owned {
            r.apply(hireling_pet(true, 7, ACTOR));
        }
        jab(&mut r, queued);
        attack(&mut r, mode::ATTACK1, EAST);
        let (next, receipt) = update(&mut r, &mut host, 100, 1.0625);
        let interrupted = owned && !queued;
        assert_eq!((next.monmode, receipt), (mode::ATTACK1, None));
        assert_eq!(
            next.mode_token != first.mode_token,
            interrupted,
            "owned={owned} queued={queued}"
        );
        check_clock(
            &host,
            &first,
            1.125,
            Mode::Attack1,
            if interrupted { 0.0625 } else { 0.125 },
        );
        assert!(sync(&mut r, 2100).is_empty());
    }
}

#[test]
fn native_hireling_speeds_scale_rendered_attack_jab_and_cast_while_classic_stays_1x() {
    use crate::monsters::HirelingBaseSpeeds;
    use crate::resistance_feed::ResistanceFeed;
    use crate::wire::Wire;
    use d2_gs::d2gs::{WorldEvent, decode_world_typed};
    use d2_gs::d2r::{ALL_CAPABILITIES, Event, HIRELING_SPEEDS};
    use d2_gs::unit_states::{StateMessage, StateStat};

    const SPEED_ISC: &str = "Stat\t*ID\tSigned\tSend Bits\tSend Param Bits\tValShift\top\top param\top base\top stat1\top stat2\top stat3\n\
                             attackrate\t68\t1\t10\t\t0\t\t\t\t\t\t\n\
                             item_fasterattackrate\t93\t1\t9\t\t0\t\t\t\t\t\t\n\
                             item_fastercastrate\t105\t1\t9\t\t0\t\t\t\t\t\t\n";

    // Classic attack emits no AnimRates command and runs at 1.0x.
    let mut r = BatchReplay::new();
    let (mut host, first) = attacking(&mut r, GUARD, mode::ATTACK1);
    check_clock(&host, &first, 1.2, Mode::Attack1, 0.2);

    // Native D2R session applies Event::HirelingSpeeds + Fanaticism buff (+30 stat 68) through Wire -> WorldFeed -> WorldUnits.
    r.world.resistance = ResistanceFeed::parse(SPEED_ISC).unwrap();
    let mut wire = Wire::new();
    let speeds_raw = Event::HirelingSpeeds {
        unit_id: ACTOR,
        attack_rate: 110,
        ias: 45,
        fcr: 86,
    }
    .encode()
    .unwrap();
    wire.session_step_native(
        &mut r.world,
        &WorldEvent::Other(HIRELING_SPEEDS),
        &speeds_raw,
        150,
        ALL_CAPABILITIES,
    );
    let fanat_raw = StateMessage::Set {
        unit_type: UNIT_MONSTER,
        unit_id: ACTOR,
        state: 49,
        stats: vec![StateStat { stat: 68, param: 0, value: 8 }],
    }
    .to_server_message(|s| r.world.resistance.send_width(s))
    .unwrap()
    .encode();
    let (ev, _) = decode_world_typed(&fanat_raw).unwrap().unwrap();
    r.world.apply(&ev);
    wire.session_step_native(&mut r.world, &ev, &fanat_raw, 160, ALL_CAPABILITIES);
    // 110 + 8 + dim(45)=32 = 150% attack rate; 100 + dim(86)=50 = 150% cast rate.
    assert_eq!(
        r.world.monsters.get(ServerUnitId(ACTOR)).unwrap().hireling_base_speeds,
        Some(HirelingBaseSpeeds { attack_rate: 110, ias: 45, fcr: 86 })
    );
    let commands = sync(&mut r, 160);
    assert!(
        commands.iter().any(|c| matches!(
            c,
            C::AnimRates {
                server_id: ACTOR,
                generation: 1,
                attack_rate_pct: Some(150),
                cast_rate_pct: Some(150),
            }
        )),
        "expected AnimRates in {commands:?}"
    );
    assert!(host.apply(commands, 1.2).refused.is_empty());
    // Prior 0.2s elapsed at 1.0x + next 0.2s at 1.5x = 0.5s (continuous, no jump).
    check_clock(&host, &first, 1.4, Mode::Attack1, 0.5);

    // Fresh Jab swing starts at 0.0 and runs at 1.5x.
    r.apply(hireling_pet(true, 7, ACTOR));
    jab(&mut r, false);
    let jab_cmds = sync(&mut r, 200);
    assert!(host.apply(jab_cmds, 2.0).refused.is_empty());
    check_clock(&host, &first, 2.2, Mode::HirelingJab, 0.3);

    // Iron Wolf cast (SC = 7) scales with cast_rate_pct (150%).
    let (mut wolf_host, wolf_first) = attacking(&mut r, (359, "act3hire"), mode::ATTACK1);
    r.world.resistance = ResistanceFeed::parse(SPEED_ISC).unwrap();
    let mut wolf_wire = Wire::new();
    let wolf_speeds = Event::HirelingSpeeds {
        unit_id: ACTOR,
        attack_rate: 100,
        ias: 0,
        fcr: 86,
    }
    .encode()
    .unwrap();
    wolf_wire.session_step_native(
        &mut r.world,
        &WorldEvent::Other(HIRELING_SPEEDS),
        &wolf_speeds,
        150,
        ALL_CAPABILITIES,
    );
    r.bytes(
        &CastPacket::OnUnit {
            queued: false,
            unit_type: UNIT_MONSTER,
            unit_id: ACTOR,
            skill: 38, // Charged Bolt -> SC
            level: 1,
            target_type: UNIT_MONSTER,
            target_id: EAST,
            item_effect: 0,
        }
        .encode(),
    );
    let wolf_cmds = sync(&mut r, 200);
    assert!(wolf_host.apply(wolf_cmds, 2.0).refused.is_empty());
    check_clock(&wolf_host, &wolf_first, 2.4, Mode::Cast, 0.6);
}
