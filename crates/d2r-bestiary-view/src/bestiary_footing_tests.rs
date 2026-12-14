use super::*;
use d2r_ui::{assets::{Assets, GameReader}, bestiary::{Bestiary, draw},
    text::Fonts, ui::{Input, Ui, UiState}};

#[test]
#[ignore = "requires installed Sanctuary geometry, Bestiary catalogue, and actor rigs"]
fn installed_sanctuary_footings_for_the_normal_picker() {
    let _game = d2r_assets::gamefiles::require();
    let root = PathBuf::from(std::env::var_os("D2R_ROOT").unwrap());
    let (star, floor) = crate::bestiary_chaos::compact_platform(&root).unwrap();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let mut fonts = Fonts::new(&assets).unwrap();
    let mut ui_state = UiState::default();
    let mut picker = Bestiary::default();
    picker.wait_loaded().unwrap();
    let limits = crate::scene::limits_dev();
    let no_receiver: Option<(&curse_target::Receiver, fn([f32; 3]) -> Result<curse_target::Placement, String>)> = None;
    let mut previous_failures = 0;
    for id in ["skmage_pois1", "skmage_cold1", "skmage_fire1", "skmage_ltng1", "skmage_fire5", "skmage_ltng5",
        "skmage_fire2", "skmage_ltng3", "skmage_pois4", "diablo"]
    {
        assert!(picker.select_by_name(id));
        let input = Input::default();
        let mut ui = Ui::new(&assets, &mut fonts, &input, &mut ui_state, 1920, 1080);
        draw(&mut ui, &mut picker, &[]);
        let view = picker.view().unwrap();
        assert_eq!(view.monstats_id, id);
        assert_eq!(view.mode, "NU");
        let actor = load_monster_preview(&root, &view.hd_dir, equipped_weapon(view.weapon.clone()),
            None, boss_appearance::Encounter::from_monstats(id), id == "zombie1", &limits).unwrap();
        let clip = actor.clip_aliases.get(&view.clip).unwrap_or(&view.clip);
        let feet = &actor.clouds[clip].feet;
        assert!(!feet.is_empty());
        let before = floor.support(star, feet);
        let samples: Vec<_> = feet.iter().map(|[x, z]| floor.height([star[0] + x, star[2] + z])).collect();
        let (site, receiver) = chaos_site(&floor, star, feet, no_receiver).unwrap();
        assert!(receiver.is_none());
        assert_eq!(floor.support(site, feet), Some(site[1]));
        let distance = (site[0] - star[0]).hypot(site[2] - star[2]);
        println!("Sanctuary {id} hd={} {clip}: center={before:?} center_samples={samples:?} chosen={site:?} distance={distance:.5}", view.hd_dir);
        if let Some(y) = before {
            assert_eq!(site, [star[0], y, star[2]]);
        } else {
            previous_failures += 1;
            // Independently try all nearer lattice positions than the chosen site.
            let rings = (distance / 0.25).ceil() as i32;
            for dx in -rings..=rings {
                for dz in -rings..=rings {
                    let [x, z] = [dx, dz].map(|n| n as f32 * 0.25);
                    if x.hypot(z) < distance - 0.0001 {
                        assert!(floor.support([star[0] + x, star[1], star[2] + z], feet).is_none());
                    }
                }
            }
        }
    }
    assert!(previous_failures > 0, "the installed actor regression must reproduce the old rejection");

    let shaman = load_preview_actor(&root, "fallenshaman1", None, None, &limits).unwrap();
    let clip = shaman.clip_aliases.get("attack2").map_or("attack2", String::as_str);
    let target = curse_target::Receiver::load(&root, &limits).unwrap();
    let direction = actor_forward(&shaman.world0).unwrap();
    let locate = |stance| target.place(stance, direction, 14.);
    let points: Vec<_> = target.points(locate(star).unwrap()).collect();
    let feet = &shaman.clouds[clip].feet;
    let (caster, target_site) = chaos_site(&floor, star, feet, Some((&target, locate))).unwrap();
    let target_site = target_site.unwrap().position;
    let target_feet = footprint(&points, locate(star).unwrap().position);
    assert_eq!(floor.support(caster, feet), Some(caster[1]));
    assert_eq!(floor.support(target_site, &target_feet), Some(target_site[1]));
    assert!(((target_site[0] - caster[0]).hypot(target_site[2] - caster[2]) - 14.).abs() < 0.001);
    println!("Sanctuary Shaman and Skeleton: caster={caster:?} target={target_site:?}");
}
