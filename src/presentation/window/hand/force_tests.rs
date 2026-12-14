use super::*;
use super::super::{GameKeys, move_input};
use d2r_ui::bindings::Input;

#[test]
fn force_selectors_keep_the_ordinary_click_and_skip_missing_walls() {
    let s = parse("force:2.2:90:0.3,up:1,char:0.5,forcenpc:40:244,lnpcc:8:244,forcewall:2,click:1:0,hold:1:90,wall:2,tonpc:40:244").unwrap();
    assert_eq!((s[0].kind, s[0].radius), (s[7].kind, 0.3));
    assert_eq!(s[3].kind, s[9].kind);
    assert_eq!(s[5].kind, s[8].kind);
    for i in [0, 3, 5] {
        assert_eq!(s[i].buttons(true, true), (false, ForceKey::Press));
        assert_eq!(s[i].buttons(true, false), (false, ForceKey::Held));
    }
    let mut world = World {
        ctrl_target: &|_| unreachable!(), route: &|a, b| Some(vec![a, b]),
        walkable: &|p| Some(p[0] < 20), bits: &|_| None, level: &|_, _| None,
        waypoint: None, object: None, own_corpse: None, gold: None, merchant: None,
        npc_pos: &|class| (class == 244).then_some([12, 25]), stash_pos: None, peer_pos: None, menu: false,
    };
    let mut hand = Hand::default();
    let (walk, angle, done) = hand.steer(s[3], 0, [12., 5.], &world);
    assert!(walk && !done && (angle - 135.).abs() < 0.01);
    let (walk, _, done) = hand.steer(s[3], 1000, [12., 16.], &world);
    assert!(done && !walk);
    assert_eq!(s[3].buttons(walk, false), (false, ForceKey::Up));
    let (walk, angle, _) = Hand::default().steer(s[5], 0, [12., 5.], &world);
    assert!(walk && (angle - 45.).abs() < 0.01);
    world.walkable = &|_| Some(true);
    let (walk, _, _) = Hand::default().steer(s[5], 0, [12., 5.], &world);
    assert_eq!(s[5].buttons(walk, true), (false, ForceKey::Up));
    for i in [1, 2] {
        assert_eq!(s[i].buttons(pose(s[i], 0.).0, true), (false, ForceKey::Up));
    }
    assert_eq!(s[4].kind, Kind::LeftMob { held: false, min: NPC_NEXT, class: 244 });
    for i in [4, 6, 7, 8, 9] {
        assert_eq!(s[i].buttons(true, true), (true, ForceKey::Up));
    }
    assert_eq!(s[6].buttons(pose(s[6], 0.08).0, false), (false, ForceKey::Up));
    for bad in ["force:1", "force:inf:0", "force:1:NaN", "force:1:90:0", "force:1:0:0.3:1",
        "forcewall:1:inf", "forcenpc:1:244.5", "forcenpc:1:65536", "forcenpc:1:244:0"] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn force_binding_uses_a_plain_slot_and_probes_only_the_owned_key() {
    let mut keys = GameKeys::defaults();
    assert_eq!(force_vk(&keys), Some(0x45));
    keys.set_by_id(move_input::FORCE_MOVE, [Some(Input::Mouse(2)), Some(Input::Key(0x47))]);
    assert_eq!(force_vk(&keys), Some(0x47));
    assert_eq!(os_force(None, 0x47), None);
    assert_eq!(os_force(Some(0x47), 0x45), None);
    assert_eq!(os_force(Some(0x47), 0x47), Some(true));
    keys.set_by_id(move_input::FORCE_MOVE, [Some(Input::ShiftKey(0x47)), Some(Input::Key(0x11))]);
    assert_eq!(force_vk(&keys), None);
    keys.set_by_id(move_input::FORCE_MOVE, [Some(Input::Mouse(2)), None]);
    assert_eq!(force_vk(&keys), None);
}

#[cfg(feature = "world")]
#[test]
#[ignore = "requires installed English UI and Character panel layout"]
fn force_release_leaves_no_move_request_through_character_and_close() {
    use super::super::{Action, App, Config, ElementState, Screen};
    use d2_gs::d2gs::Position;
    use d2r_ui::options::store::Store;
    use std::sync::{Arc, RwLock};

    d2r_assets::gamefiles::require();
    let settings = Arc::new(RwLock::new(Store::memory()));
    let mut ui = App::build_ui(Config::default().mode, None, settings, None).unwrap();
    ui.keys = GameKeys::defaults();
    ui.keys.set_by_id(move_input::FORCE_MOVE, [None, Some(Input::Key(0x47))]);
    ui.moves = move_input::MoveInput::new(false);
    let origin = Position { x: 5000, y: 5000 };
    let floor = move_input::MoveFrame {
        focus: Some([5000., 5000.]), cursor_ground: Some([5008., 5000.]),
        over_world: true, over_unit: true, ..Default::default()
    };

    // The test hand must neither steal a physical hold nor create an edge behind text input.
    ui.movement_key(0x47, ElementState::Pressed, false, false);
    press_force(&mut ui);
    release_force(&mut ui);
    assert!(ui.moves.force_moving(&ui.keys, false, false));
    ui.movement_key(0x47, ElementState::Released, false, false);
    ui.chat_box.open_with("");
    press_force(&mut ui);
    assert!(!ui.moves.wants_frames() && ui.hand_force.is_none());
    ui.chat_box.close();
    ui.overlay.open(Screen::Pause);
    press_force(&mut ui);
    assert!(!ui.moves.wants_frames() && ui.hand_force.is_none());
    ui.overlay.open(Screen::Closed);

    press_force(&mut ui);
    assert_eq!(ui.hand_force, Some(0x47));
    assert!(!ui.down && !ui.sorc.right_down && ui.mouse_presses.is_empty());
    let owned = ui.hand_force;
    assert!(ui.moves.resync_keys(|vk| os_force(owned, vk).or(Some(false))).is_empty());
    assert_eq!(ui.moves.release_watch.up_since(0x47), None);
    assert_eq!(ui.moves.tick(floor, &ui.keys, Some(origin), Some),
        Some(Action::Move { target: Position { x: 5008, y: 5000 }, run: false }));
    release_force(&mut ui);
    assert!(!ui.moves.force_moving(&ui.keys, false, false));
    assert!(!ui.moves.wants_frames() && ui.hand_force.is_none());

    // Offer a *different* reachable endpoint on every sample so deduplication cannot hide a stuck key.
    for (i, open) in [true, false].into_iter().enumerate() {
        ui.toggle_character();
        assert_eq!(ui.char_panel.is_open(), open);
        for ms in (0..=32_000).step_by(40) {
            let frame = move_input::MoveFrame {
                cursor_ground: Some([5010. + i as f32, 5000. + (ms / 40 % 2) as f32]), ..floor
            };
            assert_eq!(ui.moves.frame_with_ground_route(
                2200 + i as u64 * 32_040 + ms, frame, &ui.keys, Some(origin), Default::default(),
                |_| panic!("unexpected route at {ms} ms, Character open={open}"),
            ), None);
        }
    }

    // A subsequent ordinary tap still emits its own point.
    let tap = parse("click:1:0").unwrap()[0];
    let (free_press, force) = tap.buttons(pose(tap, 0.).0, true);
    assert_eq!(force, ForceKey::Up);
    let ground = move_input::MoveFrame {
        free_press, over_unit: false, cursor_ground: Some([5012., 5000.]), ..floor
    };
    assert_eq!(ui.moves.tick(ground, &ui.keys, Some(origin), Some),
        Some(Action::Move { target: Position { x: 5012, y: 5000 }, run: false }));

    // Rebinding or opening chat during a gesture must still release the original key.
    press_force(&mut ui);
    assert_eq!(ui.hand_force, Some(0x47));
    ui.keys.set_by_id(move_input::FORCE_MOVE, [Some(Input::Key(0x45)), None]);
    ui.chat_box.open_with("");
    release_force(&mut ui);
    assert!(!ui.moves.wants_frames() && ui.hand_force.is_none());
}
