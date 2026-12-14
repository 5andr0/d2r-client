//! CPU checks at the negotiated frame boundary. Inject capabilities and collect
//! the real presentation callback locally so parallel tests keep classic rules.
use super::{Wire, active_levels, checked_caps};
use crate::presentation::{level_banner, waypoint::WaypointTables};
use crate::server_caps::TerrorGame;
use crate::ui::automap::{Automap, am::draw_terror_lines};
use crate::waypoint_view::WaypointViews;
use crate::world::ClientWorld;
use d2_gs::d2gs::{WorldEvent, decode_world};
use d2_gs::d2r::{self, ALL_CAPABILITIES, CAP_TERROR_ZONES, Event, Profile, TerrorLevel, TerrorZone};
use d2_gs::waypoints::{HISTORY_MARKER, WaypointMenu};
use d2r_ui::assets::{Assets, Files, GameReader};
use d2r_ui::draw::Tex;
use d2r_ui::text::Fonts;
use d2r_ui::ui::{Input, Ui, UiState};
use d2r_ui::waypoints_panel::{Variant, WaypointsAction, WaypointsLayout, WaypointsPanel};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WITHOUT: u32 = ALL_CAPABILITIES & !CAP_TERROR_ZONES;

fn zone(enabled: bool, id: u32, expires_at: u64, pairs: &[(u16, u8)]) -> TerrorZone {
    TerrorZone {
        enabled,
        zone_id: id,
        expires_at,
        levels: pairs
            .iter()
            .map(|&(level_id, terror_level)| TerrorLevel { level_id, terror_level })
            .collect(),
    }
}

fn encode(zone: &TerrorZone) -> Vec<u8> {
    Event::TerrorZone(zone.clone()).encode().unwrap()
}

#[derive(Default)]
struct Feed {
    wire: Wire,
    game: Option<TerrorGame>,
    changes: usize,
}

impl Feed {
    fn observe(&mut self, world: &ClientWorld, caps: u32, event: WorldEvent, bytes: &[u8]) {
        self.wire
            .observe_native(&event, bytes, checked_caps(caps), &world.monsters, |value| {
                self.changes += 1;
                let active = value.map(active_levels).unwrap_or_default();
                self.game = (!active.is_empty()).then_some(TerrorGame { active });
            });
    }

    fn announce(&mut self, world: &ClientWorld, zone: &TerrorZone) {
        let bytes = encode(zone);
        self.observe(world, ALL_CAPABILITIES, WorldEvent::Other(d2r::TERROR_ZONE), &bytes);
        let view = self.wire.publish_current();
        assert_eq!(view.native.terror_zone.as_ref(), Some(zone));
        let displayed = self.game.as_ref().map(|g| g.active.as_slice()).unwrap_or_default();
        let expected: Vec<_> = zone
            .levels
            .iter()
            .filter(|_| zone.enabled)
            .map(|pair| (u32::from(pair.level_id), i32::from(pair.terror_level)))
            .collect();
        assert_eq!(displayed, expected.as_slice());
    }
}

