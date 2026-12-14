//! cinema: an unattended Bestiary run in the live window (`D2R_CLIENT_BESTIARY_SCRIPT=<monstats id>`), off
//! unless set. A test driver only, like clientsorc's cast script.
//!
//! Once the window has drawn the world for [`SETTLE`], it opens the Bestiary page (the screen the Esc menu's Bestiary
//! row opens), selects the monster by its monstats id and waits until the render view drew it for [`DRAWN_FRAMES`]
//! frames. Then, through the window's own pointer and key path (`bestiary_input`, the frame's `Input` before the
//! page sees it), it drags the preview (a press at its centre, 12 frames of +24 / +3 px, a release), lets the coast
//! run out, holds S for 10 frames and taps W. It closes the page after a [`HOLD`] of further frames. Every step is
//! one `BESTIARY` line on stdout: the camera (yaw, tilt, zoom), the frame times while the page was open, and the
//! world frame state.
use std::time::{Duration, Instant};

use d2r_ui::overlay::{Overlay, Screen};
use d2r_ui::ui::Input;

use super::bestiary_input::PreviewPointer;

pub(crate) const ENV: &str = "D2R_CLIENT_BESTIARY_SCRIPT";
/// The world must have been drawn this long before the page opens.
const SETTLE: Duration = Duration::from_secs(4);
const DRAWN_FRAMES: u32 = 24;
const DRAW_TIMEOUT: Duration = Duration::from_secs(30);
const HOLD: Duration = Duration::from_secs(3);
const VK_W: u16 = b'W' as u16;
const VK_S: u16 = b'S' as u16;

enum Step {
    World(Option<Instant>),
    Select,
    Draw(u32),
    /// Frame k of the drag (0: press, 1..=12: moves, 13: release), from the preview centre.
    Drag(u32, [f32; 2]),
    Coast(u32),
    HoldS(u32),
    TapW,
    Hold(Instant),
    Done,
}

pub struct Live {
    id: String,
    step: Step,
    t0: Instant,
    opened: Option<Instant>,
    frames: Vec<f32>,
}

fn say(t0: Instant, line: String) {
    println!("BESTIARY {:7.2} s {line}", t0.elapsed().as_secs_f64());
}

fn centre(ov: &Overlay) -> Option<[f32; 2]> {
    ov.bestiary.preview_request().map(|r| r.viewport()).map(|v| [v.visible.x + v.visible.w * 0.5, v.visible.y + v.visible.h * 0.5])
}

fn camera(ov: &Overlay) -> String {
    ov.bestiary.preview_request().map(|r| r.viewport()).map_or("none".into(), |v| format!("yaw {:.1} deg, tilt {:.2} deg, zoom {:.3}", v.yaw.to_degrees(), v.tilt_deg, v.zoom))
}

impl Live {
    pub fn from_env() -> Option<Self> {
        let id = std::env::var(ENV).ok().filter(|v| !v.trim().is_empty())?;
        let t0 = Instant::now();
        say(t0, format!("script on: {id} ({ENV})"));
        Some(Self { id: id.trim().to_string(), step: Step::World(None), t0, opened: None, frames: Vec::new() })
    }

    /// Before the frame's screens are routed: opens the page once the world was drawn for [`SETTLE`].
    pub fn before(&mut self, ov: &mut Overlay, world_drawn: bool) {
        if let Step::World(since) = &mut self.step {
            if !world_drawn {
                *since = None;
                return;
            }
            let since = *since.get_or_insert_with(Instant::now);
            if since.elapsed() >= SETTLE {
                ov.open(Screen::Bestiary);
                self.opened = Some(Instant::now());
                say(self.t0, "world drawn; the Bestiary page opened".into());
                self.step = Step::Select;
            }
        }
    }

