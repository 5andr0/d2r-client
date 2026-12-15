//! The Esc pause menu in the connected window (`presentation::window`, clientui HOOK lines).
//!
//! - **UI creation** ([`configure`]): the options window gets the client host profile (every page, the client's
//!   notes); the module root starts and the Bestiary page adopts its pending catalogue. Off switches restore the
//!   earlier window (NPC Speech row only; Esc opens the options window).
//! - **Esc from the clear HUD** ([`open_from_hud`]): the window's earlier refusals keep their order (resurrect, the
//!   hire list, the skill picker, the open game panels); after them Esc opens the menu.
//! - **Keys while a screen is open** ([`key`]): every key goes to the overlay (Up / Down / Enter in the menu, the
//!   Bestiary search, a Controls key capture). Esc steps back: Bestiary or Options -> menu -> game.
//! - **Viewer commands** ([`viewer_key`]): a key the game key file leaves free acts as the shared bindings table says
//!   (HOST POLICY). The client carries out the HUD command and the game's Zoom command (`zoom`, world host builds);
//!   the window's game keys come first.
//! - **Save and Exit** ([`exit_requested`]): the window closes; the session then sends the game exit.
use std::sync::OnceLock;

use d2r_ui::bindings::Input;
use d2r_ui::overlay::{Overlay, Screen, VK_ESCAPE};
use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

use super::{boot, support, switch_on, Window, BESTIARY_ENV, OPTIONS_ENV, PAUSE_ENV};

struct MenuModules {
    boot: d2r_modules::Boot,
    bestiary_enabled: bool,
}

static MODULES: OnceLock<MenuModules> = OnceLock::new();

/// Register d2r-client's live OP5 readers (`Quick Cast Skills`,
/// `Display Active Skill Bindings`) with `d2r_options::gameplay` so their `"pendingReader"`
/// rows appear on the Gameplay Options tab (`D2R_OPTIONS_OP5_REGISTER=0` disables).
fn register_skill_option_readers() {
    if std::env::var("D2R_OPTIONS_OP5_REGISTER").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    if switch_on(super::quick_cast::ENV) {
        let _ = d2r_ui::options::store::gameplay::quick_cast();
    }
    if switch_on(super::skill_keys::BINDS_ENV) {
        let _ = d2r_ui::options::store::gameplay::skill_bindings();
    }
    let _ = d2r_ui::options::store::gameplay::players();
}

/// The window's overlay was made (module note). Starts the module root once per process.
pub fn configure(overlay: &mut Overlay) {
    if switch_on(OPTIONS_ENV) {
        overlay.options.set_host(support::CLIENT);
        register_skill_option_readers();
    } else {
        overlay.options.restrict_to_npc_speech();
    }
    let enabled = switch_on(PAUSE_ENV) && switch_on(BESTIARY_ENV);
    configure_bestiary(overlay, enabled, &MODULES, boot::start_modules);
}

fn configure_bestiary(
    overlay: &mut Overlay,
    enabled: bool,
    modules: &OnceLock<MenuModules>,
    start: impl FnOnce() -> boot::Modules,
) {
    let row = enabled && modules.get_or_init(|| {
        let boot::Modules { boot, bestiary } = start();
        let bestiary_enabled = bestiary.is_some();
        if let Some(rx) = bestiary {
            overlay.bestiary.adopt_pending(rx);
        }
        MenuModules { boot, bestiary_enabled }
    }).bestiary_enabled;
    if row {
        // With the module receiver adopted, open() is a no-op. Each fresh page
        // after that starts its own installed-table load on the existing worker path.
        overlay.bestiary.open();
    }
    d2r_ui::pause::set_bestiary_row(row);
}

/// The module root's report lines (empty before [`configure`]).
pub fn module_report() -> Vec<String> {
    MODULES.get().map(|m| m.boot.report()).unwrap_or_default()
}

/// The realm window's overlay was made (realm_ui `run`): every options page with the client's notes, unless
/// `D2R_CLIENT_OPTIONS=0` keeps the NPC Speech restriction.
pub fn configure_realm(overlay: &mut Overlay) {
    if switch_on(OPTIONS_ENV) {
        overlay.options.set_host(support::CLIENT);
        register_skill_option_readers();
    }
}

/// Character select's Settings: the options window on its own layout.
pub fn open_options(o: &mut Overlay) {
    o.options.show_panel(d2r_ui::options::SETTINGS);
    o.open(Screen::Options);
}

/// Character select's cog (`OnlinePlaySettingsButton`): the online game settings window (`onlinegamesettingspanelhd.json`,
/// one tab, Accept / Default / Cancel on the options store).
/// tcpip-ui: the TCP/IP character select's cog opens it (public host, port).
pub fn open_online_game_settings(o: &mut Overlay) {
    o.options.show_panel(d2r_ui::options::ONLINE_SETTINGS);
    o.open(Screen::Options);
}

/// Esc reached the clear HUD: the menu, or the options window with the menu off.
pub fn open_from_hud(o: &mut Overlay) {
    o.open(if switch_on(PAUSE_ENV) { Screen::Pause } else { Screen::Options });
}

