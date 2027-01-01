//! The theorycrafter mod in the game window: its editor panel, hotkeys, voice key, chat lines and damage numbers.
use std::collections::HashMap;
use std::time::Instant;

use d2r_ui::inventory::{InventoryLayout, panel_rect};
use d2r_ui::overlay::FrameOut;
use d2r_ui::text::{HAlign, VAlign};
use d2r_ui::ui::{UiState, id};

use super::super::{chat_window::ChatWindow, message_log::MessageLogPresenter, world_view::{FrameBounds, actor_of_supplier}};
use super::{Action, ElementState, Input, Key, MouseButton, NamedKey, Overlay, Snapshot, Ui, WindowEvent};
use d2r_ui::draw::Rect;
use crate::mods::theorycrafter::ai::assistant;
use crate::mods::theorycrafter::damage::{FLOAT_TIME, UNIT_PLAYER};
use crate::mods::theorycrafter::hub::{Speaker, hub};
use crate::mods::theorycrafter::kit::{self, style};
use crate::mods::theorycrafter::panel::{self, Panel, Wish, element_color, thousands};
use crate::mods::theorycrafter::settings::Hotkey;
use crate::mods::theorycrafter::speech::{Phase, voice};
use crate::mods::theorycrafter::view;
use crate::mods::theorycrafter::voice::Recording;
use crate::loot::store::clipboard_text;
use crate::wire::commands::WireCommand;
use winit::event::KeyEvent;

const KEY_V: u16 = 0x56;

/// What the window knows when an event arrives.
pub(super) struct Scene<'a> {
    pub snapshot: &'a Snapshot,
    /// No menu covers the game.
    pub playing: bool,
    /// A chat line or another text field takes the keys.
    pub typing: bool,
    pub cursor: [f32; 2],
    pub vk: Option<u16>,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// The item under the cursor in an open item panel, while nothing else uses the right button there.
    pub item: Option<u32>,
}

#[derive(Default)]
pub(super) struct Window {
    panel: Panel,
    pointer: Input,
    widgets: UiState,
    /// The button beside the open inventory, in pixels.
    button: Option<Rect>,
    /// Where each hit unit was drawn last: a killed one is not drawn any more.
    seen: HashMap<u32, [f32; 2]>,
    /// The voice key is held down.
    talking: bool,
    /// A recording in place of the microphone, for test drivers.
    playing: bool,
}

impl Window {
    pub(super) fn is_open(&self) -> bool {
        self.panel.is_open()
    }

    fn reset_pointer(&mut self) {
        self.pointer = Input::default();
        self.widgets.clear_overlay_interaction();
    }

    /// Opens a tab for the unattended test run, or closes the editor when the tab is shown already.
    pub(super) fn show_tab(&mut self, index: usize, snapshot: &Snapshot) {
        let tab = panel::TABS[index].0;
        if self.panel.is_open() && self.panel.tab() == tab {
            self.panel.close();
            return;
        }
        match crate::mods::theorycrafter::view::items(snapshot).first().filter(|_| tab == panel::Tab::Items) {
            Some(item) => self.panel.open_item(item),
            None => self.panel.show(tab),
        }
    }

    fn toggle(&mut self) {
        self.panel.toggle();
        self.reset_pointer();
    }

    fn talk(&mut self, on: bool) {
        if self.talking == on {
            return;
        }
        self.talking = on;
        if on {
            voice().begin(Recording::start(), self.tries_voice());
        } else {
            self.playing = false;
            voice().end();
        }
    }

    /// The Voice tab shows what was understood and sends nothing.
    fn tries_voice(&self) -> bool {
        self.panel.is_open() && self.panel.tab() == panel::Tab::Voice
    }

    /// Speaks a sound file with the voice key held until its end.
    pub(super) fn speak(&mut self, file: std::path::PathBuf) {
        (self.talking, self.playing) = (true, true);
        voice().begin(Recording::play(file), self.tries_voice());
    }

    /// The keys that edit the words before they are sent.
    fn check_key(event: &KeyEvent, ctrl: bool, alt: bool, vk: Option<u16>) {
        match event.logical_key.as_ref() {
            Key::Named(NamedKey::Escape) if !event.repeat => voice().decide(false),
            Key::Named(NamedKey::Enter) if !event.repeat => voice().decide(true),
            Key::Named(NamedKey::Backspace) => voice().backspace(ctrl),
            _ if ctrl && !alt && vk == Some(KEY_V) => voice().typed(&clipboard_text().unwrap_or_default()),
            Key::Character(_) | Key::Named(NamedKey::Space) if ctrl == alt => voice().typed(event.text.as_deref().unwrap_or("")),
            _ => {}
        }
    }

