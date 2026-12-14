use super::{ActorKey, BatchReplay, REMOTE_UNOWNED, catalog_registry, host_commands, jab_packet, mode};
use d2_gs::monsters::ServerUnitId;
use d2r_render::map_external_units::ExternalUnits;
use d2r_render::map_units::UnitMode;
use d2r_render::world_frame::{KindReady, WorldUnitCommand as C, WorldUnits};

const KEY: ActorKey = ActorKey {
    id: ServerUnitId(2),
    spawn: 1,
};
const A1: &str = "6b020000000bfb1534140000f8153114";
const REAIM: &str = "6b020000000bf5152e140000f8153114";
const STOP: &str = "6d02000000f815311480";
const LIFE: &str = "ab010200000040";

fn sync(r: &mut BatchReplay, ms: u64) -> Vec<C> {
    r.feed.sync(&r.world.monsters, ms);
    host_commands(r.feed.take_commands())
}

fn attacking() -> (BatchReplay, WorldUnits, u64, u64) {
    let mut r = BatchReplay::new();
    r.world.monsters = catalog_registry();
    jab_packet(&mut r, REMOTE_UNOWNED);
    jab_packet(&mut r, A1);
    let commands = sync(&mut r, 100);
    let [C::Spawn(unit), C::HirelingJab { revision: None, .. }] = commands.as_slice() else {
        panic!("{commands:?}")
    };
    assert_eq!((unit.monstats.as_str(), unit.monmode), ("act2hire", mode::ATTACK1));
    let (key, token) = (unit.key().unwrap(), unit.mode_token);
    let mut host = WorldUnits::default();
    assert_eq!(host.apply(commands, 1.).spawned, 1);
    (r, host, key, token)
}

fn attack_age(host: &WorldUnits, key: u64, now: f64) -> f32 {
    let mut staged = ExternalUnits::default();
    host.stage(now, &|_, _| KindReady::Ready, &|_, _| Some(0.), &mut staged);
    let drawn = staged.get(key).unwrap();
    assert_eq!(drawn.mode, UnitMode::Attack1);
    drawn.clip_t
}

#[test]
fn confirmed_reentry_restarts_across_sync_boundaries_and_within_one_ms() {
    for (publish_stop, ms) in [(false, 200), (true, 200), (false, 100)] {
        let (mut r, mut host, key, first) = attacking();
        jab_packet(&mut r, STOP);
        if publish_stop {
            r.feed.sync(&r.world.monsters, 150);
        }
        jab_packet(&mut r, A1);
        jab_packet(&mut r, LIFE); // The last update need not be the entry itself.
        let commands = sync(&mut r, ms);
        let modes: Vec<_> = commands
            .iter()
            .filter_map(|c| match c {
                C::Update(u) => Some((u.monmode, u.mode_token)),
                C::HirelingJab { revision: None, .. } => None,
                _ => panic!("{c:?}"),
            })
            .collect();
        assert_eq!(modes.len(), if publish_stop { 2 } else { 1 });
        if publish_stop {
            assert_eq!(modes[0], (mode::NEUTRAL, 150));
        }
        let &(last_mode, next) = modes.last().unwrap();
        assert_eq!(last_mode, mode::ATTACK1);
        assert_ne!(first, next);
        assert_eq!(r.feed.actors().get(KEY).unwrap().mode_started_ms, ms);
        assert!(host.apply(commands, 2.).refused.is_empty());
        assert_eq!(attack_age(&host, key, 2.125), 0.125);
        assert!(sync(&mut r, 300).is_empty());
    }
}

