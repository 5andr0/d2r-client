//! Exercise the installed Sacrifice action through the ordinary sound scheduler and pull mixer.
use super::*;
use d2r_render::{
    classes::{hero_classes, load_hero, paladin_starter},
    classfx::{class_plans, paladin_might::NormalAttack},
    corpse::LivingHandle,
    map_particles::castapi as api,
    map_player_hit as life,
    map_units::{D2Seed, UnitKind, with_units},
    weaponcast::MountedWeaponStats,
};

#[test]
#[ignore = "requires installed character, combat tables and original sound bank"]
fn paladin_sacrifice_skill_audio() {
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
    let starter = paladin_starter(&hero.equipment).unwrap();
    hero.actor
        .set_locomotion_clips(&starter.idle, &starter.run)
        .unwrap();
    let weapons = Tsv::parse(&read("data/global/excel/weapons.txt").unwrap());
    let row = weapons
        .rows
        .iter()
        .find(|r| Some(weapons.get(r, "code")) == starter.items.main_hand.as_deref())
        .unwrap();
    let number = |col| weapons.int(row, col) as i32;
    let weapon = MountedWeaponStats {
        code: weapons.get(row, "code").into(),
        family: starter.items.family.clone(),
        item_type: weapons.get(row, "type").into(),
        damage: [number("mindam"), number("maxdam")],
        str_bonus: number("StrBonus"),
        dex_bonus: number("DexBonus"),
        range_adder: number("rangeadder"),
    };
    class_plans(&read, true);
    life::note_tables_from(&read);
    life::with_player(7, |_| ()).unwrap();
    let hp = || life::player_life().unwrap().life256;
    let mut grid = b"BMCOL151".to_vec();
    grid.extend(64u32.to_le_bytes());
    grid.extend(64u32.to_le_bytes());
    grid.extend([0; 4096]);
    grid.extend([1; 4096]);
    let old_grid = api::collision();
    api::set_collision(Some(Arc::new(
        d2r_game::walkability::CollisionGrid::from_bmcol(&grid).unwrap(),
    )));
    let skills = String::from_utf8(read(t::SKILLS_TXT).unwrap()).unwrap();
    let missiles = String::from_utf8(read(t::MISSILES_TXT).unwrap()).unwrap();
    let table =
        d2r_render::map_monsters::damage_tables(&skills, &missiles, None, 1).unwrap();
    let target = with_units(|r| {
        r.set_damage_tables(Some(table), D2Seed::default());
        let mut kind = UnitKind::blank("zombie1", "zombie");
        kind.corpse.hostile = true;
        kind.hp_range = [500; 2];
        let k = r.add_kind(kind);
        let id = r.spawn(k, [51., 0., 51.], 0.);
        LivingHandle::from(r.unit(id).unwrap())
    });
    let enemy_hp = || with_units(|r| r.unit(target.id).unwrap().hp256);
    let mut audio = Audio::open(Kind::Pull).unwrap();
    let sound = audio.bank.row_named("paladin_sacrifice_hd").unwrap();
    assert!(sound.tracking && !sound.looped);
    let key = sound.paths().join("|");
    assert!(
        plan(&[], &[96])
            .unwrap()
            .files
            .iter()
            .any(|(k, _, looped)| k == &key && !looped)
    );
    let actor = &mut hero.actor;
    let origin = [49., 0., 51.];
    let mut strike = NormalAttack::default();
    let mut landed = false;
    for attempt in 0..8 {
        actor.set_player(origin, false, 1.);
        audio.tick(origin, 1.);
        monster_tests::HISTORY.lock().unwrap().clear();
        let start = audio.time;
        let before = (hp(), enemy_hp());
        assert!(strike.start_sacrifice(actor, target, weapon.clone()));
        assert_eq!(actor.action(), Some("1hs_attack1"));
        audio.sacrifice_start(strike.take_sacrifice_start_sound().unwrap());
        assert!(!strike.start_sacrifice(actor, target, weapon.clone()));
        assert!(strike.take_sacrifice_start_sound().is_none());
        let cues = || {
            monster_tests::HISTORY
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e.1 == "skill 96 stsound")
                .cloned()
                .collect::<Vec<_>>()
        };
        for dt in [0.239, 0.0011] {
            actor.set_player(origin, false, dt);
            strike.tick(Some(actor), Some(&weapon));
            audio.tick(origin, dt);
            assert_eq!((hp(), enemy_hp()), before);
            if dt == 0.239 {
                assert!(cues().is_empty());
            }
        }
        actor.set_player(origin, false, 0.04);
        strike.tick(Some(actor), Some(&weapon));
        audio.tick(origin, 0.04);
        audio.tick(origin, 0.01);
        let played = cues();
        assert_eq!(played.len(), 1);
        let (when, _, variant, gains) = &played[0];
        assert_eq!(variant, "paladin_sacrifice_hd");
        assert!((*when - start - 0.24).abs() < 0.001 && gains.is_some());
        let mut pcm = vec![0.; CAPTURE_RATE as usize];
        audio.mixer.lock().unwrap().render(&mut pcm, 2);
        assert!(pcm.iter().any(|v| v.abs() > 1e-6));
        landed |= hp() < before.0 && enemy_hp() < before.1;
        if landed && attempt >= 1 {
            break;
        }
    }
    assert!(landed);
    actor.set_player(origin, false, 1.);
    monster_tests::HISTORY.lock().unwrap().clear();
    with_units(|r| r.unit_mut(target.id).unwrap().pos = [120., 0., 120.]);
    assert!(!strike.start_sacrifice(actor, target, weapon));
    assert!(strike.take_sacrifice_start_sound().is_none());
    audio.tick(origin, 1.);
    assert!(
        !monster_tests::HISTORY
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.1 == "skill 96 stsound")
    );
    api::set_collision(old_grid);
}
