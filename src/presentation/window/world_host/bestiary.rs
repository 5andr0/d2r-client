//! cinema: the Bestiary render view of the client (the page from the Esc menu, its centre 3D view).
//!
//! The view is the d2r-es viewer's (`bestiary_view`, compiled unchanged in the `bestiary3d` crate) and draws
//! with this world host's scene (`WorldFrameHost::bestiary_scene`): device, queue, environment, Standard
//! pipeline, bound windows, lights, display chain and casters are shared; the view's own monster load and offscreen
//! targets are the viewer's. Per redraw, as in the viewer: the UI list, then [`Gfx::bestiary_frame`] (the view's
//! own encoder), then the UI encode and [`Gfx::bestiary_composite`] (the preview under the page's open lists),
//! then [`Gfx::bestiary_presented`] after the present.
//!
//! Off: `D2R_CLIENT_BESTIARY3D=0` (never called; the page shows its list only) or the viewer's
//! `D2R_BESTIARY_VIEW=0`.
//!
//! Sound: the viewer's `audio` on the client's mixer (`d2r-bestiary-view::Audio`), ticked here before the view's
//! frame. The preview's mouse orbit, drag and wheel zoom: `presentation::bestiary_input`. Not in the client yet:
//! DLSS NR of the preview.
use d2r_bestiary_view::bestiary_view::BestiaryView;
use d2r_render::world_frame::WorldFrameHost;
use d2r_ui::overlay::Overlay;

use super::super::Gfx;
use super::WorldSlot;

/// The view of one open world (made on the host's device at the first frame).
#[derive(Default)]
pub(in crate::presentation::window) struct Slot {
    view: Option<BestiaryView>,
    said: bool,
}

/// The viewer's sound seams (one per process: the viewer's sound is a per-thread singleton on the window thread).
static AUDIO: std::sync::Mutex<Option<d2r_bestiary_view::Audio>> = std::sync::Mutex::new(None);

impl Gfx {
    /// The view's frame: it opens with the Bestiary page, loads the selected monster and draws its preview.
    pub(in crate::presentation::window) fn bestiary_frame(&mut self, overlay: &mut Overlay) {
        let WorldSlot::Open(world) = &mut self.world else { return };
        if !d2r_bestiary_view::enabled() {
            return;
        }
        let format = self.config.format;
        let (seed, level) = (world.open.seed, world.open.level.clone());
        let Some((scene, focus)) = world.host.bestiary_scene() else { return };
        if let Ok(mut audio) = AUDIO.lock() {
            audio.get_or_insert_with(Default::default).before_view(overlay, focus);
        }
        let slot = &mut world.bestiary;
        let view = slot.view.get_or_insert_with(|| {
            // The stage child (camp stand-in, cached ladder): this executable's stage verb, the camp on this world's plan.
            d2r_bestiary_view::stage::host(seed, &level);
            let mut view = BestiaryView::new(format);
            view.prepare_ui(&scene.dev.device, &scene.dev.queue);
            view
        });
        if let Err(e) = d2r_bestiary_view::frame(overlay, view, &super::world_root(), scene, focus)
            && !std::mem::replace(&mut slot.said, true)
        {
            eprintln!("d2r-client bestiary3d: {e}; the render view is not drawn");
        }
    }

    /// The preview into the page's render-view rect, after the UI encode (viewer `BestiaryUi::encode`).
    pub(in crate::presentation::window) fn bestiary_composite(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        list: &d2r_ui::draw::DrawList,
        atlas: &d2r_ui::text::Atlas,
        w: u32,
        h: u32,
    ) {
        let WorldSlot::Open(world) = &mut self.world else { return };
        if let Some(view) = world.bestiary.view.as_mut() {
            view.composite(&self.device, &self.queue, enc, target, list, atlas, w, h);
        }
    }

    /// After the present (the cinematic backdrop's frame pacing, viewer main loop).
    pub(in crate::presentation::window) fn bestiary_presented(&mut self) {
        if let WorldSlot::Open(world) = &mut self.world
            && let Some(view) = world.bestiary.view.as_mut()
        {
            view.presented();
        }
    }

