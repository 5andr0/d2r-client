use super::*;
use crate::realm_ui::{Frontend, Reply, RosterTab, Screen};
use d2r_ui::frontend::CharacterRow;

fn look(name: &str, act: Option<u8>) -> Look {
    Look {
        name: name.into(),
        class: 1,
        appearance: [0xff; 11],
        colors: [0xff; 11],
        worn: Vec::new(),
        native_terror: None,
        confirmed_act: act.and_then(ConfirmedAct::from_world_index),
    }
}

fn publish(front: &mut Frontend, looks: Vec<Look>) {
    let rows = looks.iter().map(|l| (CharacterRow {
        name: l.name.clone(), class: l.class, level: 1, expansion: true, ..Default::default()
    }, 0)).collect();
    front.reply(Reply::Looks(looks));
    front.reply(Reply::Characters(rows));
    front.select.selected = Some(0);
}

#[test]
fn same_hero_can_move_to_each_act_after_lobby_reselection() {
    for old in 0..5 {
        for new in 0..5 {
            let mut front = Frontend::default();
            publish(&mut front, vec![look("Hero", Some(old))]);
            let opened = roster(&front.looks);
            let mut acts = vec![None, Some(old + 1), None];
            if old != 0 { acts.push(Some(1)); }
            let shots = [("select-hero".to_string(), 1, Some(0)), ("lobby-Hero".to_string(), 2, Some(0))];
            front.screen = Screen::Lobby;
            publish(&mut front, vec![look("Hero", Some(new))]);
            assert_eq!(front.screen, Screen::Select);
            assert_eq!(opened, roster(&front.looks), "the appearance did not change");
            let who = front.select_stage_input();
            assert_eq!(who, Some(("Hero", ConfirmedAct::from_world_index(new))));
            assert_eq!(missing_gateway_act(&front, true, &acts, &shots, true), old != new && new != 0);
            assert_eq!(missing_gateway_act(&front, true, &acts, &shots, false), old != new);
            assert!(!missing_gateway_act(&front, false, &acts, &shots, true));
            let updated = [None, Some(new + 1), None];
            for late in [true, false] {
                assert!(!missing_gateway_act(&front, true, &updated, &shots, late));
            }
            assert_eq!(select_shot(who, &shots, &updated), Some((1, Some(0))));
        }
    }
}

#[test]
fn an_existing_destination_uses_its_own_loader_and_a_new_look_does_not_force_reopen() {
    let mut front = Frontend::default();
    publish(&mut front, vec![look("Hero", Some(3)), look("Other", Some(3))]);
    let acts = [None, Some(1), Some(4), None];
    let shots = [("select-hero".into(), 1, Some(0)), ("select-other".into(), 2, Some(0))];
    assert_eq!(select_shot(front.select_stage_input(), &shots, &acts), Some((2, None)));
    assert!(!missing_gateway_act(&front, true, &acts, &shots, true));
    assert!(missing_gateway_act(&front, true, &acts, &shots, false));
    front.looks[0].confirmed_act = ConfirmedAct::from_world_index(0);
    front.looks[0].colors[2] = 4;
    for late in [true, false] {
        assert!(!missing_gateway_act(&front, true, &acts, &shots, late));
    }
}

#[test]
fn ignore_offline_legacy_unknown_and_incomplete_updates_until_online() {
    let mut front = Frontend::default();
    publish(&mut front, vec![look("Hero", None)]);
    let missing = |f: &Frontend| missing_gateway_act(f, true, &[Some(1)], &[], true);
    assert!(!missing(&front));
    front.screen = Screen::Lobby;
    front.busy = true;
    front.reply(Reply::Looks(vec![look("Hero", Some(4))]));
    assert!(!missing(&front));
    front.screen = Screen::Select;
    assert!(!missing(&front));
    front.busy = false;
    assert!(!missing_gateway_act(&front, false, &[Some(1)], &[], false));
    front.select.set_roster(RosterTab::Offline);
    assert!(!missing(&front));
    front.select.set_roster(RosterTab::Online);
    assert!(missing(&front));
    front.looks[0].class = u8::MAX;
    assert!(!missing(&front));
    let mut tcp = Frontend::tcpip(false, 4000);
    publish(&mut tcp, vec![look("Local", Some(4))]);
    assert!(!missing(&tcp));
}

