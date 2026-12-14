//! Exercise the actual shield action, registry event, receiver and device-free audio mixer together.
use super::*;
use d2r_render::{
    classes::{hero_classes, load_hero},
    classfx::{class_plans, paladin_might::NormalAttack},
    corpse::LivingHandle,
    map_particles::castapi as api,
    map_player_hit as player,
    map_units::{D2Seed, UnitKind, with_units},
    weaponcast::{
        Held, HeroEquipment, MountedWeaponStats, request_hero_equipment,
    },
};

#[test]
#[ignore = "requires installed character, combat tables and sound bank"]
fn paladin_smite_contact_mixer() {
    let _guard = monster_tests::serial();
    let game = std::path::PathBuf::from(std::env::var_os("D2R_PALADIN_GAME_FILES").unwrap());
    let installed = d2r_assets::gamefiles::init(game.parent().unwrap()).unwrap();
    let read = |p: &str| installed.read(p).map_err(|e| e.to_string());
    let mut source = d2r_assets::source::ExtractedFolder::new(&game).unwrap();
    let class = hero_classes(&mut source)
        .unwrap()
        .into_iter()
        .find(|c| c.code == "pal")
        .unwrap();
    let mut hero = load_hero(&mut source, &class).unwrap();
    let mut avatars = Avatars::load(&mut source).unwrap();
    avatars.switch(AvatarId::Sorceress);
    avatars.swap_hero(&mut hero);
    class_plans(&read, true);
    player::note_tables_from(&read);
    player::select_player_mana_class("Paladin");
    player::with_player(7, |_| ()).unwrap();
    let gear = HeroEquipment {
        main_hand: Some("ssd".into()),
        off_hand: Some("buc".into()),
        family: "1hs".into(),
    };
    request_hero_equipment("pal", Some(&gear));
    let root = std::path::PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
    let mut held = Held::load(&root).unwrap();
    held.tick(&mut avatars, 0.);
    let actor = avatars.active_actor_mut();
    assert_eq!(
        actor.equipment_layer.as_ref().unwrap().clip,
        "1hs_shield_additive"
    );
    let weapons = Tsv::parse(&read("data/global/excel/weapons.txt").unwrap());
    let row = weapons
        .rows
        .iter()
        .find(|r| weapons.get(r, "code") == "ssd")
        .unwrap();
    let number = |col| weapons.int(row, col) as i32;
    let weapon = MountedWeaponStats {
        code: "ssd".into(),
        family: gear.family,
        item_type: weapons.get(row, "type").into(),
        damage: [number("mindam"), number("maxdam")],
        str_bonus: number("StrBonus"),
        dex_bonus: number("DexBonus"),
        range_adder: number("rangeadder"),
    };
    let mut grid = b"BMCOL151".to_vec();
    grid.extend(64u32.to_le_bytes());
    grid.extend(64u32.to_le_bytes());
    grid.extend([0; 4096]);
    grid.extend([1; 4096]);
    let previous_grid = api::collision();
    api::set_collision(Some(Arc::new(
        d2r_game::walkability::CollisionGrid::from_bmcol(&grid).unwrap(),
    )));
    let skills = String::from_utf8(read(t::SKILLS_TXT).unwrap()).unwrap();
    let missiles = String::from_utf8(read(t::MISSILES_TXT).unwrap()).unwrap();
    let table =
        d2r_render::map_monsters::damage_tables(&skills, &missiles, None, 1).unwrap();
    let monstats = Tsv::parse(&read(t::MONSTATS_TXT).unwrap());
    let velocity = |name| {
        let row = monstats
            .rows
            .iter()
            .find(|r| monstats.get(r, "Id") == name)
            .unwrap();
        monstats.int(row, "Velocity") as f32
    };
    let (kind, boss) = with_units(|r| {
        r.set_damage_tables(Some(table), D2Seed::default());
        let mut kind = UnitKind::blank("doomknight1", "doomknight");
        kind.velocity = velocity("doomknight1");
        assert!(kind.velocity > 0.);
        kind.corpse.hostile = true;
        kind.hp_range = [900; 2];
        let mut boss = UnitKind::blank("duriel", "duriel");
        boss.velocity = velocity("duriel");
        boss.corpse.hostile = true;
        boss.boss = true;
        boss.hp_range = kind.hp_range;
        (r.add_kind(kind), r.add_kind(boss))
    });
    let origin = [49., 0., 51.];
    let mut audio = Audio::open(Kind::Pull).unwrap();
    let preload = plan(&[], &[97]).unwrap();
    for (group, count) in [("impact_blade_swing_1", 6), ("impact_stun_1", 3)] {
        let resolved = audio.bank.resolve(group).unwrap();
        assert_eq!(resolved.count, count);
        for row in &audio.bank.rows[resolved.base..resolved.base + count] {
            let key = row.paths().join("|");
            assert!(
                preload
                    .files
                    .iter()
                    .any(|(k, _, looped)| k == &key && !looped),
                "missing {}",
                row.sound
            );
        }
    }
    let mut strike = NormalAttack::default();
    let mut pcm = vec![0.; CAPTURE_RATE as usize * 2];
    for (case, expected) in [
        ("surviving receiver", 2),
        ("lethal receiver", 2),
        ("soft boss hit", 0),
        ("lost target", 0),
    ] {
        let target = with_units(|r| {
            let receiver = if case == "soft boss hit" { boss } else { kind };
            let id = r.spawn(receiver, [51., 0., 51.], 0.);
            let unit = r.unit_mut(id).unwrap();
            if case == "lethal receiver" {
                unit.hp = 1;
                unit.hp256 = 256;
            }
            LivingHandle::from(&*unit)
        });
        actor.set_player(origin, false, 1.);
        audio.tick(origin, 1.);
        monster_tests::HISTORY.lock().unwrap().clear();
        let start = audio.time;
        assert!(strike.start_smite(actor, target, weapon.clone()));
        audio.smite_start(strike.take_smite_start_sound().unwrap());
        assert!(strike.take_smite_start_sound().is_none());
        if case == "lost target" {
            with_units(|r| r.unit_mut(target.id).unwrap().pos = [120., 0., 120.]);
        }
        for dt in [0.239, 0.0011, 0.04] {
            actor.set_player(origin, false, dt);
            strike.tick(Some(actor), Some(&weapon));
            if case == "surviving receiver" && !strike.pending() {
                // Another physical event arrives before audio gets the first one.
                with_units(|r| {
                    r.damage(target.id, 1, "Attack", None);
                    assert_ne!(r.unit(target.id).unwrap().last_hit_class, Some(0x65));
                });
            }
            audio.tick(origin, dt);
        }
        strike.tick(Some(actor), Some(&weapon));
        audio.tick(origin, 0.01);
        let history = monster_tests::HISTORY.lock().unwrap().clone();
        let starts: Vec<_> = history
            .iter()
            .filter(|(_, e, _, _)| e == "skill 97 stsound")
            .collect();
        assert_eq!(starts.len(), 1, "{case} {history:?}");
        assert!((starts[0].0 - start - 0.24).abs() < 0.001);
        let impacts: Vec<_> = history
            .iter()
            .filter(|(_, e, _, _)| e.contains("impact (hit class 0x65"))
            .collect();
        assert_eq!(impacts.len(), expected, "{case} {history:?}");
        with_units(|r| {
            let unit = r.unit(target.id).unwrap();
            match case {
                "soft boss hit" => {
                    assert!(unit.hp < 900 && unit.hp > 0 && !r.is_stunned(target.id))
                }
                "lost target" => assert_eq!(unit.hp, 900),
                "lethal receiver" => assert_eq!(unit.hp, 0),
                _ => assert!(unit.hp < 900 && unit.hp > 0),
            }
        });
        if expected != 0 {
            let mode = if case == "lethal receiver" {
                "death"
            } else {
                "get-hit"
            };
            for (index, group) in [(341, "impact_blade_swing"), (382, "impact_stun")] {
                let cue = impacts
                    .iter()
                    .find(|(_, e, _, _)| {
                        e == &format!(
                            "unit {} {mode} impact (hit class 0x65, id {index})",
                            target.id
                        )
                    })
                    .unwrap();
                assert!((cue.0 - start - 0.28).abs() < 0.001);
                assert!(cue.2.starts_with(group) && cue.2.contains("_hd"));
                assert!(!audio.bank.row_named(&cue.2).unwrap().looped);
            }
        }
        audio.mixer.lock().unwrap().render(&mut pcm, 2);
        assert!(pcm.iter().any(|x| x.abs() > 1e-6));
        println!(
            "Smite {case}: start at {:.3}, contacts {impacts:?}",
            starts[0].0 - start
        );
    }
    api::set_collision(previous_grid);
    request_hero_equipment("sor", None);
}
