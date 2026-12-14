//! Keep the negotiated bits and display lock local. Other tests may be using the
//! process-wide classic rules while this test changes sessions.
use super::{TerrorGame, TerrorState};
use d2_gs::d2r::{ALL_CAPABILITIES, CAP_TERROR_ZONES, Event, Profile, TerrorZone};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, TryLockError, mpsc};

// E0 for a two-minute UTC slot. The first non-placeholder level identifies
// the group, and the same frozen reference level applies to both destinations.
fn announcement() -> TerrorZone {
    let bytes = [0xe0, 1, 19, 0, 0, 0, 120, 0, 0, 0, 0, 0, 0, 0, 2, 19, 0, 32, 2, 0, 32];
    let event = Event::decode(&bytes).unwrap();
    assert_eq!(event.encode().unwrap(), bytes);
    let Event::TerrorZone(zone) = event else {
        panic!("expected E0")
    };
    assert!(zone.enabled);
    assert_eq!((zone.zone_id, zone.expires_at), (19, 120));
    zone
}

fn pairs(zone: &TerrorZone) -> Vec<(u32, i32)> {
    zone.levels
        .iter()
        .map(|l| (u32::from(l.level_id), i32::from(l.terror_level)))
        .collect()
}

#[derive(Default)]
struct Session {
    caps: AtomicU32,
    display: Mutex<TerrorState>,
}

impl Session {
    fn frame(&self, utc: u64) -> Option<Arc<TerrorGame>> {
        let mut state = self.display.lock().unwrap();
        state.snapshot(true, self.caps.load(Ordering::Acquire), || Some(utc))
    }

    fn receive(&self, zone: &TerrorZone, clock: impl FnOnce() -> Option<u64>) -> bool {
        let levels = pairs(zone);
        let mut state = self.display.lock().unwrap();
        state.replace(true, self.caps.load(Ordering::Acquire), &levels, zone.expires_at, clock)
    }
}

#[test]
fn tz_final_revoke_during_publication_then_rejoin_without_replaying() {
    let session = Session::default();
    let zone = announcement();
    let profile = Profile::new(93847, ALL_CAPABILITIES);
    let hello = profile.hello().unwrap();
    let (result, accepted) = profile.answer(&profile.select(&hello).unwrap()).unwrap();
    assert!(accepted);
    profile.accepted(&result).unwrap();
    assert!(!session.receive(&zone, || panic!("no negotiated permission yet")));
    session.caps.store(profile.capabilities, Ordering::Release);
    assert!(session.receive(&zone, || Some(115)));
    let in_flight = session.frame(116).unwrap();

    // Pause a new publication after admission, while it owns the same lock
    // that teardown must clear. Channels impose the order without sleeps.
    std::thread::scope(|scope| {
        let (entered, waiting) = mpsc::channel();
        let (release, proceed) = mpsc::channel();
        let shared = &session;
        let mut renewal = zone.clone();
        renewal.expires_at = 300;
        let writer = scope.spawn(move || {
            shared.receive(&renewal, || {
                entered.send(()).unwrap();
                proceed.recv().unwrap();
                Some(117)
            })
        });
        waiting.recv().unwrap();
        session.caps.store(0, Ordering::Release);
        assert!(matches!(session.display.try_lock(), Err(TryLockError::WouldBlock)));
        release.send(()).unwrap();
        session.display.lock().unwrap().reset();
        assert!(writer.join().unwrap());
    });

    assert_eq!(in_flight.active, [(19, 32), (2, 32)]);
    assert!(!session.receive(&zone, || panic!("late previous-session frame")));
    session.caps.store(profile.capabilities, Ordering::Release);
    assert!(
        session.frame(118).is_none(),
        "new permission cannot restore an old snapshot"
    );
    assert!(session.receive(&zone, || Some(121)));
    assert!(session.frame(119).is_none(), "no rollback revival after late arrival");
    let mut next = zone.clone();
    next.expires_at = 300;
    assert!(session.receive(&next, || Some(180)));
    assert!(session.frame(181).unwrap().contains(2));
    session
        .caps
        .store(ALL_CAPABILITIES & !CAP_TERROR_ZONES, Ordering::Release);
    assert!(session.frame(181).is_none());
    session.caps.store(ALL_CAPABILITIES, Ordering::Release);
    assert!(session.frame(182).is_none());
    next.expires_at = 0;
    assert!(session.receive(&next, || panic!("no deadline")));
    assert!(session.frame(u64::MAX).unwrap().contains(2));
}