#[test]
fn duplicate_aim_life_and_unrelated_packets_keep_the_running_clock() {
    let (mut r, mut host, key, token) = attacking();
    let original_aim = r.feed.actors().get(KEY).unwrap().aim_direction.unwrap();
    for (i, packet) in [A1, REAIM, LIFE, "0c0102000000001040"].into_iter().enumerate() {
        jab_packet(&mut r, packet);
        let commands = sync(&mut r, 200 + i as u64);
        let C::Update(unit) = &commands[0] else {
            panic!("{commands:?}")
        };
        assert_eq!((unit.monmode, unit.mode_token), (mode::ATTACK1, token));
        let actor = r.feed.actors().get(KEY).unwrap();
        assert_eq!(actor.mode_started_ms, 100);
        if packet == REAIM {
            assert_ne!(actor.aim_direction.unwrap(), original_aim);
        }
        if packet == LIFE {
            assert_eq!(r.world.monsters.get(KEY.id).unwrap().life_message, Some(64));
        }
        assert!(host.apply(commands, 1.125 + i as f64 * 0.125).refused.is_empty());
    }
    assert_eq!(r.feed.actors().get(KEY).unwrap().life, 0.5);
    jab_packet(&mut r, "0a0202000000"); // Same id, object removal.
    jab_packet(&mut r, "ac350000001c00fc153b148013216800000000");
    let commands = sync(&mut r, 300);
    assert!(matches!(commands.as_slice(), [C::Spawn(u)] if u.server_id == 53));
    assert!(host.apply(commands, 1.625).refused.is_empty());
    assert_eq!(attack_age(&host, key, 1.75), 0.75);

    for packet in [A1, A1, REAIM, LIFE] {
        jab_packet(&mut r, packet);
    }
    let commands = sync(&mut r, 400);
    assert!(
        matches!(commands.as_slice(), [C::Update(u), C::HirelingJab { revision: None, .. }]
        if (u.monmode, u.mode_token) == (mode::ATTACK1, token))
    );
    assert!(host.apply(commands, 2.).refused.is_empty());
    assert_eq!(attack_age(&host, key, 2.125), 1.125);
}

#[test]
fn removal_and_reassignment_retire_the_previous_entry() {
    let (mut r, mut host, _, first) = attacking();
    jab_packet(&mut r, STOP);
    jab_packet(&mut r, A1);
    jab_packet(&mut r, "0a0102000000");
    jab_packet(&mut r, A1); // No live spawn.
    jab_packet(&mut r, "ac020000005201f8153114800e04"); // Revealed in A1.
    let commands = sync(&mut r, 200);
    let [
        C::Remove {
            server_id: 2,
            generation: 1,
        },
        C::Spawn(unit),
        C::HirelingJab { revision: None, .. },
    ] = commands.as_slice()
    else {
        panic!("{commands:?}")
    };
    assert!(r.feed.actors().get(KEY).is_none());
    assert_eq!((unit.generation, unit.monmode), (2, mode::ATTACK1));
    assert_ne!(unit.mode_token, first);
    let key = unit.key().unwrap();
    assert!(host.apply(commands, 2.).refused.is_empty());
    jab_packet(&mut r, A1);
    assert!(host.apply(sync(&mut r, 300), 2.25).refused.is_empty());
    assert_eq!(attack_age(&host, key, 2.375), 0.375);
    jab_packet(&mut r, "0a0102000000");
    assert_eq!(host.apply(sync(&mut r, 400), 2.5).removed, 1);
    assert!(host.is_empty());
}

#[test]
fn other_modes_and_other_classes_keep_the_sync_time_token() {
    let (mut r, _, _, _) = attacking();
    let a2 = "690200000011f81531140000";
    jab_packet(&mut r, a2);
    let commands = sync(&mut r, 200);
    let C::Update(unit) = &commands[0] else {
        panic!("{commands:?}")
    };
    assert_eq!(unit.monmode, mode::ATTACK2);
    let first = unit.mode_token;
    jab_packet(&mut r, STOP);
    jab_packet(&mut r, a2);
    let commands = sync(&mut r, 300);
    assert!(matches!(&commands[0], C::Update(u) if u.monmode == mode::ATTACK2 && u.mode_token != first));

    jab_packet(&mut r, STOP);
    let commands = sync(&mut r, 350);
    assert!(matches!(&commands[0], C::Update(u) if (u.monmode, u.mode_token) == (mode::NEUTRAL, 350)));

    jab_packet(&mut r, "ac020000001c00f8153114800e04"); // Same id, new Fallen spawn.
    let commands = sync(&mut r, 400);
    assert!(
        matches!(commands.as_slice(), [C::Remove { generation: 1, .. }, C::Spawn(u)]
        if (u.generation, u.monmode, u.mode_token) == (2, mode::ATTACK1, 400))
    );
    jab_packet(&mut r, STOP);
    jab_packet(&mut r, A1);
    let commands = sync(&mut r, 500);
    assert!(matches!(commands.as_slice(), [C::Update(u)] if (u.monmode, u.mode_token) == (mode::ATTACK1, 400)));
}
