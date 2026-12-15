//! cinema: mouse orbit, drag and wheel zoom of the Bestiary render view through the client's input path.
//!
//! A port of the d2r-es viewer's `Ui::route_bestiary_drag` (map-viewer `ui.rs`) onto the client's
//! one-per-frame `d2r_ui::ui::Input`: the same `d2r_ui` calls (`bestiary_drag_view`, `drag_preview`,
//! `zoom_preview`, the pointer rect, the hidden-button and stats hit tests) and the same constants (the coast time,
//! its travel curve, the velocity limit and the wheel step). A press inside the preview focuses it and starts a drag;
//! the drag owns the pointer until release (also outside the preview), a quick release coasts on; the wheel over the
//! focused preview zooms. A consumed frame reaches the page with no press, hold, release or wheel.
//!
//! The viewer's W / S zoom keys: while the preview is focused and the page's search does not own
//! the keys, a held W / S zooms by `min(dt, 0.06) * 1.7` per frame and a press without a held state by 0.07; the
//! press is taken before the menu's key path (clientui's `ui::menu::key`), as the viewer drops W / S from
//! its pressed keys. The window feeds every W / S event to [`PreviewPointer::key_state`] and offers each press to
//! [`PreviewPointer::take_key`].
//!
//! Difference from the viewer (its window input is richer): the press point is the frame's cursor (the client input
//! carries no press position).
use std::time::Instant;

use d2r_ui::bestiary::{CinematicBackdrop, PreviewRequest, PreviewStage};
use d2r_ui::overlay::{Overlay, Screen};
use d2r_ui::ui::Input;

/// Viewer `BESTIARY_COAST_SECONDS`.
const COAST_SECONDS: f32 = 0.18;
/// Viewer `bestiary_zoom`: one wheel notch (120 units) = 0.13 log zoom.
const WHEEL_STEP: f32 = 0.13;
/// Viewer: a release coasts only with a velocity sample this recent.
const COAST_SAMPLE_SECONDS: f32 = 0.09;
/// Viewer `bestiary_zoom`: the W (zoom in) and S (zoom out) virtual keys.
const VK_W: u16 = b'W' as u16;
const VK_S: u16 = b'S' as u16;

/// Viewer `bestiary_zoom`: the log zoom of the W / S keys this frame (`held` / `tapped`: W, S).
fn key_zoom(held: [bool; 2], tapped: [bool; 2], dt: f32) -> f32 {
    let key = |k: usize| if held[k] { dt.min(0.06) * 1.7 } else if tapped[k] { 0.07 } else { 0. };
    key(0) - key(1)
}

#[derive(Clone, Copy, PartialEq)]
struct Gesture {
    serial: u64,
    output: [u32; 2],
    stage: PreviewStage,
    cinematic: Option<(CinematicBackdrop, bool, bool)>,
}

#[derive(Clone, Copy)]
struct Drag {
    gesture: Gesture,
    cursor: [f32; 2],
    at: Instant,
    velocity: Option<(Instant, [f32; 2])>,
}

struct Coast {
    gesture: Gesture,
    velocity: [f32; 2],
    started: Instant,
    last: Instant,
}

/// Viewer `coast_distance`.
fn coast_distance(elapsed: f32) -> f32 {
    let t = elapsed.clamp(0., COAST_SECONDS);
    t * (1. - 0.5 * t / COAST_SECONDS)
}

/// Viewer `bestiary_preview_focus`.
fn focus(focus: &mut Option<Gesture>, view: Gesture, press_inside: Option<bool>) -> bool {
    match press_inside {
        Some(true) => *focus = Some(view),
        Some(false) => *focus = None,
        None if *focus != Some(view) => *focus = None,
        None => {}
    }
    focus.is_some()
}

/// The pointer state of the Bestiary preview (one per window).
#[derive(Default)]
pub struct PreviewPointer {
    focus: Option<Gesture>,
    drag: Option<Drag>,
    coast: Option<Coast>,
    /// W, S held (every key event of the window).
    held: [bool; 2],
    /// W, S pressed since the last frame and taken from the menu's key path.
    tapped: [bool; 2],
}

/// Route search press before preview drag so clicking directly onto the 3D monster
/// render view after typing in Search immediately blurs search and begins orbiting on the first drag.
/// `D2R_BESTIARY_ORBIT_UX=0` disables.
fn bestiary_orbit_ux_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_BESTIARY_ORBIT_UX").map_or(true, |v| v.trim() != "0"))
}