/// The Windows virtual-key code of a key event for the overlay's screens (named keys, letters, digits; F-keys as
/// hidden aliases only).
pub fn vk_of(event: &KeyEvent) -> Option<usize> {
    let named = |n: NamedKey| -> Option<usize> {
        Some(match n {
            NamedKey::Escape => VK_ESCAPE,
            NamedKey::Enter => 0x0D,
            NamedKey::Backspace => 0x08,
            NamedKey::Tab => 0x09,
            NamedKey::Space => 0x20,
            NamedKey::PageUp => 0x21,
            NamedKey::PageDown => 0x22,
            NamedKey::End => 0x23,
            NamedKey::Home => 0x24,
            NamedKey::ArrowLeft => 0x25,
            NamedKey::ArrowUp => 0x26,
            NamedKey::ArrowRight => 0x27,
            NamedKey::ArrowDown => 0x28,
            NamedKey::Delete => 0x2E,
            NamedKey::Insert => 0x2D,
            NamedKey::Shift => 0x10,
            NamedKey::Control => 0x11,
            NamedKey::Alt => 0x12,
            NamedKey::F1 => 0x70,
            NamedKey::F2 => 0x71,
            NamedKey::F3 => 0x72,
            NamedKey::F4 => 0x73,
            NamedKey::F5 => 0x74,
            NamedKey::F6 => 0x75,
            NamedKey::F7 => 0x76,
            NamedKey::F8 => 0x77,
            NamedKey::F9 => 0x78,
            NamedKey::F10 => 0x79,
            NamedKey::F11 => 0x7A,
            NamedKey::F12 => 0x7B,
            _ => return None,
        })
    };
    match event.logical_key.as_ref() {
        Key::Named(n) => named(n),
        Key::Character(c) => {
            let ch = c.chars().next()?.to_ascii_uppercase();
            match ch {
                'A'..='Z' | '0'..='9' => Some(ch as usize),
                ' ' => Some(0x20),
                '-' => Some(0xBD),
                '=' | '+' => Some(0xBB),
                _ => {
                    let code = match event.physical_key {
                        winit::keyboard::PhysicalKey::Code(k) => format!("{k:?}"),
                        winit::keyboard::PhysicalKey::Unidentified(_) => String::new(),
                    };
                    d2r_ui::bindings::game_keys::vk_for(None, &code).map(usize::from)
                }
            }
        }
        _ => None,
    }
}

/// A key press while a screen is open (module note). Returns whether the overlay took it.
pub fn key(o: &mut Overlay, event: &KeyEvent) -> bool {
    let Some(vk) = vk_of(event) else { return false };
    key_vk(o, vk)
}

/// [`key`] by virtual-key code (the headless script).
pub fn key_vk(o: &mut Overlay, vk: usize) -> bool {
    let used = o.key(vk);
    after_frame(o);
    used
}

/// After the overlay's frame or key: with the menu off, a return to the menu closes the window's screens (the earlier
/// options-only window).
pub fn after_frame(o: &mut Overlay) -> bool {
    if !switch_on(PAUSE_ENV) && o.screen == Screen::Pause {
        o.open(Screen::Closed);
        return true;
    }
    false
}

/// Save and Exit was chosen in the menu.
pub fn exit_requested(o: &Overlay) -> bool {
    o.quit_requested()
}

/// A key the game key file leaves free (`vk`, Shift held): the viewer command bound to it, when the client carries
/// it out (module note). Returns whether a command ran.
pub fn viewer_key(w: &mut Window, o: &Overlay, vk: usize, shift: bool, auto_map: [Option<Input>; 2]) -> bool {
    let input = if shift { Input::ShiftKey(vk as u16) } else { Input::Key(vk as u16) };
    if w.automap.key(super::automap::map_key(o.options.bindings(), auto_map, input), &o.options.store) {
        return true;
    }
    if switch_on(super::HUD_ENV) && super::hud::is_hud_key(o.options.bindings(), input) {
        w.hud.toggle();
        return true;
    }
    if command_key(o.options.bindings(), "zoom", input) {
        return super::live::zoom_command();
    }
    false
}

/// Whether `input` is bound to the Controls command `id` (either slot).
pub fn command_key(b: &d2r_ui::bindings::Bindings, id: &str, input: Input) -> bool {
    d2r_ui::bindings::COMMANDS.iter().position(|c| c.id == id).is_some_and(|ci| (0..2).any(|slot| b.get(ci, slot) == Some(input)))
}

/// Down presses from the menu's current row (its default row on a fresh open, `Overlay::pause_focus`) to the row
/// whose message is `message`, with the menu's own skip rule (rows without an action are skipped). The live check and
/// the GPU dump choose rows with it as a keyboard user does.
pub fn presses_to(o: &mut Overlay, message: &str) -> Option<usize> {
    let mut rows = Vec::new();
    let mut default = 0;
    o.custom(&d2r_ui::ui::Input::default(), 1920, 1080, |ui| {
        rows = d2r_ui::pause::all_rows(ui);
        default = d2r_ui::pause::default_focus(ui);
    });
    let enabled: Vec<bool> = rows.iter().map(|r| d2r_ui::pause::action_of(&r.message).is_some()).collect();
    let target = rows.iter().position(|r| r.message == message)?;
    let n = rows.len();
    let (mut at, mut presses) = (o.pause_focus().unwrap_or(default), 0);
    while at != target {
        for _ in 0..n {
            at = (at + 1) % n;
            if enabled[at] {
                break;
            }
        }
        presses += 1;
        if presses > n {
            return None;
        }
    }
    Some(presses)
}

/// Down to the row whose message is `message`, then Enter (the menu acts on its next frame).
pub fn choose(o: &mut Overlay, message: &str) -> Result<(), String> {
    const VK_DOWN: usize = 0x28;
    let n = presses_to(o, message).ok_or_else(|| format!("no menu row {message}"))?;
    for _ in 0..n {
        key_vk(o, VK_DOWN);
    }
    key_vk(o, d2r_ui::overlay::VK_RETURN);
    Ok(())
}

#[cfg(all(test, windows))]
mod rejoin_tests;
