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
use super::{ElementState, MouseButton, Overlay, Snapshot, WindowEvent, theorycrafter};
use crate::mods::hotkeys::{self, Target, target};
use crate::mods::kit;
use crate::mods::theorycrafter::view;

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
fn takes(combo: Combo, exact: bool, usable: bool, compares: bool) -> bool {
    let right = combo.input() == Input::Mouse(2);
    let plain = !combo.ctrl && !combo.shift && !combo.alt;
    !(right && plain && usable) && !(right && !exact && combo.shift && compares)
}

/// The item as it is now, if it is still the one that the player saw under the cursor: it can have moved or made way
/// for another one since the last picture.
fn still(snapshot: &Snapshot, drawn: &view::Item) -> Option<view::Item> {
    view::item(snapshot, drawn.id).filter(|now| drawn.stayed(now))
}

#[derive(Default)]
pub(super) struct Hotkeys {
    /// With the revision since which the command was on offer when it was pressed.
    held: Vec<(Source, ModCommand, u64)>,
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

    /// A voice key is held that counts.
    fn speaks(&self) -> bool {
        self.held.iter().any(|(_, command, since)| target(command) == Target::Voice && mod_keys::since(command) == Some(*since))
    }

    fn up(&mut self, command: &ModCommand, since: u64, clanker: &mut clanker::Window) {
        match target(command) {
            // The key can be lost while it is held, and another one speaks since.
            Target::Voice if self.speaks() => {}
            Target::Voice => clanker.talk(false),
            _ => self.hook_up(command, since),
        }
    }