#[test]
fn a_refresh_cannot_start_or_rearm_without_an_open_and_drained_scene() {
    let mut stage = StageState::new();
    assert!(matches!(stage.start_gateway_refresh(), Err(StageRetireError::NotStarted)));
    assert!(stage.finish_gateway_refresh(None).is_err());
    stage.slot = Slot::Unverified("failed drain".into());
    assert!(stage.finish_gateway_refresh(None).is_err());
    assert!(matches!(stage.slot, Slot::Unverified(_)));
}

#[test]
#[ignore = "requires installed character-select layouts and hero models (D2R_GAME_FILES)"]
fn installed_replacement_uses_only_the_listed_acts_and_default() {
    let root = d2r_assets::gamefiles::require().mirror();
    let mut front = Frontend::default();
    publish(&mut front, vec![look("Hero", Some(4)), look("Other", Some(2))]);
    let (live, worn) = live_roster(&front.looks);
    assert!(worn.iter().all(Vec::is_empty));
    let (mut specs, shots) = stage_specs_lobby_colored(root, true, false, true, Some(&live)).unwrap();
    add_default_backdrop(&mut specs).unwrap();
    let acts: Vec<_> = specs.iter().map(|spec| spec.act).collect();
    assert_eq!(acts, [Some(3), Some(5), None, Some(1)]);
    assert!(!missing_gateway_act(&front, true, &acts, &shots, false));
    let (stage, hero) = select_shot(front.select_stage_input(), &shots, &acts).unwrap();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let menu = stage3d::select_stage(&Tree::load(&assets, character_select::MENU_FILE).unwrap()).unwrap();
    let camp = menu.act(5).unwrap();
    assert_eq!(specs[stage].camera.eye, camp.camera.position);
    let placed = &specs[stage].heroes[hero.unwrap()];
    assert_eq!((placed.at, placed.yaw_degrees), (camp.position, camp.yaw_degrees));
    assert!(placed.hero.class.name.eq_ignore_ascii_case(CLASSES[1]));
}

#[test]
fn confirmed_rows_stay_aligned_across_class_filtering_and_acts() {
    let mut invalid = look("Invalid", None);
    invalid.class = u8::MAX;
    invalid.appearance[5] = 0x35;
    invalid.worn = vec![("oba".into(), "rarm".into())];
    let mut blank = look("Blank", Some(3));
    blank.worn = invalid.worn.clone();
    let mut trophy = look("Hero", Some(1));
    trophy.class = 2;
    trophy.appearance[10] = 0x60;
    trophy.worn = vec![("nea".into(), "larm".into())];
    let cold = look("Cold", None);
    let rows = [blank, invalid, trophy.clone(), cold];
    let (live, worn) = live_roster(&rows);
    assert_eq!(
        live.iter().map(|l| (l.0.as_str(), l.5)).collect::<Vec<_>>(),
        [("Blank", 3), ("Hero", 1), ("Cold", 0)]
    );
    assert!(live.iter().all(|l| l.4.is_empty()));
    assert_eq!(worn, [vec![], trophy.worn.clone(), vec![]]);
    let opened = roster(&rows);
    assert!(roster_matches(&rows, &opened));
    assert_eq!(late_inputs(opened.get(1)).1, trophy.worn.as_slice());
    let (missing, empty) = late_inputs(None);
    assert!(missing.is_none() && empty.is_empty());
}

#[test]
fn same_byte_worn_changes_invalidate_both_own_previews() {
    let mut row = look("Hero", None);
    row.appearance[5] = 0x35;
    row.worn = vec![("oba".into(), "rarm".into())];
    let opened = roster(std::slice::from_ref(&row));
    for next in [vec![("ob4".into(), "rarm".into())], vec![], opened[0].worn.clone()] {
        row.worn = next;
        let current = roster(std::slice::from_ref(&row));
        let same = row.worn == opened[0].worn;
        assert_eq!(roster_matches(std::slice::from_ref(&row), &opened), same);
        assert_eq!(was_prebuilt(&current[0], &opened), same);
        let (look, worn) = late_inputs(current.first());
        assert_eq!(look, Some(opened[0].look));
        assert_eq!(worn, row.worn.as_slice());
    }
    row.class = 2;
    assert!(!was_prebuilt(&roster(&[row])[0], &opened));
}