#[test]
fn native_tzcheck_exact_profile_and_frame_boundaries() {
    for build in [93847, 95032] {
        let host = Profile::new(build, ALL_CAPABILITIES);
        let other = Profile::new(build, WITHOUT);
        let hello = host.hello().unwrap();
        assert!(other.select(&hello).is_err());
        assert!(host.select(&other.hello().unwrap()).is_err());
        let (reply, accepted) = host.answer(&host.select(&hello).unwrap()).unwrap();
        assert!(accepted);
        host.accepted(&reply).unwrap();
        let (reply, accepted) = host.answer(&other.select(&other.hello().unwrap()).unwrap()).unwrap();
        assert!(!accepted);
        assert!(other.accepted(&reply).is_err());
    }
    let world = ClientWorld::new("Sage");
    let mut feed = Feed::default();
    let first = zone(true, 0x0102_0304, 0x1_0000_0002, &[(35, 91), (3, 73)]);
    let frame = encode(&first);
    assert_eq!(
        frame,
        [0xe0, 1, 4, 3, 2, 1, 2, 0, 0, 0, 1, 0, 0, 0, 2, 35, 0, 91, 3, 0, 73]
    );
    let other = || WorldEvent::Other(d2r::TERROR_ZONE);
    for caps in [0, CAP_TERROR_ZONES, WITHOUT, u32::MAX] {
        feed.observe(&world, caps, other(), &frame);
        assert!(feed.wire.publish_current().native.terror_zone.is_none());
        assert_eq!(feed.changes, 0);
    }
    feed.announce(&world, &first);
    let initial = feed.wire.publish_current();
    for i in 0..frame.len() {
        assert_eq!(d2r::frame_len(&frame[..i]).unwrap(), None);
        feed.observe(&world, ALL_CAPABILITIES, other(), &frame[..i]);
    }
    let mut bad_flag = frame.clone();
    bad_flag[1] = 2;
    let mut bad_count = frame.clone();
    bad_count[14] = 129;
    let mut stream = frame.clone();
    stream.extend(encode(&zone(true, 12, 0, &[])));
    stream.push(0x05);
    for bad in [&bad_flag, &bad_count, &stream] {
        assert!(Event::decode(bad).is_err());
        feed.observe(&world, ALL_CAPABILITIES, other(), bad);
    }
    assert_eq!(feed.changes, 1);
    assert!(Arc::ptr_eq(&initial, &feed.wire.publish_current()));
    let n = d2r::frame_len(&stream).unwrap().unwrap();
    assert_eq!(n, frame.len());
    let m = d2r::frame_len(&stream[n..]).unwrap().unwrap();
    feed.observe(&world, ALL_CAPABILITIES, other(), &stream[..n]);
    assert_eq!(feed.changes, 1, "identical packet");
    feed.observe(&world, ALL_CAPABILITIES, other(), &stream[n..n + m]);
    assert!(feed.game.is_none());
    assert_eq!(
        feed.wire
            .publish_current()
            .native
            .terror_zone
            .as_ref()
            .unwrap()
            .expires_at,
        0
    );
    assert_eq!(&stream[n + m..], &[0x05]);
    assert!(matches!(
        decode_world(&stream[n + m..]).unwrap(),
        Some((WorldEvent::UnloadComplete, 1))
    ));
    let full: Vec<_> = (1..=128).map(|id| (id, 85)).collect();
    feed.announce(&world, &zone(true, 8, 1, &full));
    assert_eq!(feed.game.as_ref().unwrap().active.len(), 128);
    assert!(Event::TerrorZone(zone(true, 8, 1, &[(1, 85); 129])).encode().is_err());
    assert_eq!(
        initial.native.terror_zone.as_ref(),
        Some(&first),
        "old Arc stays immutable"
    );
}

fn ordinary(world: &mut ClientWorld, bytes: &[u8]) {
    let (event, n) = decode_world(bytes).unwrap().unwrap();
    assert_eq!(n, bytes.len());
    world.apply(&event);
}