    /// Tells a mod of the release. One that was switched off meanwhile has lost its listener, and when it is on again
    /// it knows nothing of the press.
    fn hook_up(&mut self, command: &ModCommand, since: u64) {
        if target(command) == Target::Hook && mod_keys::since(command) == Some(since) {
            self.tell(command, false, None);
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
                for (_, command, since) in std::mem::take(&mut self.held) {
                    self.up(&command, since, clanker);
                }
                return false;
            }
            _ => return false,
        };
        let Some(at) = self.held.iter().position(|h| h.0 == source) else { return false };
        let (_, command, since) = self.held.remove(at);
        self.up(&command, since, clanker);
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
        let item = scene.item.filter(|_| !clanker.is_open() && !editor.is_open()).and_then(|drawn| still(scene.snapshot, drawn));
        let works = |c: &ModCommand, exact| {
            target(c).ready() && (!c.on_item || item.as_ref().is_some_and(|i| takes(combo, exact, i.usable, scene.compares)))
        };
        let Some(command) = self.down(source, combo, options, works) else { return false };
        match target(&command) {
            Target::EditItem => {
                if let Some(item) = &item {
                    editor.open_item(item);
                }
            }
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
        // The mod can be switched off since the keys were read.
        let since = mod_keys::since(&command)?;
        // A lost release must not leave it twice.
        self.held.retain(|h| h.0 != source);
        self.held.push((source, command.clone(), since));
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
        for (_, command, since) in std::mem::take(&mut self.held) {
            self.hook_up(&command, since);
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

    /// The commands on offer are one list for the process.
    static INSTALLING: Mutex<()> = Mutex::new(());

    #[test]
    fn occlusion_clears_modifiers_before_the_next_mod_capture() {
        let _one = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
        struct Restore(Vec<ModCommand>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let store = std::sync::Arc::new(std::sync::RwLock::new(d2r_ui::options::store::Store::memory()));
                let _ = mod_keys::install(&store, std::mem::take(&mut self.0));
            }
        }
        let _restore = Restore(mod_keys::active().1.as_ref().clone());
        let store = std::sync::Arc::new(std::sync::RwLock::new(d2r_ui::options::store::Store::memory()));
        let command = ModCommand {
            mod_id: "capture-test".into(), mod_name: "Capture".into(), id: "open".into(),
            title: "Open".into(), help: String::new(), default: None, on_item: false,
        };
        mod_keys::install(&store, vec![command]).unwrap();
        let mut options = Options::new(store.clone());
        let row = d2r_ui::bindings::COMMANDS.len();
        options.begin_edit();
        options.start_capture(row, 0);
        options.capture_modifiers(true, false, false);
        super::super::cancel_controls_capture(&mut options);
        assert!(!options.capturing());
        assert!(!options.dirty());

        // Ctrl went up while occluded. No ModifiersChanged arrived on return.
        options.start_capture(row, 0);
        options.capture_key(Input::Key(0x4B));
        options.apply();
        assert_eq!(Options::new(store.clone()).mod_keys().1[0][0].key, Some(combo("K")));

        options.begin_edit();
        options.start_capture(row, 0);
        options.capture_modifiers(true, false, false);
        options.capture_key(Input::Key(0x4B));
        options.apply();
        assert_eq!(Options::new(store).mod_keys().1[0][0].key, Some(combo("Ctrl+K")));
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
        let _one = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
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
    fn a_mod_hears_a_release_only_for_a_press_it_heard() {
        let _one = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
        let command = |id: &str| ModCommand {
            mod_id: id.into(), mod_name: id.into(), id: "hold".into(), title: "Hold".into(), help: String::new(), default: combo("Ctrl+F10").into(), on_item: false,
        };
        let (held, other) = (command("release-test"), command("release-test-other"));
        let heard = std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = heard.clone();
        d2_mod::global_hooks().register_json(&hotkeys::hook(&held.mod_id), "release-test", d2_mod::Phase::Replace, 0, move |v| {
            log.lock().unwrap().push(v["pressed"].as_bool().unwrap());
            d2_mod::HookFlow::Continue
        });
        let take = || std::mem::take(&mut *heard.lock().unwrap());
        let store = std::sync::Arc::new(std::sync::RwLock::new(d2r_ui::options::store::Store::memory()));
        let install = |list: &[&ModCommand]| mod_keys::install(&store, list.iter().map(|c| (*c).clone()).collect()).unwrap();
        install(&[&held]);
        let mut options = Options::new(store.clone());
        let source = Source::Key(PhysicalKey::Code(KeyCode::F10));
        let (mut keys, mut clanker) = (Hotkeys::default(), clanker::Window::default());
        let mut press = |keys: &mut Hotkeys| {
            let command = keys.down(source, combo("Ctrl+F10"), &mut options, |_, _| true).unwrap();
            keys.tell(&command, true, None);
        };
        // Another mod is switched on while the key is held.
        press(&mut keys);
        install(&[&other, &held]);
        keys.release(&WindowEvent::Focused(false), &mut clanker);
        assert_eq!(take(), [true, false]);
        // The mod itself is switched off, or off and on again.
        press(&mut keys);
        install(&[&other]);
        keys.release(&WindowEvent::Focused(false), &mut clanker);
        assert_eq!(take(), [true]);
        install(&[&held]);
        press(&mut keys);
        mod_keys::suspend();
        install(&[&held]);
        keys.release(&WindowEvent::Focused(false), &mut clanker);
        assert_eq!(take(), [true]);
        // The game ends.
        press(&mut keys);
        drop(keys);
        assert_eq!(take(), [true, false]);
        install(&[]);
        d2_mod::global_hooks().deregister_plugin("release-test");
    }

    #[test]
    fn a_click_means_the_item_that_was_drawn() {
        use crate::presentation::{BeltItemView, BeltView, HoverQuality, InventoryView, ItemHover, ItemView};
        use d2r_ui::inventory::Location;
        use std::sync::Arc;
        let item = |id, code: &str, location| ItemView {
            id, label: code.into(), size: [1, 1], location, art: None, usable: false,
            hover: ItemHover { base_code: Some(code.into()), quality: Some(HoverQuality::Rare), ..Default::default() },
        };
        let bag = |column| Location::Bag { column, row: 0 };
        let shows = |items: Vec<ItemView>, other: Vec<ItemView>| Snapshot {
            inventory: Some(Arc::new(InventoryView { size: [10, 4], items })), other_weapons: other.into(), ..Default::default()
        };
        let before = shows(vec![item(1, "swor", Location::Equipment(4)), item(2, "rin", bag(0))], vec![item(3, "axe", Location::Equipment(11))]);
        let (sword, ring) = (view::item(&before, 1).unwrap(), view::item(&before, 2).unwrap());
        assert!(still(&before, &sword).is_some() && still(&before, &ring).is_some());
        // The weapons are swapped, the ring has moved, or its id means another item.
        let swapped = shows(vec![item(3, "axe", Location::Equipment(4)), item(2, "rin", bag(1))], vec![item(1, "swor", Location::Equipment(11))]);
        assert!(view::item(&swapped, 1).is_some() && still(&swapped, &sword).is_none());
        assert!(still(&swapped, &ring).is_none());
        assert!(still(&shows(vec![item(2, "amu", bag(0))], Vec::new()), &ring).is_none());
        assert!(still(&shows(Vec::new(), Vec::new()), &ring).is_none());
        // The belt closes up when a potion is drunk.
        let belt = |slot| Snapshot {
            belt: Some(Arc::new(BeltView { items: vec![BeltItemView { id: 5, slot, label: String::new(), art: None }], tips: vec![item(5, "hp5", bag(0))], ..Default::default() })),
            ..Default::default()
        };
        let potion = view::item(&belt(4), 5).unwrap();
        assert!(still(&belt(4), &potion).is_some() && still(&belt(0), &potion).is_none());
    }

    #[test]
    fn a_right_click_keeps_what_it_does_already() {
        let took = |key: &str, exact, usable, compares| takes(combo(key), exact, usable, compares);
        assert!(took("Mouse2", true, false, false) && !took("Mouse2", true, true, false), "a potion is drunk");
        assert!(took("Ctrl+Mouse2", false, true, false) && took("E", true, true, false));
        assert!(!took("Shift+Mouse2", false, false, true) && took("Shift+Mouse2", true, true, true), "only when the player chose it");
    }
}
