//! Character select keeps the roster alive while an installed cinema screen owns input.
//!
//! The character roster is silent by default. Credits use the `jukeboxManaged` player.
//! Returning to the roster fades out any playing song using the row's `Fade Out` value.
//! Which other screens use the jukebox remains uncertain. `D2R_ROSTER_SILENT=0` enables roster music.
use super::{Frontend, Pointer, Screen, SelectEvent};
use d2r_cinema::{
    CinemaEvent, CinemaScreen, Keys,
    jukebox::{self, Jukebox},
};
use d2r_ui::assets::Assets;
use d2r_ui::frontend::modal::Modal;
use std::collections::HashSet;
use winit::event::ElementState;
use winit::keyboard::{Key, NamedKey, PhysicalKey};

pub(super) fn available(front: &Frontend) -> bool {
    front.screen == Screen::Select
        && !front.exit
        && front.login.is_none()
        && !front.busy
        && front.notice.is_none()
        && front.private_play.is_none()
        && front.queue.is_none()
        && front.join_wait.is_none()
        && !front.return_fence.returning()
        && !front.select.modal_open()
}

/// Off switch of the silent roster (module note).
fn roster_silent() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_ROSTER_SILENT").map(|v| v.trim() != "0").unwrap_or(true))
}

#[derive(Default)]
pub(super) struct Host {
    pub screen: Option<CinemaScreen>,
    // Only the visible roster or its open cinema screen may own the jukebox.
    roster_music: Option<Jukebox>,
    keys: Keys,
    // A held cinema key can still repeat after Escape returns to the roster.
    held: HashSet<PhysicalKey>,
}

impl Host {
    pub fn open(&mut self, action: SelectEvent, assets: &Assets) -> Result<(), String> {
        let mut screen = match action {
            SelectEvent::Cinematics => d2r_cinema::open_cinematics(assets)?,
            SelectEvent::Credits => d2r_cinema::open_credits(assets)?,
            _ => return Ok(()),
        };
        screen.jukebox = self.roster_music.take().or_else(|| jukebox::enabled().then(Jukebox::new));
        self.screen = Some(screen);
        Ok(())
    }

    pub fn close(&mut self) {
        if let Some(mut screen) = self.screen.take() {
            self.roster_music = screen.jukebox.take();
        }
        self.keys = Keys::default();
    }

    pub fn leave_roster(&mut self) {
        self.close();
        self.roster_music = None;
    }

    pub fn finish_frame(&mut self, fullscreen: bool, event: Option<CinemaEvent>, pointer: &mut Pointer, notice: &mut Option<Modal>) {
        let close = match event {
            Some(CinemaEvent::Closed) => true,
            Some(CinemaEvent::Error(error)) if self.covers_screen() => {
                // Credits retains its failing background, so dismiss it before reporting once.
                *notice = Some(Modal::message(error));
                true
            }
            Some(CinemaEvent::Error(error)) => {
                // A failed film already returned to its menu.
                eprintln!("realm cinematic: {error}");
                false
            }
            None => false,
        };
        if close {
            self.close();
        }
        if close || fullscreen != self.covers_screen() {
            pointer.cut_cinema_gesture();
        }
    }

    pub fn tick_roster(&mut self) {
        self.tick_roster_as(!roster_silent() && jukebox::enabled());
    }

    /// One roster frame: `wanted` starts or keeps the jukebox; otherwise a song the Credits left fades out and no
    /// jukebox is made (module note).
    fn tick_roster_as(&mut self, wanted: bool) {
        if wanted {
            self.roster_music.get_or_insert_with(Jukebox::new).tick(true);
        } else if let Some(music) = &mut self.roster_music {
            music.tick(false);
        }
    }

    pub fn covers_screen(&self) -> bool {
        self.screen.as_ref().is_some_and(CinemaScreen::covers_screen)
    }

    pub fn frame_keys(&mut self) -> Keys {
        let keys = std::mem::take(&mut self.keys);
        self.keys.down_held = keys.down_held;
        keys
    }

    pub fn focus_lost(&mut self) {
        self.keys = Keys::default();
        self.held.clear();
    }

    pub fn key(&mut self, owns_input: bool, physical: PhysicalKey, key: &Key, state: ElementState, repeat: bool) -> bool {
        let pressed = state == ElementState::Pressed;
        let captured = if pressed {
            if owns_input {
                self.held.insert(physical);
            } else if !repeat {
                self.held.remove(&physical);
            }
            self.held.contains(&physical)
        } else {
            self.held.remove(&physical)
        };
        if owns_input {
            match key.as_ref() {
                Key::Named(NamedKey::ArrowDown) => self.keys.down_held = pressed,
                Key::Named(NamedKey::Escape) if pressed && !repeat => self.keys.escape = true,
                Key::Named(NamedKey::Enter) if pressed && !repeat => self.keys.enter = true,
                Key::Named(NamedKey::Space) if pressed && !repeat => self.keys.space = true,
                _ => {}
            }
        }
        owns_input || captured
    }
}

impl Pointer {
    /// Discard edges and any later release belonging to the departing layer.
    pub(super) fn cut_cinema_gesture(&mut self) {
        self.ignore_left_release |= self.down;
        self.down = false;
        self.pressed = false;
        self.released = false;
        self.wheel = 0;
    }