    /// Takes an event before the game sees it.
    pub(super) fn capture(&mut self, event: &WindowEvent, scene: &Scene<'_>) -> bool {
        if !hub().enabled() {
            return false;
        }
        if !scene.playing {
            self.talk(false);
            self.panel.close();
            return false;
        }
        match event {
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                let settings = hub().settings();
                if event.state == ElementState::Released {
                    // The voice key itself ends the recording, in whatever order its modifiers are released.
                    if self.talking && scene.vk == Some(settings.talk.key) {
                        self.talk(false);
                    }
                    return false;
                }
                let pressed = scene.vk.map(|key| Hotkey { ctrl: scene.ctrl, shift: scene.shift, alt: scene.alt, key });
                if *is_synthetic {
                    return self.is_open();
                }
                if let Some(hotkey) = pressed && self.is_open() && !event.repeat && event.logical_key != Key::Named(NamedKey::Escape) && self.panel.bind(hotkey) {
                    return true;
                }
                if !scene.typing && pressed.is_some_and(|p| settings.talk == p) {
                    self.talk(true);
                    return true;
                }
                if !scene.typing && pressed.is_some_and(|p| settings.open == p) {
                    if !event.repeat {
                        self.toggle();
                    }
                    return true;
                }
                if !scene.typing && voice().phase() == Phase::Check {
                    Self::check_key(event, scene.ctrl, scene.alt, scene.vk);
                    return true;
                }
                if !self.is_open() {
                    return false;
                }
                match event.logical_key.as_ref() {
                    _ if scene.ctrl && !scene.alt && scene.vk == Some(KEY_V) => {
                        if let Ok(text) = clipboard_text() {
                            self.panel.typed(&text);
                        }
                    }
                    Key::Named(NamedKey::Escape) if !event.repeat => self.panel.key(panel::Key::Escape),
                    Key::Named(NamedKey::Enter) if !event.repeat => self.panel.key(panel::Key::Enter),
                    Key::Named(NamedKey::Backspace) => self.panel.key(panel::Key::Backspace { word: scene.ctrl }),
                    // AltGr is Ctrl and Alt together and types characters.
                    Key::Character(_) | Key::Named(NamedKey::Space) if scene.ctrl == scene.alt => {
                        if let Some(text) = event.text.as_deref() {
                            self.panel.typed(text);
                        }
                    }
                    _ => {}
                }
                true
            }
            WindowEvent::MouseInput { button, state, .. } => {
                let down = *state == ElementState::Pressed;
                if self.is_open() {
                    if *button == MouseButton::Left {
                        self.pointer.pressed |= down && !self.pointer.down;
                        self.pointer.released |= !down && self.pointer.down;
                        self.pointer.down = down;
                    }
                    // A button held since before the panel opened must still be released in the game.
                    return down;
                }
                if !down {
                    return false;
                }
                if *button == MouseButton::Left && self.button.is_some_and(|r| r.contains(scene.cursor)) {
                    self.toggle();
                    return true;
                }
                let settings = hub().settings();
                if *button == MouseButton::Right && settings.right_click && !scene.ctrl && !scene.shift && !scene.alt
                    && hub().hosted().is_some()
                    && let Some(item) = scene.item.and_then(|id| view::items(scene.snapshot).into_iter().find(|i| i.id == id))
                    // Right click already uses these. The editor's own list opens them.
                    && !item.usable
                {
                    self.panel.open_item(&item);
                    self.reset_pointer();
                    return true;
                }
                false
            }
            WindowEvent::Focused(false) => {
                self.talk(false);
                self.reset_pointer();
                false
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Resized(_) => {
                self.reset_pointer();
                false
            }
            _ => false,
        }
    }

    /// Sends what tools asked for as typed commands and shows the assistant's lines in the chat.
    pub(super) fn exchange(&mut self, snapshot: &Snapshot, now: Instant, log: &mut MessageLogPresenter, chat: &mut ChatWindow) -> Option<Action> {
        if !hub().enabled() {
            return None;
        }
        hub().publish(snapshot, now);
        for line in hub().take_fresh() {
            let (text, color) = match line.speaker {
                Speaker::Player => (format!("You: {}", line.text), kit::LIGHT),
                Speaker::Assistant => (line.text, [0.55, 0.80, 1.0, 1.0]),
                Speaker::Notice => (line.text, kit::GOOD),
                Speaker::Problem => (line.text, kit::BAD),
                Speaker::Heard => (format!("Heard: {}", line.text), kit::MUTED),
                Speaker::Tool => continue,
            };
            for part in text.lines().filter(|l| !l.trim().is_empty()) {
                log.push_local(part, 4);
                chat.push_local(part, color);
            }
        }
        let command = hub().take_say()?;
        let text = crate::wire::commands::ChatMessage::new(&command).ok()?;
        Some(Action::Wire(WireCommand::Say { text }))
    }