#[cfg(feature = "world")]
#[test]
fn tz_final_expiry_removes_banner_and_zone_row_while_hud_stays_visible() {
    use crate::presentation::level_banner::{EntryTitles, Inputs, LAYOUT, Presenter};
    use crate::ui::automap::am::draw_terror_lines;
    use d2r_map::generation::automap::terror_info_lines;
    use d2r_ui::assets::{Assets, GameReader};
    use d2r_ui::draw::Tex;
    use d2r_ui::text::Fonts;
    use d2r_ui::ui::{Input, Ui, UiState};
    use std::time::{Duration, Instant};

    let assets = Assets::load(Box::new(GameReader::new().expect("installed files"))).unwrap();
    let mut fonts = Fonts::new(&assets).unwrap();
    let mut ui_state = UiState::default();
    let input = Input::default();
    let titles = EntryTitles::new([(2, "EnteringTheBloodMoor".to_owned())], &Default::default(), None);
    let color = |name: &str| {
        let fields = d2r_ui::jsonc::fields(&assets.layout(LAYOUT), &assets.profile, name).unwrap();
        d2r_ui::style::style_of(&fields["style"]).color
    };
    let normal = color("NameText");
    let terror = color("DesecratedText");
    assert_ne!(normal, terror);
    let mut banner = Presenter::default();
    let session = Session::default();
    session.caps.store(ALL_CAPABILITIES, Ordering::Release);
    let start = Instant::now();
    let mut paint = |seed: u32, elapsed_ms: u64, utc: u64, expect_name: bool, expect_zone: bool| {
        let frame = session.frame(utc);
        let mut u = Ui::new(&assets, &mut fonts, &input, &mut ui_state, 1920, 1080);
        let inputs = Inputs {
            character: "Sage",
            game: Some(seed),
            level: Some(2),
            covered: false,
            now: start + Duration::from_millis(elapsed_ms),
        };
        let (entry, _) = banner.frame(&assets, &titles, inputs, None, frame.as_deref());
        entry.draw(&mut u);
        let ink = |tint: [f32; 4]| {
            u.list
                .quads
                .iter()
                .any(|q| matches!(&q.tex, Tex::Glyphs) && q.tint == tint)
        };
        assert_eq!(ink(normal), expect_name, "ordinary title at {elapsed_ms}ms");
        assert_eq!(ink(terror), expect_zone, "extra title at {elapsed_ms}ms");

        let before = u.list.quads.len();
        d2r_ui::hud::top_right_line(&mut u, 0, "12:00");
        assert!(u.list.quads.len() > before, "the other HUD line still draws");
        let before = u.list.quads.len();
        let lines = frame
            .as_ref()
            .map(|game| {
                terror_info_lines(
                    true,
                    true,
                    2,
                    &game.active,
                    &[],
                    &assets.strings["DesecratedAutomapLevel"],
                    &assets.strings["DesecratedHUDRemainder"],
                )
            })
            .unwrap_or_default();
        assert_eq!(draw_terror_lines(&mut u, 1, &lines), usize::from(expect_zone));
        assert_eq!(u.list.quads.len() > before, expect_zone, "zone row at {elapsed_ms}ms");
    };

    let mut zone = announcement();
    assert!(session.receive(&zone, || Some(119)));
    paint(11, 0, 119, true, true);
    paint(11, 999, 119, true, true);
    // No packet, level change, loading screen or HUD toggle.
    paint(11, 1000, 120, true, false);
    paint(11, 1001, 119, true, false);
    paint(11, 2500, 121, false, false);

    // In the next game the area name stays up with the terror line past its own
    // 2.5 s (retail capture). Expiry removes both before the four-second limit.
    zone.expires_at = 300;
    assert!(session.receive(&zone, || Some(297)));
    paint(12, 5000, 297, true, true);
    paint(12, 7500, 299, true, true);
    paint(12, 8000, 300, false, false);
    paint(12, 8001, 299, false, false);
}

