//! Installed Combatant Dead declarations and Bestiary request lifetime. A timed placement
//! does not establish that the dispatcher fired it. Closing the picker releases its request,
//! but only a live corpse trace can establish what happens to attached effect instances.

use d2r_bestiary_view::bestiary_view::{
    clipfx_seam::timed_placements, monster_fx_seam::picker,
};
use d2r_animation::{decode::read_animation, pose_original};
use d2r_assets::{gamefiles, gr2::Reader, skeleton::read_skeleton};
use d2r_ui::{
    assets::{Assets, GameReader},
    bestiary::{Bestiary, draw},
    text::Fonts,
    ui::{Input, Ui, UiState},
};
use serde_json::Value;

const ACTOR: &str = "act5barb1";
const BASE: &str = "data/hd/character/enemy/act5barb1";
const POOL: &str =
    "data/hd/vfx/particles/character/enemy/act5barb1/vfx_act5barb1_death_pool.particles";

fn param<'a>(event: &'a Value, name: &str) -> &'a Value {
    let params = event["eventParams"].as_array().unwrap();
    let entry = params
        .iter()
        .find(|p| p["parameterName"] == name)
        .unwrap_or_else(|| panic!("missing {name}: {event}"));
    &entry["value"]
}

#[test]
fn installed_be6_combatant_dead_markers() {
    let game = gamefiles::require();
    let path = format!("{BASE}/animation/combined.timelines");
    let timeline: Value = serde_json::from_slice(&game.read(&path).unwrap()).unwrap();
    let events = timeline["timelines"]["dead"]["animationEvents"]
        .as_array()
        .unwrap();
    let pool: Vec<_> = events
        .iter()
        .filter(|e| {
            e["type"] == "SpawnVFX"
                && param(e, "filename")
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(POOL))
        })
        .collect();
    assert_eq!(pool.len(), 2);
    assert!(!game.read(POOL).unwrap().is_empty());

    let bytes = game
        .read(&format!("{BASE}/animation/combined.animations"))
        .unwrap();
    let dead = read_animation(&mut Reader::new(&bytes).unwrap(), "dead").unwrap();
    let rig = game
        .read(&format!("{BASE}/skeleton/{ACTOR}.skeleton"))
        .unwrap();
    let skeleton = read_skeleton(&mut Reader::new(&rig).unwrap()).unwrap();
    let socket = skeleton
        .bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case("spine_02"))
        .expect("Dead pool socket");
    let start = pose_original(&skeleton, &dead, 0.).unwrap().world[socket];
    let end = pose_original(&skeleton, &dead, dead.duration)
        .unwrap()
        .world[socket];
    for axis in 12..15 {
        assert!(
            (start[axis] - end[axis]).abs() < 1e-5,
            "Dead pool socket moved: {start:?} -> {end:?}"
        );
    }

    // Keep source order so the late declaration cannot be lost to clip-end filtering or
    // deduplication by program and socket. Only the asset exposes the attachment flags.
    let placements = timed_placements(&path, &timeline, "dead");
    let placed: Vec<_> = placements.iter().filter(|p| p.program == POOL).collect();
    assert_eq!(placed.len(), pool.len(), "{placements:?}");
    for (event, placement) in pool.iter().zip(&placed) {
        assert_eq!(param(event, "attachToEntity").as_bool(), Some(true));
        assert_eq!(param(event, "attachToDeadBody").as_bool(), Some(true));
        assert_eq!(param(event, "hardKillOnTimeout").as_bool(), Some(false));
        assert_eq!(event["duration"].as_f64(), Some(0.));
        assert_eq!(param(event, "boneName").as_str(), Some("spine_02"));
        assert_eq!(placement.bone, "spine_02");
        assert!(!placement.detached);
        assert_eq!(
            placement.time,
            f64::from(event["eventTimestamp"].as_f64().unwrap() as f32)
        );
    }
    assert_eq!(placed[1].time, 0.);
    assert!((placed[0].time - 2. / 3.).abs() < 1e-6, "{placed:?}");
    assert!(
        f64::from(dead.duration) < placed[0].time,
        "late marker now inside Dead clip"
    );
    println!(
        "BE6_DEAD actor={ACTOR} clip_s={} declarations={placed:?} dispatch=unobserved",
        dead.duration
    );
}

#[test]
fn installed_be6_combatant_dead_preview_request() {
    gamefiles::require();
    let mut picker = picker().unwrap();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let mut fonts = Fonts::new(&assets).unwrap();
    let mut state = UiState::default();
    let input = Input {
        dt: 1. / 60.,
        ..Default::default()
    };
    let mut frame = |picker: &mut Bestiary, mode: &str, clip: &str| {
        draw(
            &mut Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080),
            picker,
            &[],
        );
        let view = picker.view().expect("Combatant preview");
        assert_eq!(view.monstats_id, ACTOR);
        assert_eq!(view.hd_dir, ACTOR);
        assert_eq!(view.mode, mode);
        assert_eq!(view.clip, clip);
        assert!(view.selected_skill.is_none());
        assert_eq!(view.serial, picker.preview_serial());
        (view.serial, state.time)
    };

    assert!(picker.select_by_name(ACTOR));
    assert!(picker.pick_anim("DT"));
    let (death, _) = frame(&mut picker, "DT", "death");
    assert!(picker.pick_anim("DD"));
    let (dead, entered) = frame(&mut picker, "DD", "dead");
    assert_ne!(death, dead);
    let mut elapsed = 0.;
    for tick in 1..=45 {
        let (serial, now) = frame(&mut picker, "DD", "dead");
        assert_eq!(serial, dead, "Dead request replaced on tick {tick}");
        elapsed = now - entered;
        assert!(
            (elapsed - f64::from(tick) / 60.).abs() < 1e-6,
            "tick {tick}: {elapsed}"
        );
    }
    assert!(elapsed > 0.70);
    picker.close();
    assert!(picker.preview_request().is_none());
    println!(
        "BE6_DEAD actor={ACTOR} serial={dead} ui_s={elapsed} request_closed=true corpse_release=unobserved"
    );
}