    /// Play level ambience and music
    /// of the server's `level` (levels.txt Id, the confirmed `world_level`), on the client's mixer through the hosted
    /// `audio` (`host_area_tick`), per frame on the window thread (the sound's thread). Without an open world
    /// or a level, one tick with no level stops the bed and fades the song out. Off: `D2R_CLIENT_AREA_SOUND=0`.
    pub(in crate::presentation::window) fn area_sound(&mut self, level: Option<u16>) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        static LAST: std::sync::Mutex<Option<(std::time::Instant, crate::world_feed::WorldIdentity, [f32; 3], u16)>> = std::sync::Mutex::new(None);
        if !*ON.get_or_init(|| area_sound_on(std::env::var("D2R_CLIENT_AREA_SOUND").ok().as_deref())) {
            return;
        }
        let open = match &mut self.world {
            WorldSlot::Open(world) => world
                .host
                .bestiary_scene()
                .map(|(_, focus)| (world.identity, focus, world.open.level.parse::<u16>().ok())),
            _ => None,
        };
        let Ok(mut last) = LAST.lock() else { return };
        let now = std::time::Instant::now();
        // A world/act swap without an intervening closed tick must retire the outgoing
        // area's ambience and Terror Zone state before starting the new world.
        if let Some((identity, _, _)) = open
            && last.as_ref().is_some_and(|(_, prev_id, _, _)| *prev_id != identity)
            && let Some((t, _, prev_at, _)) = last.take()
        {
            tick_area(prev_at, now.duration_since(t).as_secs_f32().min(0.1), None, None);
        }
        let resolved = match open {
            // Keep the last confirmed level of this world (or its numeric open level) while it stays open so a
            // transient None snapshot.world_level across wilderness rooms never kills ambience, emitters or missile SFX.
            Some((identity, at, open_level)) => level
                .or_else(|| last.as_ref().map(|(_, _, _, prev)| *prev))
                .or(open_level)
                .map(|lvl| (identity, at, lvl)),
            None => None,
        };
        match resolved {
            Some((identity, at, lvl)) => {
                let dt = last.map_or(0.0, |(t, _, _, _)| now.duration_since(t).as_secs_f32().min(0.1));
                *last = Some((now, identity, at, lvl));
                tick_area(at, dt, Some(lvl), level);
            }
            None => {
                if let Some((t, _, at, _)) = last.take() {
                    tick_area(at, now.duration_since(t).as_secs_f32().min(0.1), None, None);
                }
            }
        }
    }
}

/// The hosted music director samples its switch synchronously. Supply confirmed
/// membership just for this tick, leaving the renderer's preview switch alone.
/// The ambience fallback (last room / open map) cannot trigger a new entry sound.
fn tick_area(at: [f32; 3], dt: f32, ambience: Option<u16>, confirmed: Option<u16>) {
    use d2r_audio::music as music;

    let tick = || d2r_bestiary_view::audio::host_area_tick(at, dt, ambience.map(i64::from));
    if !crate::ruleset::d2r() {
        return tick();
    }
    let previous = music::terror_zone();
    let game = crate::server_caps::terror_game();
    // Keep the visit on the window thread alongside the hosted mixer. A
    // no-ambience tick ends it even if the announcement is still current.
    thread_local! {
        static ENTRY: std::cell::RefCell<crate::presentation::terror_entry::TerrorEntry> = Default::default();
    }
    let active = ENTRY.with_borrow_mut(|entry| entry.step(ambience, confirmed, game.as_deref()));
    music::set_terror_zone(active);
    tick();
    music::set_terror_zone(previous);
}

/// Resolve the hero's confirmed level even when `snapshot.world_level`
/// (`ClientWorld::current_level`) is `None` because revealed rooms span 2+ adjacent levels (e.g. Rogue Encampment
/// near Blood Moor, Lut Gholein near Rocky Waste/Sewers). Without this fallback, `area_sound(None)` stopped town
/// ambience and faded out town music to complete silence whenever two levels were revealed at once.
pub(in crate::presentation::window) fn area_sound_level(snapshot: &crate::presentation::Snapshot) -> Option<u16> {
    snapshot.world_level.or_else(|| {
        let pos = snapshot.world_pointer.as_ref()?.player?;
        let rooms: Vec<(u8, u16, u16)> = snapshot.world_rooms.iter().map(|r| (r.level, r.tile_x, r.tile_y)).collect();
        crate::portal_pick::level_at(&rooms, (pos.x, pos.y))
    })
}

