use super::row;
use crate::realm_ui::{Cmd, Frontend, PrivatePlay, Reply, Screen, tcpip};
use d2r_ui::assets::{Assets, GameReader};
use d2r_ui::frontend::Layouts;
use d2r_ui::frontend::text_input::TextKey;
use d2r_ui::frontend::tree::{self, Node};
use d2r_ui::text::Fonts;
use d2r_ui::ui::{Input, Ui, UiState};

fn select(mut front: Frontend, max: u8) -> Frontend {
    front.reply(Reply::Characters(vec![row("First"), (row("Second").0, max)]));
    front.select.selected = Some(1);
    front
}

fn private(max: u8) -> Frontend {
    select(Frontend::tcpip(false, tcpip::DEFAULT_PORT), max)
}

fn assert_picking(front: &Frontend) {
    assert_eq!((front.screen, front.select.selected), (Screen::Select, Some(1)));
    assert!(matches!(&front.private_play, Some(PrivatePlay::Picking(name)) if name == "Second"));
    assert!(!front.busy && front.join_wait.is_none() && front.outbox.is_empty());
}

fn assert_host(front: &Frontend, expected: u8) {
    assert!(
        matches!(
            front.outbox.as_slice(),
            [Cmd::HostTcpip { character, difficulty, public: false, .. }]
                if character == "Second" && *difficulty == expected
        ),
        "expected one private host request for difficulty {expected}, got {:?}",
        front.outbox
    );
}

fn center(ui: &Ui<'_>, node: &Node) -> [f32; 2] {
    let [x, y] = tree::origin(ui, node, [0., 0.]);
    let [w, h] = ui.sheet_px(node.str("filename").expect("button sprite"));
    assert!(w > 0. && h > 0.);
    [x + w * 0.5, y + h * 0.5]
}

#[test]
#[ignore = "requires installed D2R CASC assets for the realm UI"]
fn play_and_difficulty_use_separate_input_frames() {
    use TextKey::{Char, Enter, Escape};

    // Run the real Select and difficulty widgets together, including same-frame state transitions.
    let reader = GameReader::new().expect("installed D2R CASC archives");
    let assets = Assets::load(Box::new(reader)).expect("installed realm UI assets");
    let layouts = Layouts::load(&assets).expect("installed realm layouts");
    let mut fonts = Fonts::new(&assets).expect("installed fonts");
    let mut state = UiState::default();
    let idle = Input {
        cursor: [-1., -1.],
        dt: 1. / 60.,
        ..Input::default()
    };
    let (play, normal) = {
        let ui = Ui::new(&assets, &mut fonts, &idle, &mut state, 1920, 1080);
        let play = layouts.menu.get("QuickPlayButton").expect("Play button");
        let normal = layouts
            .play_difficulty
            .nodes
            .iter()
            .find(|node| node.str("onClickMessage") == Some("CharacterSelect:LoadCharacter:0"))
            .expect("Normal button");
        (center(&ui, play), center(&ui, normal))
    };
    let mut frame = |front: &mut Frontend, input: &Input, keys: &[TextKey]| {
        let mut ui = Ui::new(&assets, &mut fonts, input, &mut state, 1920, 1080);
        front.draw(&mut ui, &layouts, keys);
        let _ = ui.finish();
    };

    for (max, pick, expected) in [
        (2, Char('n'), 0),
        (2, Char('M'), 1),
        (2, Char('h'), 2),
        (2, Enter, 2),
        (1, Enter, 1),
    ] {
        let mut front = private(max);
        frame(&mut front, &idle, &[Enter]);
        assert_picking(&front);
        frame(&mut front, &idle, &[]);
        assert_picking(&front);
        frame(&mut front, &idle, &[pick]);
        assert_host(&front, expected);
    }

    let mut front = private(1);
    frame(&mut front, &idle, &[Char('N'), Enter]);
    assert_picking(&front);
    frame(&mut front, &idle, &[Char('H')]);
    assert_picking(&front);
    frame(&mut front, &idle, &[Escape]);
    assert!(front.private_play.is_none() && !front.exit && front.outbox.is_empty());
    assert_eq!(front.screen, Screen::Select);
    frame(&mut front, &idle, &[Enter, Enter]);
    assert_picking(&front);
    frame(&mut front, &idle, &[Char('m')]);
    assert_host(&front, 1);

    let mut online = select(Frontend::default(), 2);
    frame(&mut online, &idle, &[Enter]);
    assert_picking(&online);
    frame(&mut online, &idle, &[Char('N')]);
    assert!(
        matches!(online.outbox.as_slice(), [Cmd::PlayPrivate { character, difficulty: 0, .. }] if character == "Second")
    );

    let mut direct = private(0);
    frame(&mut direct, &idle, &[Enter]);
    assert_host(&direct, 0);

    let mut click = |front: &mut Frontend, cursor| {
        frame(
            front,
            &Input {
                cursor,
                pressed: true,
                down: true,
                ..idle.clone()
            },
            &[],
        );
        assert!(front.outbox.is_empty());
        frame(
            front,
            &Input {
                cursor,
                released: true,
                ..idle.clone()
            },
            &[],
        );
    };
    let mut mouse = private(2);
    click(&mut mouse, play);
    assert_picking(&mouse);
    click(&mut mouse, normal);
    assert_host(&mouse, 0);
    let mut direct = private(0);
    click(&mut direct, play);
    assert_host(&direct, 0);
}

