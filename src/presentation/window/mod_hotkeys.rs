//! Keys of mods' commands in the game window. Every command goes through here, also those of the bundled mods.
//!
//! [`mod_keys`] decides which command a key means. A command that started gets its release, whatever happens in
//! between: a menu opens, the window loses the focus or the game ends.
use std::collections::HashSet;
use std::sync::Mutex;

use d2r_ui::bindings::mod_keys::{self, Combo, ModCommand};
use d2r_ui::options::Options;
use winit::keyboard::PhysicalKey;

use super::super::{chat_window::ChatWindow, message_log::MessageLogPresenter};
use super::clanker::{self, Scene};
use super::{ElementState, MouseButton, Overlay, WindowEvent, theorycrafter};
use crate::mods::hotkeys::{self, Target, target};
use crate::mods::kit;
use crate::mods::theorycrafter::{hub::hub, view};

type Input = d2r_ui::bindings::Input;

/// Waiting keys that the player heard of since the program started.
static TOLD: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// What is pressed, whatever the modifiers and the keyboard layout say later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Key(PhysicalKey),
    Mouse(u8),
}

fn mouse(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Right => Some(2),
        MouseButton::Middle => Some(3),
        MouseButton::Back => Some(4),
        MouseButton::Forward => Some(5),
        _ => None,
    }
}

/// A mod's window uses this key itself, to type or to edit.
fn types(combo: Combo) -> bool {
    match combo.input() {
        Input::Key(0x70..=0x87) | Input::Mouse(_) => false,
        // Paste, and delete a word.
        Input::Key(0x56 | 0x08) if combo.ctrl => true,
        // AltGr is Ctrl and Alt together and types characters.
        _ => combo.ctrl == combo.alt,
    }
}

/// Whether a command on items may have this press over an item. A right click also drinks a potion, opens the cube or,
/// with Shift, shows the next worn item to compare with. It keeps those meanings unless the player chose a modifier.
fn takes(command: &ModCommand, combo: Combo, exact: bool, usable: bool, compares: bool) -> bool {
    let right = combo.input() == Input::Mouse(2);
    let plain = !combo.ctrl && !combo.shift && !combo.alt;
    let works_here = target(command) != Target::EditItem || hub().hosted().is_some();
    works_here && !(right && plain && usable) && !(right && !exact && combo.shift && compares)
}

#[derive(Default)]
pub(super) struct Hotkeys {
    held: Vec<(Source, ModCommand)>,
    /// The list of commands that was looked through for waiting keys.
    revision: u64,
    /// Mods that do not listen to their keys.
    silent: HashSet<String>,
    notes: Vec<String>,
}

impl Hotkeys {
    fn tell(&mut self, command: &ModCommand, pressed: bool, item: Option<u32>) {
        if let Err(e) = hotkeys::tell(d2_mod::global_hooks(), command, pressed, item) && pressed && self.silent.insert(command.mod_id.clone()) {
            crate::mods::record_mod_runtime_error(&command.mod_id, &e);
            self.notes.push(format!("{}: {} did nothing, {e}.", command.mod_name, command.title));
        }
    }

    fn up(&mut self, command: &ModCommand, clanker: &mut clanker::Window) {
        match target(command) {
            Target::Voice => clanker.talk(false),
            // A mod that was switched off meanwhile does not listen any more.
            Target::Hook if mod_keys::active().1.contains(command) => self.tell(command, false, None),
            _ => {}
        }
    }

    /// Takes the release of a key whose press it took.
    pub(super) fn release(&mut self, event: &WindowEvent, clanker: &mut clanker::Window) -> bool {
        let source = match event {
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => Source::Key(event.physical_key),
            WindowEvent::MouseInput { state: ElementState::Released, button, .. } => match mouse(*button) {
                Some(b) => Source::Mouse(b),
                None => return false,
            },
            WindowEvent::Focused(false) | WindowEvent::Occluded(true) => {
                for (_, command) in std::mem::take(&mut self.held) {
                    self.up(&command, clanker);
                }
                return false;
            }
            _ => return false,
        };
        let Some(at) = self.held.iter().position(|h| h.0 == source) else { return false };
        let (_, command) = self.held.remove(at);
        self.up(&command, clanker);
        true
    }

    /// Takes the press of a mod's key before anything else sees it.
    pub(super) fn press(
        &mut self, event: &WindowEvent, scene: &Scene<'_>, options: &mut Options, clanker: &mut clanker::Window, editor: &mut theorycrafter::Window,
    ) -> bool {
        let (source, input) = match event {
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } if event.state == ElementState::Pressed => {
                let source = Source::Key(event.physical_key);
                if event.repeat {
                    return self.held.iter().any(|h| h.0 == source);
                }
                (source, scene.vk.map(Input::Key))
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => match mouse(*button) {
                Some(b) => (Source::Mouse(b), Some(Input::Mouse(b))),
                None => return false,
            },
            _ => return false,
        };
        let combo = input.and_then(|i| Combo::new(scene.ctrl, scene.shift, scene.alt, i));
        let Some(combo) = combo.filter(|_| scene.playing && !scene.typing) else { return false };
        if types(combo) && (clanker.takes_keys() || editor.is_open()) {
            return false;
        }
        // A window of a mod lies over the items.
        let item = scene.item.filter(|_| !clanker.is_open() && !editor.is_open())
            .and_then(|id| view::items(scene.snapshot).into_iter().find(|i| i.id == id));
        let Some(command) = self.down(source, combo, options, |c, exact| !c.on_item || item.as_ref().is_some_and(|i| takes(c, combo, exact, i.usable, scene.compares))) else {
            return false;
        };
        match target(&command) {
            Target::EditItem => editor.open_item(&item.expect("the command needs one")),
            Target::Clanker => clanker.toggle(),
            Target::Voice => clanker.talk(true),
            Target::Editor => {
                // The editor is hidden below Clanker's window.
                if clanker.is_open() {
                    clanker.close();
                    if editor.is_open() {
                        return true;
                    }
                }
                editor.toggle();
            }
            Target::Talk(prompt) => clanker::Window::start(&command.mod_id, prompt),
            Target::Hook => self.tell(&command, true, item.filter(|_| command.on_item).map(|i| i.id)),
        }
        true
    }