/// bug 3: the area sound switch (default on; `0` off).
fn area_sound_on(value: Option<&str>) -> bool {
    value != Some("0")
}

#[cfg(test)]
mod area_sound_tests {
    #[test]
    #[ignore = "isolated native 95032 process, installed banner and synchronous entry cue solo"]
    fn installed_e0_entry_banner_and_hosted_cue_follow_confirmed_visit() {
        use crate::{play::movement::MovementLane, presentation::{level_banner, tables::Tables}, ruleset, wire::Wire, world::ClientWorld};
        use d2_gs::d2gs::WorldEvent;
        use d2_gs::d2r::{CAP_TERROR_ZONES, Event, TERROR_ZONE, TerrorLevel, TerrorZone};
        use d2r_audio::{mix::Mixer, music};
        use d2r_bestiary_view::audio as host;
        use d2r_ui::{assets::{Assets, GameReader}, draw::Tex, text::Fonts, ui::{Input, Ui, UiState}};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

        let module = module_path!().split_once("::").unwrap().1;
        let case = format!("{module}::installed_e0_entry_banner_and_hosted_cue_follow_confirmed_visit");
        let args: Vec<_> = std::env::args().skip(1).collect();
        assert_eq!(args, ["realm", "--ignored", "--exact", "--test-threads=1", "--nocapture", case.as_str(), "--", "--d2r"]);
        assert_eq!(std::env::var("D2R_AUDIO_SOLO").as_deref(), Ok(music::TERROR_ENTER_SOUND));
        assert_eq!(std::env::var("D2R_AUDIO_ASYNC_LOAD").as_deref(), Ok("0"));
        for key in ["D2R_MUSIC_SCRIPT", "D2R_MUSIC_STINGER", "D2R_CLIENT_LEVEL_BANNER_DUMP"] {
            assert!(std::env::var_os(key).is_none(), "unset {key}");
        }
        ruleset::startup_args().unwrap();
        d2r_assets::gamefiles::require();
        assert!(!d2r_assets::gamefiles::offline());
        ruleset::bind_installed_profile().unwrap();
        let profile = ruleset::game_profile();
        assert_eq!(profile.build, 95032);
        assert_ne!(profile.capabilities & CAP_TERROR_ZONES, 0);
        ruleset::set_negotiated_caps(profile.capabilities);
        assert!(crate::server_caps::terror_game().is_none());

        let reader = GameReader::new().unwrap();
        let tables = Tables::load(&reader);
        let assets = Assets::load(Box::new(reader)).unwrap();
        let mut fonts = Fonts::new(&assets).unwrap();
        let mut state = UiState::default();
        let idle = Input::default();
        let mut banner = level_banner::Presenter::default();
        let layout = assets.layout(level_banner::LAYOUT);
        let fields = |widget: &str| d2r_ui::jsonc::fields(&layout, &assets.profile, widget).unwrap();
        let panel = fields(level_banner::PANEL);
        let name = level_banner::Look::from_assets(&assets).unwrap();
        // Only geometry and style are used for the reference glyphs.
        let extra = level_banner::Look::of(&panel, &fields("DesecratedText")).unwrap();
        let notification = assets.text("@EnteringDesecratedLevelNotification");
        assert_eq!(notification, "Terrorized");

        let mixer = Arc::new(Mutex::new(Mixer::new(48_000, [4, 40])));
        host::host(Some(mixer.clone()));
        assert!(host::enabled());
        music::set_music_enabled(false);
        assert!(!music::terror_zone());
        let movement = MovementLane::new(None, true, false);
        let deadline = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 600;
        let announce = |wire: &mut Wire, world: &mut ClientWorld, expires_at: Option<u64>| {
            let zone = TerrorZone {
                enabled: expires_at.is_some(),
                zone_id: if expires_at.is_some() { 2 } else { 0 },
                expires_at: expires_at.unwrap_or(0),
                levels: if expires_at.is_some() {
                    vec![TerrorLevel { level_id: 2, terror_level: 45 }, TerrorLevel { level_id: 3, terror_level: 45 }]
                } else {
                    vec![]
                },
            };
            let raw = Event::TerrorZone(zone.clone()).encode().unwrap();
            let event = WorldEvent::Other(TERROR_ZONE);
            wire.before_world(world, &event);
            world.apply(&event);
            assert!(wire.play_step(world, &event, &raw, 0, &movement).is_none());
            assert_eq!(wire.refused, 0);
            assert_eq!(wire.publish().native.terror_zone.as_ref(), Some(&zone));
            assert_eq!(crate::server_caps::terror_game().is_some(), zone.enabled);
        };

        // Script only the room observations. Both consumers read the published
        // membership independently, in the same order as the window.
        let start = Instant::now();
        let mut frame = |ms: u64, game: Option<u32>, ambience: Option<u16>, level: Option<u16>, terrorized: bool, cue: bool| {
            let before = mixer.lock().unwrap().stats.started;
            super::tick_area([1000.0, 0.0, 1000.0], 0.1, ambience, level);
            assert!(!music::terror_zone() && !music::music_enabled());
            let i = level_banner::Inputs {
                character: "Wren", game, level, covered: false, now: start + Duration::from_millis(ms),
            };
            let zone = crate::server_caps::terror_game();
            let (entry, _) = banner.frame(&assets, tables.level_entries(), i, None, zone.as_deref());
            let mut u = Ui::new(&assets, &mut fonts, &idle, &mut state, 1920, 1080);
            entry.draw(&mut u);
            let split = u.mark();
            let mut reference = |look: &level_banner::Look, text: &str| {
                let first = u.mark();
                level_banner::draw(&mut u, look, text);
                assert!(u.list.quads[first..].iter().any(|q| matches!(&q.tex, Tex::Glyphs)));
            };
            if let Some(id) = level {
                reference(&name, tables.level_entries().title(id, None).unwrap());
            }
            if terrorized {
                reference(&extra, &notification);
            }
            let glyphs = |quads: &[d2r_ui::draw::Quad]| {
                quads.iter().filter(|q| matches!(&q.tex, Tex::Glyphs))
                    .map(|q| (q.src, q.dst, q.tint)).collect::<Vec<_>>()
            };
            let (actual, expected) = u.list.quads.split_at(split);
            assert_eq!(glyphs(actual), glyphs(expected), "banner at {ms} ms");

            // No second host tick before the isolated voice has yielded PCM.
            let mut m = mixer.lock().unwrap();
            assert_eq!(m.stats.started, before + u64::from(cue), "starts at {ms} ms");
            assert_eq!(m.active(), usize::from(cue));
            if cue {
                let mut onset = None;
                let mut energy = 0.0;
                let mut frames = 0_usize;
                for _ in 0..600 {
                    let pcm = m.pull(800).unwrap();
                    assert_eq!(pcm.len(), 1600);
                    assert!(pcm.iter().all(|s| s.is_finite()));
                    if let Some(n) = pcm.iter().position(|s| s.abs() > 1e-6) {
                        onset.get_or_insert(frames + n / 2);
                    }
                    energy += pcm.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
                    frames += 800;
                    if m.active() == 0 {
                        break;
                    }
                }
                let onset = onset.expect("silent entry cue");
                let rms = (energy / (2 * frames) as f64).sqrt();
                assert!(rms > 1e-6);
                eprintln!("paired entry game={game:?} level={level:?} rate=48000 onset_frame={onset} frames={frames} rms={rms}");
            } else {
                let pcm = m.pull(800).unwrap();
                assert_eq!(pcm.len(), 1600);
                assert!(pcm.iter().all(|&s| s == 0.0), "unexpected PCM at {ms} ms");
            }
            eprintln!("paired t_ms={ms} game={game:?} level={level:?} terrorized={terrorized} glyph_quads={split} starts={}", m.stats.started);
            assert_eq!(m.active(), 0);
            assert_eq!(m.stats.started, m.stats.finished);
            assert_eq!((m.stats.rejected, m.stats.stolen, m.stats.underrun_frames), (0, 0, 0));
        };

        let mut world = ClientWorld::new("Wren");
        let mut wire = Wire::new();
        announce(&mut wire, &mut world, Some(deadline));
        frame(0, Some(11), Some(2), None, false, false);
        frame(100, Some(11), Some(2), Some(2), true, true);
        announce(&mut wire, &mut world, Some(deadline + 1));
        frame(200, Some(11), Some(2), Some(2), true, false);
        frame(300, Some(11), Some(2), None, false, false);
        frame(400, Some(11), Some(3), Some(3), true, false);
        announce(&mut wire, &mut world, None);
        frame(500, Some(11), Some(3), Some(3), false, false);
        announce(&mut wire, &mut world, Some(deadline + 2));
        frame(600, Some(11), Some(2), Some(2), true, true);

        // Disconnect while active, without a final clear packet.
        ruleset::set_negotiated_caps(0);
        frame(700, None, None, None, false, false);
        ruleset::set_negotiated_caps(profile.capabilities);
        assert!(crate::server_caps::terror_game().is_none());
        let mut world = ClientWorld::new("Wren");
        let mut wire = Wire::new();
        frame(800, Some(12), Some(2), Some(2), false, false);
        announce(&mut wire, &mut world, Some(deadline));
        frame(900, Some(12), Some(3), Some(3), true, true);
        frame(1000, Some(12), Some(3), Some(3), true, false);
        ruleset::set_negotiated_caps(0);
        frame(1100, None, None, None, false, false);
        assert_eq!(mixer.lock().unwrap().stats.started, 3);
        host::shutdown();
    }