    /// Draws the numbers, the meter and the panel. True in the second place: save and leave the game.
    pub(super) fn frame(
        &mut self, overlay: &mut Overlay, input: &Input, [w, h]: [u32; 2], snapshot: &Snapshot, bounds: Option<&FrameBounds>,
        inventory: Option<&InventoryLayout>, now: Instant,
    ) -> Option<(FrameOut, bool)> {
        if !hub().enabled() {
            return None;
        }
        let input = Input {
            pressed: std::mem::take(&mut self.pointer.pressed),
            released: std::mem::take(&mut self.pointer.released),
            down: self.pointer.down,
            ..input.clone()
        };
        if self.playing && voice().run_out() {
            self.talk(false);
        }
        let mut ui = Ui::new(&overlay.assets, &mut overlay.fonts, &input, &mut self.widgets, w, h);
        let scale = ui.px(1.0);
        let settings = hub().settings();
        let (floaters, fight) = hub().log(|log| {
            log.tick(now);
            (if settings.numbers { log.floaters.clone() } else { Default::default() }, settings.meter.then(|| log.fight.clone()))
        });
        let of_monster = |id: u32| floaters.iter().any(|f| f.victim == id && f.victim_kind != UNIT_PLAYER);
        self.seen.retain(|id, _| of_monster(*id));
        // The name anchor lies above the head. The box of a unit holds all its poses and reaches much higher.
        for (key, at) in bounds.map_or(&[][..], |b| b.name_anchors.as_slice()) {
            if let Some(actor) = actor_of_supplier(*key).filter(|a| of_monster(a.id.0)) {
                self.seen.insert(actor.id.0, *at);
            }
        }
        for f in &floaters {
            let at = if f.victim_kind == UNIT_PLAYER {
                // The camera follows the hero.
                [w as f32 * 0.5, h as f32 * 0.38]
            } else if let Some(at) = self.seen.get(&f.victim) {
                *at
            } else {
                continue;
            };
            let age = now.saturating_duration_since(f.born).as_secs_f32() / FLOAT_TIME.as_secs_f32();
            let mut color = if f.victim_kind == UNIT_PLAYER { kit::BAD } else { element_color(f.element) };
            color[3] = ((1.0 - age) * 2.5).clamp(0.0, 1.0);
            // Hits close together go side by side.
            let side = (f.amount as f32 * 0.37).sin() * 60.0 * scale;
            let r = Rect::new(at[0] - 200.0 * scale + side, at[1] - (70.0 + 130.0 * age) * scale, 400.0 * scale, 60.0 * scale);
            let text = thousands(f.amount);
            let shadow = Rect::new(r.x + 3.0 * scale, r.y + 3.0 * scale, r.w, r.h);
            let size = if f.victim_kind == UNIT_PLAYER { 38.0 } else { 46.0 };
            ui.text(&text, &style(size, [0.0, 0.0, 0.0, color[3]]).align(HAlign::Center, VAlign::Center), shadow);
            ui.text(&text, &style(size, color).align(HAlign::Center, VAlign::Center), r);
        }
        if let Some(fight) = fight.filter(|f| f.hits > 0) && !self.panel.is_open() {
            let text = format!("{} per second, {} damage", thousands(fight.dps().round() as i64), thousands(fight.total.round() as i64));
            let r = Rect::new(40.0 * scale, h as f32 * 0.30, 900.0 * scale, 50.0 * scale);
            ui.text(&text, &style(34.0, kit::LIGHT).align(HAlign::Left, VAlign::Center), r);
        }
        if assistant().busy() && !self.panel.is_open() && voice().phase() == Phase::Idle {
            let r = Rect::new(w as f32 * 0.5 - 500.0 * scale, h as f32 * 0.70, 1000.0 * scale, 50.0 * scale);
            ui.text("The assistant is thinking...", &style(38.0, kit::MUTED).align(HAlign::Center, VAlign::Center), r);
        }
        self.button = None;
        if let Some(layout) = inventory && !self.panel.is_open() && hub().hosted().is_some() {
            let beside = panel_rect(&ui, layout);
            let size = [170.0 * scale, 60.0 * scale];
            let r = Rect::new(beside.x - size[0] - 6.0 * scale, beside.y + 12.0 * scale, size[0], size[1]);
            let hovered = r.contains(input.cursor);
            ui.fill(r, if hovered { kit::SELECTED_BORDER } else { kit::BORDER });
            ui.fill(Rect::new(r.x + 3.0 * scale, r.y + 3.0 * scale, r.w - 6.0 * scale, r.h - 6.0 * scale), if hovered { kit::HOVER } else { kit::HEADER });
            ui.text("EDIT", &style(34.0, kit::GOLD).align(HAlign::Center, VAlign::Center), r);
            let _ = ui.interact(id(&["theorycrafter", "edit"]), r, true);
            self.button = Some(r);
        }
        let wish = self.panel.is_open().then(|| self.panel.draw(&mut ui, [w, h], &input, snapshot)).flatten();
        panel::words_box(&mut ui, [w, h]);
        let (list, sounds, _) = ui.finish();
        if !self.panel.is_open() && self.pointer.down {
            self.pointer = Input::default();
        }
        let leave = wish == Some(Wish::LeaveGame);
        if leave {
            self.panel.close();
        }
        Some((FrameOut { list, sounds, consumed: self.panel.is_open() }, leave))
    }

    /// Something of it moves.
    pub(super) fn animates(&self) -> bool {
        hub().enabled() && (self.is_open() || self.talking || voice().phase() != Phase::Idle || assistant().busy() || hub().log(|log| !log.floaters.is_empty()))
    }
}