    /// `takes` says whether the command can work now, and gets whether the player's key is exactly this one.
    fn down(&mut self, source: Source, combo: Combo, options: &mut Options, takes: impl FnOnce(&ModCommand, bool) -> bool) -> Option<ModCommand> {
        let (commands, slots) = options.mod_keys();
        let at = mod_keys::pressed(&slots, combo)?;
        if !takes(&commands[at], slots[at].iter().any(|s| s.key == Some(combo))) {
            return None;
        }
        let command = commands[at].clone();
        // A lost release must not leave it twice.
        self.held.retain(|h| h.0 != source);
        self.held.push((source, command.clone()));
        Some(command)
    }

    /// Names keys for the mods' windows, and tells the player once about keys that wait for another command.
    pub(super) fn exchange(&mut self, overlay: &mut Overlay, show_labels: bool, log: &mut MessageLogPresenter, window: &mut ChatWindow) {
        let changed = self.revision != mod_keys::revision();
        if changed || show_labels {
            let (commands, slots) = overlay.options.mod_keys();
            let strings = |key: &str| overlay.assets.strings.get(key).cloned();
            hotkeys::publish(&commands, &slots, &strings);
            if changed {
                self.revision = mod_keys::revision();
                let game = overlay.options.game_inputs(overlay.options.bindings());
                let name = |input: Input| game.iter().find(|g| g.0 == input).map_or_else(String::new, |g| strings(&g.1).unwrap_or_else(|| g.1.clone()));
                let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
                let told = told.get_or_insert_with(HashSet::new);
                self.notes.extend(hotkeys::waiting(&commands, &slots, &name).into_iter().filter(|n| told.insert(n.clone())));
            }
        }
        for note in self.notes.drain(..) {
            log.push_local(note.as_str(), 4);
            window.push_local(note, kit::MUTED);
        }
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        for (_, command) in std::mem::take(&mut self.held) {
            if target(&command) == Target::Hook {
                self.tell(&command, false, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    fn combo(text: &str) -> Combo {
        Combo::parse(text).unwrap()
    }

    #[test]
    fn an_open_window_keeps_the_keys_that_type() {
        for text in ["E", "Shift+E", "Ctrl+Alt+E", "Ctrl+V", "Ctrl+Backspace", "Space"] {
            assert!(types(combo(text)), "{text}");
        }
        for text in ["Ctrl+Shift+E", "Alt+E", "F10", "Shift+F10", "Mouse4"] {
            assert!(!types(combo(text)), "{text}");
        }
    }

    #[test]
    fn a_held_command_gets_one_release() {
        let command = ModCommand {
            mod_id: "hold-test".into(), mod_name: "Hold".into(), id: "hold".into(), title: "Hold".into(), help: String::new(), default: Combo::parse("Ctrl+F10"), on_item: false,
        };
        let store = std::sync::Arc::new(std::sync::RwLock::new(d2r_ui::options::store::Store::memory()));
        mod_keys::install(&store, vec![command.clone()]).unwrap();
        let mut options = Options::new(store.clone());
        let source = Source::Key(PhysicalKey::Code(KeyCode::F10));
        let (mut keys, mut clanker) = (Hotkeys::default(), clanker::Window::default());
        assert_eq!(keys.down(source, combo("F10"), &mut options, |_, _| true), None);
        assert_eq!(keys.down(source, combo("Ctrl+F10"), &mut options, |_, _| false), None);
        assert!(keys.held.is_empty(), "a press that the game keeps has no release here");
        assert_eq!(keys.down(source, combo("Ctrl+F10"), &mut options, |_, exact| exact), Some(command.clone()));
        keys.tell(&command, true, None);
        keys.tell(&command, true, None);
        assert_eq!(keys.notes.len(), 1, "a mod without a listener is named once");
        // Losing the focus ends it, and the later release belongs to nobody.
        keys.release(&WindowEvent::Focused(false), &mut clanker);
        assert!(keys.held.is_empty());
        mod_keys::install(&store, Vec::new()).unwrap();
        assert_eq!(keys.down(source, combo("Ctrl+F10"), &mut options, |_, _| true), None, "the mod is switched off");
    }

    #[test]
    fn a_right_click_keeps_what_it_does_already() {
        let command = ModCommand {
            mod_id: "marker".into(), mod_name: "Marker".into(), id: "mark".into(), title: "Mark".into(), help: String::new(), default: Combo::parse("Mouse2"), on_item: true,
        };
        let took = |key: &str, exact, usable, compares| takes(&command, combo(key), exact, usable, compares);
        assert!(took("Mouse2", true, false, false) && !took("Mouse2", true, true, false), "a potion is drunk");
        assert!(took("Ctrl+Mouse2", false, true, false) && took("E", true, true, false));
        assert!(!took("Shift+Mouse2", false, false, true) && took("Shift+Mouse2", true, true, true), "only when the player chose it");
    }
}