    #[test]
    #[ignore = "isolated native 95032 host, synchronous daytime wilderness solo and advancing UTC"]
    fn installed_95032_deadline_restores_hosted_ambience_without_a_packet() {
        use crate::{play::movement::MovementLane, ruleset, wire::Wire, world::ClientWorld};
        use d2_gs::d2gs::WorldEvent;
        use d2_gs::d2r::{CAP_TERROR_ZONES, Event, TERROR_ZONE, TerrorLevel, TerrorZone};
        use d2r_audio::{mix::Mixer, music, tables::Phase};
        use d2r_bestiary_view::audio as host;
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        // The native ruleset and audio host are process-wide. The solo admits only
        // Blood Moor's ordinary bed, excluding the entry cue and desecrated bed.
        let module = module_path!().split_once("::").unwrap().1;
        let case = format!("{module}::installed_95032_deadline_restores_hosted_ambience_without_a_packet");
        let args: Vec<_> = std::env::args().skip(1).collect();
        assert_eq!(
            args,
            ["realm", "--ignored", "--exact", "--test-threads=1", "--nocapture", case.as_str(), "--", "--d2r"]
        );
        assert_eq!(std::env::var("D2R_AUDIO_SOLO").as_deref(), Ok("scene_wilderness_day"));
        assert_eq!(std::env::var("D2R_AUDIO_ASYNC_LOAD").as_deref(), Ok("0"));
        ruleset::startup_args().unwrap();
        d2r_assets::gamefiles::require();
        assert!(!d2r_assets::gamefiles::offline());
        ruleset::bind_installed_profile().unwrap();
        let profile = ruleset::game_profile();
        assert_eq!(profile.build, 95032);
        assert_ne!(profile.capabilities & CAP_TERROR_ZONES, 0);
        ruleset::set_negotiated_caps(profile.capabilities);

        let mixer = Arc::new(Mutex::new(Mixer::new(48_000, [4, 40])));
        host::host(Some(mixer.clone()));
        assert!(host::enabled());
        music::set_music_enabled(false);
        music::set_terror_zone(false);
        host::host_set_phase(Phase::Day);
        let tick = || {
            super::tick_area([1000.0, 0.0, 1000.0], 1.0 / 60.0, Some(2), Some(2));
            assert!(!music::music_enabled());
            assert!(!music::terror_zone(), "host leaked the temporary visit flag");
        };

        // A fresh mixer assigns ID 1 to its first voice. Establish an audible
        // loop before E0 so a missing entry tick cannot masquerade as silence.
        tick();
        let baseline = {
            let mut m = mixer.lock().unwrap();
            assert_eq!((m.stats.started, m.active()), (1, 1));
            let mut energy = 0.0;
            for _ in 0..60 {
                let pcm = m.pull(800).unwrap();
                assert_eq!(pcm.len(), 1600);
                assert!(pcm.iter().all(|s| s.is_finite()));
                energy += pcm.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
            }
            let rms = (energy / 96_000.0_f64).sqrt();
            assert!(rms > 1e-6 && m.joinable(1) && !m.pending(1));
            assert_eq!(m.looped(1), Some(true));
            rms
        };

        // Feed exactly one negotiated announcement through the connected client's
        // world observer. Start the UTC window after opening the installed host.
        let mut world = ClientWorld::new("Wren");
        let mut wire = Wire::new();
        let movement = MovementLane::new(None, true, false);
        let deadline = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 3;
        let end = UNIX_EPOCH + Duration::from_secs(deadline);
        let zone = TerrorZone {
            enabled: true,
            zone_id: 2,
            expires_at: deadline,
            levels: vec![TerrorLevel { level_id: 2, terror_level: 45 }],
        };
        let raw = Event::TerrorZone(zone.clone()).encode().unwrap();
        let event = WorldEvent::Other(TERROR_ZONE);
        wire.before_world(&world, &event);
        world.apply(&event);
        assert!(wire.play_step(&mut world, &event, &raw, 0, &movement).is_none());
        assert_eq!(wire.refused, 0);
        let view = wire.publish();
        assert_eq!(view.native.terror_zone.as_ref(), Some(&zone));
        assert!(crate::server_caps::terror_game().is_some());
        tick();
        {
            let mut m = mixer.lock().unwrap();
            assert!(!m.joinable(1), "entry tick failed to stop the ordinary bed");
            // Drain the table-driven fade without another host tick or a manual stop.
            for _ in 0..600 {
                if m.active() == 0 {
                    break;
                }
                assert!(m.pull(800).unwrap().iter().all(|s| s.is_finite()));
            }
            assert_eq!((m.stats.started, m.stats.finished, m.active()), (1, 1, 0));
            let quiet = m.pull(800).unwrap();
            assert_eq!(quiet.len(), 1600);
            assert!(quiet.iter().all(|&x| x == 0.0));
            eprintln!("single E0 baseline_rms={baseline} entry stopped voice=1 silent_frames=800");
        }

        // The very first deadline consumer must be the normal host tick. Keep
        // the same mixer, room, phase, published view and capabilities throughout.
        let wait = end.duration_since(SystemTime::now()).expect("missed the active UTC window");
        assert!(wait <= Duration::from_secs(3));
        std::thread::sleep(wait);
        assert!(SystemTime::now() >= end);
        tick();
        {
            let m = mixer.lock().unwrap();
            assert_eq!((m.stats.started, m.stats.finished, m.active()), (2, 1, 1));
            assert!(m.joinable(2) && !m.pending(2));
            assert_eq!(m.looped(2), Some(true));
        }
        assert!(crate::server_caps::terror_game().is_none());
        assert_eq!(ruleset::negotiated_caps(), profile.capabilities);
        assert!(Arc::ptr_eq(&view, &wire.publish()));

        let mut onset = None;
        let mut energy = 0.0;
        for frame in 0..60 {
            if frame != 0 {
                tick();
            }
            let mut m = mixer.lock().unwrap();
            let samples = m.pull(800).unwrap();
            assert_eq!(samples.len(), 1600);
            assert!(samples.iter().all(|s| s.is_finite()));
            if let Some(i) = samples.iter().position(|s| s.abs() > 1e-6) {
                onset.get_or_insert(frame * 800 + i / 2);
            }
            energy += samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
        }
        let rms = (energy / 96_000.0_f64).sqrt();
        assert!(rms > 1e-6, "ordinary bed silent after UTC expiry, rms={rms}");
        {
            let m = mixer.lock().unwrap();
            assert!(m.bus_states().iter().any(|(id, _)| id == "sfx/ambient/scene-2d_hd"));
            assert_eq!((m.stats.started, m.stats.finished, m.active()), (2, 1, 1));
            assert_eq!((m.stats.rejected, m.stats.stolen, m.stats.underrun_frames), (0, 0, 0));
        }
        let onset = onset.expect("no audible sample from the restored loop");
        eprintln!("restored voice=2 rate=48000 onset_frame={onset} frames=48000");
        eprintln!("single E0 deadline={deadline} first expired tick restored scene_wilderness_day rms={rms}");
        super::tick_area([1000.0, 0.0, 1000.0], 1.0 / 60.0, None, None);
        host::shutdown();
        ruleset::set_negotiated_caps(0);
    }