impl PreviewPointer {
    /// Routes this frame's pointer to the preview before the page sees it. `true`: the preview took the frame's
    /// pointer (`input` then carries the cursor only).
    pub fn route(&mut self, ov: &mut Overlay, input: &mut Input, output: [u32; 2], now: Instant) -> bool {
        if ov.screen != Screen::Bestiary {
            *self = Self { held: self.held, ..Self::default() };
            return false;
        }
        if bestiary_orbit_ux_on() && input.pressed {
            ov.bestiary.route_search_press(&ov.assets, output.map(|v| v as f32), input.cursor);
        }
        let tapped = std::mem::take(&mut self.tapped);
        let previous = self.drag.take();
        let mut consumed = previous.is_some() && !input.pressed;
        // An acknowledged drag survives a transient stage load; the screen, the visible rect and the serial still
        // govern its lifetime (viewer).
        let view = if previous.is_some() {
            ov.bestiary.preview_request().map(PreviewRequest::viewport).filter(|v| v.visible.w >= 1. && v.visible.h >= 1.)
        } else {
            ov.bestiary_drag_view()
        };
        let serial = ov.bestiary.preview_serial();
        let search_blocks = if bestiary_orbit_ux_on() {
            ov.bestiary.search_focused() || ov.bestiary.sound_search_focused()
        } else {
            ov.bestiary.search_focused()
        };
        match view.filter(|view| !search_blocks && view.serial == serial) {
            Some(view) => {
                let gesture = Gesture { serial: view.serial, output, stage: view.stage, cinematic: ov.bestiary.cinematic_gesture() };
                let size = output.map(|v| v as f32);
                let visible = ov.bestiary.preview_pointer_rect(size, view.visible);
                let accepts = |p: [f32; 2]| visible.contains(p) && !ov.bestiary.hidden_preview_button_at(size, p);
                let hover = accepts(input.cursor);
                let continuing = previous.filter(|d| d.gesture == gesture && !input.pressed);
                let press_inside = input.pressed.then(|| accepts(input.cursor) && !ov.bestiary.stats_background_press(size, input.cursor));
                let focused = focus(&mut self.focus, gesture, press_inside);
                let start = continuing.map(|d| d.cursor).or_else(|| (press_inside == Some(true)).then_some(input.cursor));
                let wheel = if focused && (hover || continuing.is_some()) { std::mem::take(&mut input.wheel) as f32 * WHEEL_STEP } else { 0. };
                let keys = if focused && !ov.bestiary.search_owns_keys() { key_zoom(self.held, tapped, input.dt) } else { 0. };
                let zoom = keys + wheel;
                if start.is_some() || input.pressed || zoom != 0. {
                    self.coast = None;
                }
                if let Some(from) = start {
                    let delta = [input.cursor[0] - from[0], input.cursor[1] - from[1]];
                    let mut velocity = continuing.and_then(|d| d.velocity);
                    if delta != [0.; 2] {
                        ov.bestiary.drag_preview(delta[0], delta[1]);
                        if let Some(previous) = continuing {
                            let seconds = (now - previous.at).as_secs_f32().max(1. / 240.);
                            let limits = [visible.w * 1.5, visible.h * 1.5];
                            velocity = Some((now, std::array::from_fn(|axis| (delta[axis] / seconds).clamp(-limits[axis], limits[axis]))));
                        }
                    }
                    if input.down {
                        self.drag = Some(Drag { gesture, cursor: input.cursor, at: now, velocity });
                    } else if let Some((sample, velocity)) = velocity
                        && input.released
                        && (now - sample).as_secs_f32() <= COAST_SAMPLE_SECONDS
                        && zoom == 0.
                    {
                        self.coast = Some(Coast { gesture, velocity, started: now, last: now });
                    }
                    consumed = true;
                } else if let Some(mut coast) = self.coast.take()
                    && coast.gesture == gesture
                {
                    let elapsed = (now - coast.started).as_secs_f32();
                    let travelled = coast_distance(elapsed) - coast_distance((coast.last - coast.started).as_secs_f32());
                    ov.bestiary.drag_preview(coast.velocity[0] * travelled, coast.velocity[1] * travelled);
                    coast.last = now;
                    if elapsed < COAST_SECONDS {
                        self.coast = Some(coast);
                    }
                }
                if zoom != 0. {
                    ov.bestiary.zoom_preview(zoom);
                }
            }
            None => {
                self.focus = None;
                self.coast = None;
            }
        }
        if consumed {
            input.pressed = false;
            input.down = false;
            input.released = false;
            input.wheel = 0;
        }
        consumed
    }

    /// A drag or coast is running, or W / S is held over the focused preview: the window keeps drawing frames.
    pub fn active(&self) -> bool {
        self.drag.is_some() || self.coast.is_some() || (self.focus.is_some() && self.held.contains(&true))
    }

    /// Every key event of the window (press, repeat, release): the held state of W and S.
    pub fn key_state(&mut self, vk: u16, down: bool) {
        match vk {
            VK_W => self.held[0] = down,
            VK_S => self.held[1] = down,
            _ => {}
        }
    }

    /// Focus lost: clear held W/S zoom keys and pending taps so the preview never zooms on its own.
    pub fn clear_keys(&mut self) {
        self.held = [false; 2];
        self.tapped = [false; 2];
    }