#[test]
fn native_tzcheck_join_rotation_and_capability_loss_reach_installed_ui() {
    d2r_assets::gamefiles::require();
    let reader = GameReader::new().expect("installed files");
    let waypoints = WaypointTables::load(|path| reader.read(path));
    let titles = crate::presentation::tables::Tables::load(&reader);
    let assets = Assets::load(Box::new(reader)).unwrap();
    let mut fonts = Fonts::new(&assets).unwrap();
    let mut state = UiState::default();
    let idle = Input {
        cursor: [-1., -1.],
        ..Default::default()
    };
    let layout = WaypointsLayout::load(&assets, Variant::Expansion).unwrap();
    let icon = layout.terror_icon.as_ref().unwrap();
    let sheet = assets.sheet(&icon.file).unwrap();
    let mut panel = waypoints.finish(&assets, Variant::Expansion);
    let mut world = ClientWorld::new("Sage");
    ordinary(&mut world, &[0x07, 10, 0, 7, 0, 35]);
    ordinary(
        &mut world,
        &WaypointMenu {
            object: 77,
            history: [HISTORY_MARKER, 3, 0, 0, 0, 0, 0, 0],
        }
        .encode(),
    );
    let mut views = WaypointViews::default();
    let menu = views.publish(&world.waypoints, world.current_level()).unwrap();
    assert_eq!(menu.current_level, Some(35));
    assert!(panel.follow(Some(&menu)));
    let mut banner = level_banner::Presenter::default();
    let mut feed = Feed::default();
    let start = Instant::now();
    let mut paint = |game: Option<&TerrorGame>,
                     ms: u64,
                     covered: bool,
                     row: Option<usize>,
                     local: Option<&str>,
                     name: bool,
                     extra: bool| {
        let mut u = Ui::new(&assets, &mut fonts, &idle, &mut state, 1920, 1080);
        panel.set_terror_game(game);
        assert!(!panel.follow(Some(&menu)), "same open");
        assert_eq!(panel.draw(&mut u), None);
        let markers: Vec<_> = u
            .list
            .quads
            .iter()
            .filter(|q| matches!(&q.tex, Tex::Sheet(s) if Arc::ptr_eq(s, &sheet)))
            .map(|q| [q.dst[0], q.dst[1]])
            .collect();
        let origin = WaypointsPanel::origin(&u, &layout);
        let scale = u.scale * layout.panel_scale;
        let expected = row.map(|i| {
            let at = layout.button_pos(i);
            [
                origin[0] + at[0] * scale + icon.at[0] * scale,
                origin[1] + at[1] * scale + icon.at[1] * scale,
            ]
        });
        assert_eq!(markers.as_slice(), expected.as_slice(), "wrong waypoint at {ms} ms");

        let first = u.list.quads.len();
        let input = level_banner::Inputs {
            character: "Sage",
            game: Some(11),
            level: menu.current_level,
            covered,
            now: start + Duration::from_millis(ms),
        };
        let (entry, _) = banner.frame(&assets, titles.level_entries(), input, None, game);
        entry.draw(&mut u);
        for (widget, visible) in [("NameText", name), ("DesecratedText", extra)] {
            let fields =
                d2r_ui::jsonc::fields(&assets.layout(level_banner::LAYOUT), &assets.profile, widget).unwrap();
            let color = d2r_ui::style::style_of(&fields["style"]).color;
            assert_eq!(
                u.list.quads[first..]
                    .iter()
                    .any(|q| matches!(&q.tex, Tex::Glyphs) && q.tint == color),
                visible,
                "{widget} at {ms} ms"
            );
        }

        // No GPU map in this test. Check the hidden-map guard, then feed the
        // engine's local-area formatter and the connected HUD painter directly.
        assert!(
            Automap::default()
                .terror_lines(game, menu.current_level, &assets)
                .is_empty()
        );
        let lines = game
            .map(|g| {
                d2r_map::generation::automap::terror_info_lines(
                    true,
                    false,
                    35,
                    &g.active,
                    &[],
                    &assets.strings["DesecratedAutomapLevel"],
                    &assets.strings["DesecratedHUDRemainder"],
                )
            })
            .unwrap_or_default();
        assert_eq!(
            lines.iter().map(String::as_str).collect::<Vec<_>>().as_slice(),
            local.as_slice()
        );
        let first = u.list.quads.len();
        assert_eq!(draw_terror_lines(&mut u, 4, &lines), lines.len());
        assert_eq!(u.list.quads.len() > first, local.is_some());
    };
    paint(None, 0, true, None, None, false, false);
    let first = zone(true, 81, 4_500_000_000, &[(34, 86), (35, 91)]);
    feed.announce(&world, &first);
    paint(
        feed.game.as_ref(),
        4500,
        false,
        Some(8),
        Some("Terrorized: 91"),
        true,
        true,
    );
    let mut time_only = first.clone();
    time_only.expires_at = 0;
    feed.announce(&world, &time_only);
    assert_eq!(feed.changes, 2, "expiry changed even with identical levels");
    paint(
        feed.game.as_ref(),
        6999,
        false,
        Some(8),
        Some("Terrorized: 91"),
        true,
        true,
    );
    paint(
        feed.game.as_ref(),
        7000,
        false,
        Some(8),
        Some("Terrorized: 91"),
        true,
        true,
    );
    paint(
        feed.game.as_ref(),
        8499,
        false,
        Some(8),
        Some("Terrorized: 91"),
        true,
        true,
    );
    paint(
        feed.game.as_ref(),
        8500,
        false,
        Some(8),
        Some("Terrorized: 91"),
        false,
        false,
    );
    feed.announce(&world, &zone(true, 82, 1, &[(3, 77)]));
    paint(feed.game.as_ref(), 8600, false, Some(1), None, false, false);
    feed.announce(&world, &zone(false, 83, 0, &[(35, 90)]));
    paint(feed.game.as_ref(), 8700, false, None, None, false, false);
    feed.announce(&world, &first);
    paint(
        feed.game.as_ref(),
        8800,
        false,
        Some(8),
        Some("Terrorized: 91"),
        false,
        false,
    );
    // Losing the feature at publication does not require a terminal frame.
    let before = feed.wire.publish_current();
    feed.wire.retain_native(checked_caps(WITHOUT), |zone| {
        assert!(zone.is_none());
        feed.game = None;
    });
    assert!(!Arc::ptr_eq(&before, &feed.wire.publish_current()));
    assert_eq!(before.native.terror_zone.as_ref(), Some(&first));
    assert!(feed.wire.publish_current().native.terror_zone.is_none());
    paint(feed.game.as_ref(), 8900, false, None, None, false, false);
    feed.wire.retain_native(checked_caps(ALL_CAPABILITIES), |_| {
        panic!("grant cannot revive a previous zone")
    });
    paint(feed.game.as_ref(), 9000, false, None, None, false, false);
    feed.announce(&world, &first);
    paint(
        feed.game.as_ref(),
        9100,
        false,
        Some(8),
        Some("Terrorized: 91"),
        false,
        false,
    );
    panel.on_event(WaypointsAction::Choose {
        waypoint: 8,
        level_id: 35,
    });
    assert_eq!(panel.take_request(), None, "marker cannot unlock travel");
    panel.on_event(WaypointsAction::Choose {
        waypoint: 1,
        level_id: 3,
    });
    assert_eq!(panel.take_request(), Some(menu.travel_action(3)));
    feed.observe(
        &world,
        ALL_CAPABILITIES,
        WorldEvent::Motion(d2_gs::movement::ServerMotion::Terminated),
        &[],
    );
    assert!(feed.game.is_none());
    feed.observe(
        &world,
        ALL_CAPABILITIES,
        WorldEvent::Other(d2r::TERROR_ZONE),
        &encode(&first),
    );
    assert!(feed.game.is_none() && feed.wire.publish_current().native.terror_zone.is_none());
    let mut next = Feed::default();
    assert!(next.game.is_none() && next.wire.publish_current().native.terror_zone.is_none());
    next.announce(&world, &first);
}