#[cfg(feature = "world")]
#[test]
fn tz_expiry72_open_waypoint_and_audio_retire_without_another_packet() {
    use crate::presentation::{WaypointView, level_banner::in_terror_zone, waypoint::WaypointTables};
    use d2_gs::d2r::TerrorLevel;
    use d2_gs::waypoints::HISTORY_MARKER;
    use d2r_audio::music::{TERROR_ENV, TerrorEdge, TerrorZone as Music};
    use d2r_ui::assets::{Assets, Files, GameReader};
    use d2r_ui::draw::Tex;
    use d2r_ui::text::Fonts;
    use d2r_ui::ui::{Input, Ui, UiState};
    use d2r_ui::waypoints_panel::{Variant, WaypointsAction, WaypointsLayout};

    d2r_assets::gamefiles::require();
    let reader = GameReader::new().expect("installed files");
    let tables = WaypointTables::load(|path| reader.read(path));
    let assets = Assets::load(Box::new(reader)).unwrap();
    let layout = WaypointsLayout::load(&assets, Variant::Expansion).unwrap();
    let icon = assets.sheet(&layout.terror_icon.unwrap().file).unwrap();
    let mut fonts = Fonts::new(&assets).unwrap();
    let mut state = UiState::default();
    let input = Input {
        cursor: [-1., -1.],
        ..Default::default()
    };
    let mut panel = tables.finish(&assets, Variant::Expansion);
    let menu = WaypointView {
        object: 77,
        history: [HISTORY_MARKER, 3, 0, 0, 0, 0, 0, 0],
        current_level: Some(3),
        opened: 1,
        ..Default::default()
    };
    assert!(panel.follow(Some(&menu)));
    let session = Session::default();
    session.caps.store(ALL_CAPABILITIES, Ordering::Release);
    let mut music = Music::default();
    let zone = TerrorZone {
        enabled: true,
        zone_id: 3,
        expires_at: 120,
        levels: [3, 9, 13]
            .map(|level_id| TerrorLevel {
                level_id,
                terror_level: 45,
            })
            .to_vec(),
    };
    assert!(session.receive(&zone, || Some(118)));
    // No new menu, session, area, capability or zone publication between frames.
    for (utc, marker, edge) in [
        (118, true, Some(TerrorEdge::Entered)),
        (119, true, None),
        (120, false, Some(TerrorEdge::Left)),
        (119, false, None),
        (121, false, None),
    ] {
        let frame = session.frame(utc);
        panel.set_terror_game(frame.as_deref());
        assert!(!panel.follow(Some(&menu)));
        assert!(panel.is_open());
        let mut u = Ui::new(&assets, &mut fonts, &input, &mut state, 1680, 945);
        assert_eq!(panel.draw(&mut u), None);
        let markers = u
            .list
            .quads
            .iter()
            .filter(|q| matches!(&q.tex, Tex::Sheet(s) if Arc::ptr_eq(s, &icon)))
            .count();
        assert_eq!(markers, usize::from(marker), "waypoint at {utc}");
        assert_eq!(music.step(in_terror_zone(menu.current_level, frame.as_deref())), edge);
        assert_eq!(music.overlay(), marker.then_some(TERROR_ENV));
        assert!(panel.take_request().is_none());
    }
    // The same server history still permits returning to town.
    panel.on_event(WaypointsAction::Choose {
        waypoint: 0,
        level_id: 1,
    });
    assert_eq!(panel.take_request(), Some(menu.travel_action(1)));
}