    /// A key press (no repeat) while a menu screen is open: `true` when the focused preview takes W / S (the menu's
    /// key path then does not see it).
    pub fn take_key(&mut self, ov: &Overlay, vk: u16) -> bool {
        let k = match vk {
            VK_W => 0,
            VK_S => 1,
            _ => return false,
        };
        if ov.screen != Screen::Bestiary || self.focus.is_none() || ov.bestiary.search_owns_keys() {
            return false;
        }
        self.tapped[k] = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coast_decelerates_and_has_the_viewers_travel_budget() {
        assert_eq!(coast_distance(0.), 0.);
        let full = coast_distance(COAST_SECONDS);
        assert!((full - COAST_SECONDS * 0.5).abs() < 1e-6, "viewer budget: half the coast time at the start velocity");
        assert_eq!(coast_distance(1.), full);
        let first = coast_distance(COAST_SECONDS / 2.);
        assert!(first > full - first, "the first half travels further");
    }

    #[test]
    fn keys_zoom_at_the_viewers_rates() {
        assert_eq!(key_zoom([false; 2], [false; 2], 0.01), 0.);
        assert_eq!(key_zoom([false; 2], [true, false], 0.01), 0.07, "a press without a held state");
        assert!((key_zoom([true, false], [true, false], 0.01) - 0.017).abs() < 1e-6, "held: min(dt, 0.06) * 1.7");
        assert!((key_zoom([false, true], [false; 2], 0.5) + 0.102).abs() < 1e-6, "S zooms out, dt capped at 0.06");
        assert_eq!(key_zoom([true; 2], [false; 2], 0.01), 0., "W and S cancel");
    }

    #[test]
    fn focus_needs_a_press_inside_and_drops_on_a_new_view() {
        let a = Gesture { serial: 1, output: [1920, 1080], stage: PreviewStage::Stone, cinematic: None };
        let b = Gesture { serial: 2, ..a };
        let mut f = None;
        assert!(!focus(&mut f, a, None));
        assert!(focus(&mut f, a, Some(true)));
        assert!(focus(&mut f, a, None));
        assert!(!focus(&mut f, b, None), "another selection drops the focus");
        assert!(focus(&mut f, b, Some(true)));
        assert!(!focus(&mut f, b, Some(false)));
    }

    #[test]
    fn installed_first_drag_from_search_keeps_attack_and_releases_focus() {
        use d2r_ui::assets::GameReader;
        use d2r_ui::overlay::VK_ESCAPE;
        use std::time::Duration;

        d2r_assets::gamefiles::require();
        let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
        overlay.open(Screen::Bestiary);
        overlay.bestiary.wait_loaded().unwrap();
        assert!(overlay.bestiary.select_by_name("duriel"));
        assert!(overlay.bestiary.pick_anim("A1"));
        let size = [1920, 1080];
        let _ = overlay.frame(&Input::default(), size[0], size[1]);
        // The CPU fixture acknowledges a drawn frame without creating a device.
        overlay.bestiary.view_attached = true;
        overlay.bestiary.view_drawn = true;
        let view = overlay.bestiary_drag_view().expect("visible preview");
        let rect = overlay
            .bestiary
            .preview_pointer_rect(size.map(|x| x as f32), view.visible);
        let center = [rect.x + rect.w * 0.5, rect.y + rect.h * 0.5];
        let first = overlay.bestiary.view().unwrap();
        assert_eq!(first.mode, "A1");
        let (serial, yaw, width) = (first.serial, first.yaw, first.rect.w);
        let clip = first.clip.clone();
        assert!(!clip.is_empty());
        overlay.bestiary.search = "duriel".into();
        overlay.bestiary.set_search_focused(true);
        let mut pointer = PreviewPointer::default();
        let t = Instant::now();
        for step in 0..=8 {
            let mut input = Input {
                cursor: [center[0] + width * step as f32 / 8., center[1]],
                pressed: step == 0,
                down: true,
                ..Default::default()
            };
            assert!(pointer.route(&mut overlay, &mut input, size, t + Duration::from_millis(step * 16)));
            assert!(!input.pressed && !input.down && !overlay.bestiary.search_focused());
            let current = overlay.bestiary.view().unwrap();
            assert_eq!(current.serial, serial);
            assert_eq!(current.mode, "A1");
            assert_eq!(current.clip, clip);
            let expected = yaw + std::f32::consts::TAU * step as f32 / 8.;
            assert!((current.yaw - expected).cos() > 0.99999, "step {step}");
        }
        let mut release = Input {
            cursor: [center[0] + width, center[1]],
            released: true,
            ..Default::default()
        };
        assert!(pointer.route(&mut overlay, &mut release, size, t + Duration::from_millis(250)));
        assert!(!release.released && !pointer.active());
        assert_eq!(overlay.bestiary.search, "duriel");
        overlay.bestiary.set_search_focused(true);
        for expected in [Screen::Bestiary, Screen::Pause, Screen::Closed] {
            assert!(overlay.key(VK_ESCAPE));
            assert!(overlay.screen == expected);
            assert!(!overlay.bestiary.search_focused() && overlay.bestiary.search.is_empty());
        }
    }

    #[test]
    fn clear_keys_releases_held_zoom_keys_on_focus_loss() {
        let mut p = PreviewPointer::default();
        p.key_state(VK_W, true);
        p.key_state(VK_S, true);
        assert_eq!(p.held, [true, true]);
        p.clear_keys();
        assert_eq!(p.held, [false, false]);
        assert_eq!(p.tapped, [false, false]);
    }
}