    /// The page's frame input before the preview's pointer routing (`bestiary_input`): the scripted pointer and
    /// W / S keys. After `route`, [`Self::after`] logs the camera.
    pub fn input(&mut self, ov: &mut Overlay, pointer: &mut PreviewPointer, input: &mut Input) {
        if self.opened.is_some() && !matches!(self.step, Step::Done) {
            self.frames.push(input.dt);
        }
        match &mut self.step {
            Step::World(_) | Step::Done => {}
            Step::Select => {
                if ov.bestiary.select_by_name(&self.id) {
                    say(self.t0, format!("{} selected", self.id));
                    self.step = Step::Draw(0);
                }
            }
            Step::Draw(n) => {
                *n = if ov.bestiary.view_drawn { *n + 1 } else { 0 };
                let opened = self.opened.map_or(0., |t| t.elapsed().as_secs_f64());
                if *n >= DRAWN_FRAMES {
                    say(self.t0, format!("{} drawn {DRAWN_FRAMES} frames, {opened:.1} s after the page opened; camera {}", self.id, camera(ov)));
                    match centre(ov) {
                        Some(c) => self.step = Step::Drag(0, c),
                        None => {
                            say(self.t0, "no preview rect; no gesture".into());
                            self.step = Step::Hold(Instant::now());
                        }
                    }
                } else if opened > DRAW_TIMEOUT.as_secs_f64() {
                    say(self.t0, format!("{} NOT drawn in {} s (view_attached {})", self.id, DRAW_TIMEOUT.as_secs(), ov.bestiary.view_attached));
                    self.step = Step::Hold(Instant::now());
                }
            }
            Step::Drag(k, c) => {
                let (k1, c1) = (*k, *c);
                let at = |k: u32| [c1[0] + 24. * k as f32, c1[1] + 3. * k as f32];
                input.wheel = 0;
                match k1 {
                    0 => {
                        input.cursor = c1;
                        (input.pressed, input.down, input.released) = (true, true, false);
                    }
                    1..=12 => {
                        input.cursor = at(k1);
                        (input.pressed, input.down, input.released) = (false, true, false);
                    }
                    _ => {
                        input.cursor = at(12);
                        (input.pressed, input.down, input.released) = (false, false, true);
                    }
                }
                self.step = if k1 >= 13 { Step::Coast(0) } else { Step::Drag(k1 + 1, c1) };
                if k1 >= 13 {
                    say(self.t0, format!("drag released at {:?} (from {c1:?})", at(12)));
                }
            }
            Step::Coast(n) => {
                *n += 1;
                if *n >= 14 {
                    say(self.t0, format!("after the drag and its coast: camera {}", camera(ov)));
                    pointer.key_state(VK_S, true);
                    let took = pointer.take_key(ov, VK_S);
                    say(self.t0, format!("S down (taken by the preview: {took})"));
                    self.step = Step::HoldS(0);
                }
            }
            Step::HoldS(n) => {
                *n += 1;
                if *n >= 10 {
                    pointer.key_state(VK_S, false);
                    say(self.t0, format!("S held 10 frames: camera {}", camera(ov)));
                    pointer.key_state(VK_W, true);
                    let took = pointer.take_key(ov, VK_W);
                    pointer.key_state(VK_W, false);
                    say(self.t0, format!("W tapped (taken by the preview: {took})"));
                    self.step = Step::TapW;
                }
            }
            Step::TapW => {
                say(self.t0, format!("after the W tap: camera {}", camera(ov)));
                self.step = Step::Hold(Instant::now());
            }
            Step::Hold(since) => {
                if since.elapsed() >= HOLD {
                    let mut f = std::mem::take(&mut self.frames);
                    f.sort_by(f32::total_cmp);
                    let q = |p: f64| f.get(((f.len() as f64 - 1.) * p).round() as usize).map_or(0., |v| v * 1e3);
                    say(self.t0, format!("page frames while open: {} frames, dt p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms; camera {}", f.len(), q(0.5), q(0.95), q(1.), camera(ov)));
                    ov.open(Screen::Closed);
                    say(self.t0, "the Bestiary page closed; script done".into());
                    self.step = Step::Done;
                }
            }
        }
    }
}