#[test]
fn tz_expiry72_denied_and_active_snapshots_do_not_supply_or_erase_chat() {
    use crate::wire::{Facts, chat_view::LineKind};

    d2r_assets::gamefiles::require();
    let reader = GameReader::new().expect("installed files");
    let tables = crate::presentation::tables::Tables::load(&reader);
    let area = tables.level_name(3).expect("installed area");
    let assets = Assets::load(Box::new(reader)).unwrap();
    let world = ClientWorld::new("Sage");
    let mut feed = Feed::default();
    let denied = zone(false, 0, 0, &[]);
    let active = zone(true, 3, 120, &[(3, 45), (9, 45), (13, 45)]);
    feed.announce(&world, &denied);
    let locked = feed.wire.publish_current();
    assert!(feed.game.is_none() && locked.lines.is_empty());
    feed.announce(&world, &denied);
    assert!(Arc::ptr_eq(&locked, &feed.wire.publish_current()));
    feed.announce(&world, &active);
    assert!(feed.wire.publish_current().lines.is_empty());

    // Independent type-4 chat is already formatted by its sender. These are
    // receiver inputs only. A matching phrase cannot establish its origin.
    let mut count = 0;
    for (now_ms, key) in [(50, "BaseDesecratedFormat"), (75, "BaseRemoveDesecratedFormat")] {
        let template = &assets.strings[key];
        assert_eq!(template.matches("%s").count(), 1);
        let text = template.replace("%s", area);
        let mut frame = vec![0x26, 4, 0, 2, 0, 0, 0, 0, 3, 0, 0];
        frame.extend_from_slice(text.as_bytes());
        frame.push(0);
        assert!(feed.wire.on_frame(&frame, &Facts { world: &world, now_ms }).is_empty());
        count += 1;
        let view = feed.wire.publish_current();
        assert_eq!(view.lines.len(), count);
        let line = view.lines.last().unwrap();
        assert_eq!((line.kind, line.color, line.at_ms), (LineKind::Chat, 3, now_ms));
        assert_eq!(line.text, text);
        assert_eq!(view.native.terror_zone.as_ref(), Some(&active));
    }
    let before = feed.wire.publish_current();
    feed.announce(&world, &denied);
    assert!(feed.game.is_none());
    let cleared = feed.wire.publish_current();
    assert_eq!(cleared.lines, before.lines);
    feed.wire.retain_native(0, |zone| assert!(zone.is_none()));
    let ended = feed.wire.publish_current();
    assert!(ended.native.terror_zone.is_none());
    assert_eq!(ended.lines, before.lines);
    assert_eq!(feed.wire.refused, 0);
}