    pub(super) fn left(&mut self, state: ElementState) {
        let ignore_release = std::mem::take(&mut self.ignore_left_release);
        self.down = state == ElementState::Pressed;
        if self.down {
            self.pressed = true;
        } else if !ignore_release {
            self.released = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn cinema_consumes_edges_holds_and_repeats_until_release() {
        let mut host = Host::default();
        let mut pointer = Pointer::default();
        for (code, name, expected) in [
            (
                KeyCode::Escape,
                NamedKey::Escape,
                Keys {
                    escape: true,
                    ..Keys::default()
                },
            ),
            (
                KeyCode::Enter,
                NamedKey::Enter,
                Keys {
                    enter: true,
                    ..Keys::default()
                },
            ),
            (
                KeyCode::Space,
                NamedKey::Space,
                Keys {
                    space: true,
                    ..Keys::default()
                },
            ),
        ] {
            let physical = PhysicalKey::Code(code);
            let key = Key::Named(name);
            assert!(host.key(true, physical, &key, ElementState::Pressed, false));
            assert_eq!(host.frame_keys(), expected);
            assert!(host.key(true, physical, &key, ElementState::Pressed, true));
            assert_eq!(host.frame_keys(), Keys::default());
            host.close();
            assert!(host.key(false, physical, &key, ElementState::Pressed, true));
            assert!(host.key(false, physical, &key, ElementState::Released, false));
            assert!(!host.key(false, physical, &key, ElementState::Pressed, false));
        }
        let arrow = PhysicalKey::Code(KeyCode::ArrowDown);
        let down = Key::Named(NamedKey::ArrowDown);
        assert!(host.key(true, arrow, &down, ElementState::Pressed, false));
        assert!(host.frame_keys().down_held && host.frame_keys().down_held);
        assert!(host.key(true, arrow, &down, ElementState::Released, false));
        assert!(!host.frame_keys().down_held);
        host.key(true, arrow, &down, ElementState::Pressed, false);
        host.focus_lost();
        assert!(!host.frame_keys().down_held);
        pointer.left(ElementState::Pressed);
        pointer.cut_cinema_gesture();
        pointer.left(ElementState::Released);
        assert!(!pointer.down && !pointer.pressed && !pointer.released);
        pointer.left(ElementState::Pressed);
        pointer.left(ElementState::Released);
        assert!(pointer.pressed && pointer.released);
    }

    #[test]
    #[ignore = "requires the installed front-end layouts and credits files"]
    fn both_ribbon_actions_return_the_same_jukebox_and_roster_selection() {
        use d2r_ui::assets::GameReader;
        use d2r_ui::frontend::CharacterRow;
        use d2r_ui::frontend::character_select::RosterTab;
        use d2r_ui::{overlay::Overlay, ui::Input};
        let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
        let mut front = Frontend {
            screen: Screen::Select,
            busy: false,
            ..Default::default()
        };
        let rows: Vec<_> = ["Ab", "Cd"]
            .into_iter()
            .map(|name| CharacterRow {
                name: name.into(),
                class: 1,
                level: 1,
                hardcore: false,
                dead: false,
                expansion: true,
                ladder: false,
                title: None,
            })
            .collect();
        front.rows = rows.iter().cloned().map(|r| (r, 0)).collect();
        front.offline_rows = rows;
        let mut host = Host::default();
        let mut jukebox = Jukebox::new();
        jukebox.note = Some("identity marker".into());
        host.roster_music = Some(jukebox);
        for tab in [RosterTab::Online, RosterTab::Offline] {
            front.select.set_roster(tab);
            front.select.selected = Some(1);
            for action in [SelectEvent::Cinematics, SelectEvent::Credits] {
                let fullscreen = action == SelectEvent::Credits;
                front.on_select(action);
                assert!(available(&front));
                let [event]: [SelectEvent; 1] = std::mem::take(&mut front.host_events).try_into().unwrap();
                host.open(event, &overlay.assets).unwrap();
                assert_eq!(host.covers_screen(), fullscreen);
                assert!(host.roster_music.is_none());
                assert_eq!(
                    host.screen.as_ref().unwrap().jukebox.as_ref().unwrap().note.as_deref(),
                    Some("identity marker")
                );
                let mut event = None;
                let screen = host.screen.as_mut().unwrap();
                // Keep the installed model in real-time mode. Wait-free frames also cover closing a pending load.
                overlay.custom(&Input::default(), 1920, 1080, |ui| {
                    event = screen.draw(
                        ui,
                        Keys {
                            escape: true,
                            ..Keys::default()
                        },
                    );
                });
                assert_eq!(event, Some(CinemaEvent::Closed));
                host.finish_frame(fullscreen, event, &mut Pointer::default(), &mut front.notice);
                assert!(host.screen.is_none());
                assert_eq!(host.roster_music.as_ref().unwrap().note.as_deref(), Some("identity marker"));
                assert_eq!(
                    (front.screen, front.select.roster(), front.select.selected),
                    (Screen::Select, tab, Some(1))
                );
                assert_eq!(front.rows[1].0.name, "Cd");
                assert_eq!(front.offline_rows[1].name, "Cd");
                assert!(front.outbox.is_empty() && front.private_play.is_none());
            }
        }
        host.leave_roster();
        assert!(host.roster_music.is_none());
    }
}

#[cfg(test)]
mod roster_music_tests {
    use super::*;

    /// The roster creates no jukebox and clears the song when the Credits return a jukebox to it.
    /// The off switch restores the earlier behavior of starting a jukebox on the roster.
    #[test]
    fn the_character_roster_starts_no_music() {
        let mut host = Host::default();
        for _ in 0..3 {
            host.tick_roster_as(false);
        }
        assert!(host.roster_music.is_none(), "the roster made a jukebox");
        let mut back = Jukebox::new();
        back.song = Some(jukebox::Song { sound: "jukebox_music_group_hd1".into(), files: [String::new(), String::new()], channel: "music/ui_hd".into(), volume: 112, fade_out: 75 });
        host.roster_music = Some(back);
        host.tick_roster_as(false);
        if jukebox::enabled() {
            assert!(host.roster_music.as_ref().unwrap().song.is_none(), "the Credits' song stops on the roster");
        }
    }
}