#[test]
#[ignore = "requires installed D2R CASC assets for the realm UI"]
fn fresh_host_join_and_lobby_filter_input() {
    use crate::realm_ui::{JoinState, SelectEvent, worker::LobbyCmd};
    use d2r_ui::frontend::{DIFFICULTY_KEYS, dropdown_list, tcpip as controls};

    let reader = GameReader::new().expect("installed D2R CASC archives");
    let assets = Assets::load(Box::new(reader)).expect("installed realm UI assets");
    let layouts = Layouts::load(&assets).expect("installed realm layouts");
    let mut fonts = Fonts::new(&assets).expect("installed fonts");
    let mut state = UiState::default();
    let idle = Input { cursor: [-1., -1.], dt: 1. / 60., ..Input::default() };
    let (left, right, toggle, field, up) = {
        let ui = Ui::new(&assets, &mut fonts, &idle, &mut state, 1920, 1080);
        let play = layouts.menu.get("QuickPlayButton").unwrap();
        let other = layouts.menu.get("SecondaryContextButton").unwrap();
        let button = assets.sheet(play.str("filename").unwrap()).unwrap().size();
        let icon = assets.sheet(controls::TOGGLE_SPRITE).unwrap().size();
        let [x, y] = ui.anchored(play.anchor, controls::toggle_at(play, button, icon));
        let filter = layouts.join_game.get("DifficultyDropdown").unwrap();
        (
            center(&ui, play),
            center(&ui, other),
            [x + ui.px(icon[0] * 0.5), y + ui.px(icon[1] * 0.5)],
            tree::rect(&ui, filter, [0., 0.]),
            filter.fields.get("expandUpwards").and_then(|v| v.as_bool()) == Some(true),
        )
    };
    let mut click = |front: &mut Frontend, cursor| {
        for pressed in [true, false] {
            let input = Input { cursor, pressed, down: pressed, released: !pressed, ..idle.clone() };
            let mut ui = Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080);
            front.draw(&mut ui, &layouts, &[]);
            let _ = ui.finish();
        }
        state.open_dropdown.is_some()
    };

    // Both TCP/IP versions share Select. Keep the settings write outside this fixture.
    let mut local = private(0);
    assert_eq!(local.select.tcpip.unwrap().left_key(), controls::PLAY_KEY);
    click(&mut local, toggle);
    assert!(matches!(local.host_events.as_slice(), [SelectEvent::SetPublic(true)]));
    assert!(local.outbox.is_empty());
    let mut public = select(Frontend::tcpip(true, tcpip::DEFAULT_PORT), 0);
    assert_eq!(assets.text(public.select.tcpip.unwrap().left_key()), "HOST GAME");
    click(&mut public, left);
    assert!(matches!(public.outbox.as_slice(),
        [Cmd::HostTcpip { character, public: true, difficulty: 0, .. }] if character == "Second"));
    assert_eq!(assets.text(controls::JOIN_KEY), "Join");
    for public in [false, true] {
        let mut guest = select(Frontend::tcpip(public, tcpip::DEFAULT_PORT), 0);
        click(&mut guest, right);
        assert!(matches!(&guest.tcpip_join,
            Some((panel, name)) if panel.state == JoinState::Entry && name == "Second"));
        assert!(guest.outbox.is_empty() && guest.private_play.is_none());
    }

    // Both gateways and the third-party realm use Lobby on the same right button.
    let mut online = select(Frontend::default(), 2);
    click(&mut online, right);
    assert!(matches!(online.outbox.as_slice(), [Cmd::ChooseCharacter(name)] if name == "Second"));
    online.outbox.clear();
    online.reply(Reply::CharacterChosen);
    assert!(matches!(online.outbox.as_slice(), [Cmd::ListGames]));
    online.outbox.clear();
    online.reply(Reply::Games(Vec::new()));
    let labels = layouts.join_game.nodes[0].fields["difficultyLabels"].as_array().unwrap();
    assert_eq!(labels.len(), DIFFICULTY_KEYS.len());
    for (i, expected) in ["Normal", "Nightmare", "Hell"].into_iter().enumerate() {
        let key = labels[i].as_str().unwrap();
        assert_eq!(key, DIFFICULTY_KEYS[i]);
        assert!(assets.text(key).eq_ignore_ascii_case(expected));
        assert!(click(&mut online, [field.x + field.w * 0.5, field.y + field.h * 0.5]));
        let row = dropdown_list::row_rect(field, i, labels.len(), up);
        assert!(!click(&mut online, [row.x + row.w * 0.5, row.y + row.h * 0.5]));
        assert_eq!(online.lobby.filter_difficulty, Some(i));
        assert!(matches!(online.outbox.as_slice(),
            [Cmd::Lobby(LobbyCmd::Filter { difficulty, search })]
                if usize::from(*difficulty) == i && search.is_empty()));
        online.outbox.clear();
    }
}