    #[test]
    #[ignore = "isolated native 95032 process, installed outdoor lighting and advancing UTC"]
    fn installed_95032_deadline_fades_to_act_one_night_without_a_packet() {
        use crate::{play::movement::MovementLane, presentation::terror_entry::TerrorEntry, ruleset, wire::Wire, world::ClientWorld};
        use d2_gs::d2gs::WorldEvent;
        use d2_gs::d2r::{CAP_TERROR_ZONES, Event, TERROR_ZONE, TerrorLevel, TerrorZone};
        use d2r_map::environment::{self as env, BoxFlags, EnvironmentData, TimeOfDay};
        use d2r_map::vis_event::VisEvent::Desecrated;
        use d2r_render::map_vis_event::VisEventLayer;
        use std::sync::Arc;
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        let module = module_path!().split_once("::").unwrap().1;
        let case = format!("{module}::installed_95032_deadline_fades_to_act_one_night_without_a_packet");
        let args: Vec<_> = std::env::args().skip(1).collect();
        assert_eq!(
            args,
            ["realm", "--ignored", "--exact", "--test-threads=1", "--nocapture", case.as_str(), "--", "--d2r"]
        );
        ruleset::startup_args().unwrap();
        d2r_assets::gamefiles::require();
        assert!(!d2r_assets::gamefiles::offline());
        ruleset::bind_installed_profile().unwrap();
        let profile = ruleset::game_profile();
        assert_eq!(profile.build, 95032);
        assert_ne!(profile.capabilities & CAP_TERROR_ZONES, 0);
        ruleset::set_negotiated_caps(profile.capabilities);

        let path = "data/hd/env/biome/act1_outdoors.json";
        let mut data = EnvironmentData::load(&[path], &mut env::file_reader(Default::default())).unwrap();
        let mut layer = VisEventLayer::default();
        layer.load(std::path::Path::new("."), &mut data);
        assert!(layer.notes.is_empty(), "{:?}", layer.notes);
        let def = &layer.map.as_ref().unwrap().events[&Desecrated];
        assert_eq!((def.in_seconds, def.out_seconds), (3.5, 3.5));
        let biome = &data.biomes[path];
        let weights = env::time_of_day_weights(TimeOfDay::Night as usize, 0.5);
        let night = env::time_of_day_contexts(biome, &weights).unwrap();
        let flags = BoxFlags { global_lights: true, ibl: true };
        let mut visit = TerrorEntry::default();

        // Fixed night and an uncontested slot. Match the window's membership
        // read before the environment step, then push onto fresh clock contexts.
        // UTC controls membership only. Frame deltas drive the installed fades.
        let mut frame = |expected: bool, ticks: u32| {
            let game = crate::server_caps::terror_game();
            let active = visit.step(Some(2), Some(2), game.as_deref());
            assert_eq!(active, expected);
            if active {
                layer.start(Desecrated, false);
            } else {
                layer.stop(Desecrated, false);
            }
            layer.step(0.125);
            let mut ctx = night.clone();
            assert_eq!(layer.push(&mut ctx, &data, biome), ticks != 0);
            let weight = ticks as f32 / 28.0;
            assert_eq!(layer.status(), (ticks != 0).then_some((Desecrated, weight, expected)));
            let light = env::blend(&data.profiles, &ctx, flags).unwrap();
            assert!((light.ibl_intensity - (0.1 + 0.55 * weight)).abs() < 1e-5);
            assert!((light.key_power - (4.5 + 3.5 * weight)).abs() < 1e-5);
            light
        };
        let baseline = frame(false, 0);

        let mut world = ClientWorld::new("Wren");
        let mut wire = Wire::new();
        let movement = MovementLane::new(None, true, false);
        let deadline = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 3;
        let end = UNIX_EPOCH + Duration::from_secs(deadline);
        let zone = TerrorZone {
            enabled: true,
            zone_id: 2,
            expires_at: deadline,
            levels: vec![TerrorLevel { level_id: 2, terror_level: 45 }],
        };
        let raw = Event::TerrorZone(zone.clone()).encode().unwrap();
        let event = WorldEvent::Other(TERROR_ZONE);
        wire.before_world(&world, &event);
        world.apply(&event);
        assert!(wire.play_step(&mut world, &event, &raw, 0, &movement).is_none());
        assert_eq!(wire.refused, 0);
        let view = wire.publish();
        assert_eq!(view.native.terror_zone.as_ref(), Some(&zone));
        for n in 1..=28 {
            frame(true, n);
        }
        let wait = end.duration_since(SystemTime::now()).expect("missed the active UTC window");
        assert!(wait <= Duration::from_secs(3));
        std::thread::sleep(wait);
        assert!(SystemTime::now() >= end);
        // No poll, publication, room switch or additional E0 before this frame.
        for n in (1..28).rev() {
            frame(false, n);
        }
        assert_eq!(frame(false, 0), baseline);
        assert_eq!(frame(false, 0), baseline);
        assert_eq!(ruleset::negotiated_caps(), profile.capabilities);
        assert!(Arc::ptr_eq(&view, &wire.publish()));
        eprintln!("single E0 deadline={deadline} Act I night restored after 28 x 125 ms fade steps");
        ruleset::set_negotiated_caps(0);
    }

    /// ZIP 7: the connected game's level music and ambience run by default; only `0` turns them off.
    #[test]
    fn area_sound_is_on_by_default() {
        assert!(super::area_sound_on(None));
        assert!(super::area_sound_on(Some("1")));
        assert!(!super::area_sound_on(Some("0")));
    }

    /// when rooms from two adjacent levels are revealed simultaneously
    /// (`world_level == None`, e.g. Lut Gholein + Rocky Waste or Rogue Encampment + Blood Moor), `area_sound_level`
    /// still resolves the hero's room level instead of silencing town music and ambience.
    #[test]
    fn area_sound_level_resolves_multi_level_revealed_rooms() {
        use d2_gs::{area_state::RoomMessage, d2gs::Position};
        let mut s = crate::presentation::Snapshot::default();
        s.world_level = None;
        s.world_rooms = vec![
            RoomMessage { tile_x: 1000, tile_y: 1000, level: 40, added: true },
            RoomMessage { tile_x: 1040, tile_y: 1000, level: 41, added: true },
        ];
        s.world_pointer = Some(std::sync::Arc::new(crate::world_pointer::PointerSnapshot {
            player: Some(Position { x: 5025, y: 5025 }),
            ..Default::default()
        }));
        assert_eq!(super::area_sound_level(&s), Some(40), "hero in Lut Gholein room with Rocky Waste revealed");
        s.world_pointer = Some(std::sync::Arc::new(crate::world_pointer::PointerSnapshot {
            player: Some(Position { x: 5225, y: 5025 }),
            ..Default::default()
        }));
        assert_eq!(super::area_sound_level(&s), Some(41), "hero stepped into Rocky Waste room");
    }

    #[cfg(d2r_private_overlay)]
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/world_host/_hook_bestiary_tests.rs"));
}
