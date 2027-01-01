//! The client's skill keys and the Display Active Skill Bindings row.
//!
//! **Keys**. [`client_keys`] applies the client defaults after `window::load_keys` loads the game's bindings.
//! Skills 1–8 can be used without function keys, leaving digits 1–4 for the belt.
//! 1. The client's Controls page has its own document `keybindings-client.json` (settings folder, beside the viewer's
//!    `keybindings.json`) with the client's defaults ([`client_defaults`], `options::HostKeys`): the viewer keeps its
//!    digit skill keys, the client its letters; both stay editable on their own Controls page.
//! 2. The client defaults ([`SKILL_KEYS`]) assign D J L U X Y to Skills 1–6 and tentatively use 5 and 6
//!    for Skills 7–8. The default key file (preset 0, 138 records) binds 19 letters and belt digits 1–4.
//!    K is reserved for recording. Zoom uses F (id 57), freeing J. The client omits conflicting viewer
//!    bindings for fly and DLSS. Swap Weapons uses W.
//! 3. A Controls row the user changed against the client's defaults replaces the game command's keys
//!    ([`apply_client_overrides`]: the skill rows directly, because `GameKeys::apply_overrides` compares against the
//!    viewer's defaults and would drop a user's Skill 1 on the digit 1, the viewer's default; the other rows through
//!    it).
//! 4. Skill 1-8 rows at the client's defaults: the letter becomes Key 1, the key file's Key 1 (F1-F8 in the original
//!    defaults) stays as Key 2 (hidden alias: the labels name the first key). Skill 9-16 keep the key file's keys.
//! 5. A belt key that is also a skill key leaves the belt (the skill wins). With the client's defaults no digit 1-4 is
//!    a skill key, so the belt keeps 1-4.
//!
//! `D2R_CLIENT_SKILL_KEYS=0` keeps the game key file alone (F1-F8, belt 1-4).
//!
//! **Bind row** ([`bind_row`]): the always-shown skill bar of the Gameplay row Display Active Skill Bindings
//! (`gameplay.skill_bindings`, default on; installed tooltip "display active hotkey bound skills on the in-game UI").
//! Display Active Skill Bindings is independent of Quick Cast. Even
//! without Quick Cast the bar shows every skill that has a key binding. Quick Cast Skills ([`super::quick_cast`]) only
//! changes what a key does (select vs cast), not the bar. The row lists the skills on the server's hotkey slots that
//! have a key, in slot order, drawn by `d2r_ui::playtest_hud::draw_skill_binds` (the installed `hudpanelhd.json`
//! `SkillBindTemplate`: rect (690, 80) scale 0.9 in the HUD panel, `skillsOnRow` 13; at 3840x2160 the first icon
//! starts at (1156, 1828), 117 px, and the ref's first icon at (1157, 1826) of the same size confirms it). Skills the
//! use check forbids draw red ([`super::skill_use`]). `D2R_CLIENT_SKILL_BINDS=0` hides it.
use d2r_ui::bindings::game_keys::{GameCommand, GameKeys, KEY_FILE_ROWS};
use d2r_ui::bindings::{Bindings, Input, COMMANDS};
use d2r_ui::playtest_hud::{Icon, SkillSlot};

use crate::presentation::Snapshot;

/// The skill key rule's off switch (module note).
pub const ENV: &str = "D2R_CLIENT_SKILL_KEYS";
/// The bind row's off switch.
pub const BINDS_ENV: &str = "D2R_CLIENT_SKILL_BINDS";
/// The client's Controls document (module note, step 1).
pub const DOC: &str = "keybindings-client.json";
/// Skill 1-8 of the client's defaults (module note, step 2): D J L U X Y 5 6.
pub const SKILL_KEYS: [u16; 8] = [0x44, 0x4A, 0x4C, 0x55, 0x58, 0x59, 0x35, 0x36];
/// Default Zoom key (id 57, F).
pub const ZOOM_KEY: u16 = 0x46;
/// Default Swap Weapons key (W).
pub const SWAP_KEY: u16 = 0x57;

fn row(id: &str) -> Option<usize> {
    COMMANDS.iter().position(|c| c.id == id)
}

/// Client commands from the applied Controls document. No inferred key-file ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LootAction {
    OpenFilter,
    ShowUnfiltered,
}

/// Resolve one exact input after modal and modifier gating. Keep both user slots and
/// other game bindings authoritative, including aliases absent from the Controls list.
pub fn loot_action(keys: &GameKeys, bindings: &Bindings, input: Input) -> Option<LootAction> {
    let open = row("loot_filter")?;
    let show = row("show_items_unfiltered")?;
    let assigned = |ci| (0..2).any(|slot| bindings.get(ci, slot) == Some(input));
    let action = if assigned(open) {
        LootAction::OpenFilter
    } else if assigned(show) {
        LootAction::ShowUnfiltered
    } else if input == Input::Key(0xdc) && bindings.unbound(show)
        && !bindings.slots.iter().any(|pair| pair.contains(&Some(input)))
    {
        // Backslash is only a fallback. The client's U remains Skill 4.
        LootAction::ShowUnfiltered
    } else {
        return None;
    };
    (!keys.uses_input(input)).then_some(action)
}

/// The client's Controls defaults (module note, step 2).
/// Default screen bindings and key file ids for [`d2r_ui::bindings::HOST_ROWS`].
/// Party uses P (id 2) and Mercenary uses O (id 54).
pub const HOST_SCREEN_KEYS: [(&str, u16); 2] = [("party", 0x50), ("hireling", 0x4F)];
const HOST_SCREEN_IDS: [(&str, u32); 2] = [("party", 2), ("hireling", 54)];

pub fn client_defaults() -> Bindings {
    let mut b = Bindings::default();
    let mut taken = Vec::new();
    for (n, vk) in SKILL_KEYS.iter().enumerate() {
        if let Some(ci) = row(&format!("skill{}", n + 1)) {
            b.slots[ci] = [Some(Input::Key(*vk)), None];
            taken.push(ci);
        }
    }
    if let Some(ci) = row("zoom") {
        b.slots[ci] = [Some(Input::Key(ZOOM_KEY)), None];
        taken.push(ci);
    }
    if let Some(ci) = row("weapons") {
        b.slots[ci] = [Some(Input::Key(SWAP_KEY)), None];
        taken.push(ci);
    }
    // ui: the Party / Mercenary Screen rows show the keys the client dispatches (the installed default key
    // file: id 2 = P, id 54 = O); the viewer rows that held them (DLSS Preset Next P, Original Game View O) drop them.
    for (id, vk) in HOST_SCREEN_KEYS {
        if let Some(ci) = row(id) {
            b.slots[ci] = [Some(Input::Key(vk)), None];
            taken.push(ci);
        }
    }
    let used: Vec<Input> = taken.iter().flat_map(|&ci| b.slots[ci].into_iter().flatten()).collect();
    for (ci, slots) in b.slots.iter_mut().enumerate() {
        if taken.contains(&ci) {
            continue;
        }
        for x in slots.iter_mut() {
            if x.is_some_and(|i| used.contains(&i)) {
                *x = None;
            }
        }
    }
    b
}

/// Step 3 (module note): any Controls row that differs from the client's defaults replaces that game command's
/// keys directly — including when a user rebinds a client row to what happened to be the viewer's default (for
/// example Skill 1 on digit `1`, Swap Weapons on `G`, or Zoom on `J`). Returns the changed skill numbers.
pub fn apply_client_overrides(keys: &mut GameKeys, bindings: &Bindings) -> Vec<u8> {
    let d = client_defaults();
    let mut own_skills = Vec::new();
    for (ci, slots) in bindings.slots.iter().enumerate() {
        if d.slots.get(ci) == Some(slots) {
            continue;
        }
        let skill = COMMANDS[ci].id.strip_prefix("skill").and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=16).contains(n));
        if let Some(n) = skill {
            keys.set_inputs(GameCommand::Skill(n), *slots);
            keys.notes.push(format!("override: Skill {n} from the client's Controls tab"));
            own_skills.push(n);
        } else if let Some((_, id)) = HOST_SCREEN_IDS.iter().find(|(id, _)| *id == COMMANDS[ci].id) {
            // A Party / Mercenary row changed in Controls (also cleared) replaces the key file's keys,
            // so the screen never opens on a key the list does not name for it.
            keys.set_by_id(*id, *slots);
            keys.notes.push(format!("override: {} from the client's Controls tab", COMMANDS[ci].id));
        } else if let Some(game_name) = COMMANDS[ci].game_name {
            if let Some(cmd) = GameCommand::all().into_iter().find(|c| c.game_name() == game_name) {
                keys.set_inputs(cmd, *slots);
                keys.notes.push(format!("override: {game_name} from the client's Controls tab"));
            }
        }
    }
    own_skills
}

/// Measured defaults of the movement commands (key file ids and virtual keys): run Ctrl, run lock R, stand still Shift,
/// force move E. They count while the key file has no key for the command (`window::move_input` module note).
pub const MOVEMENT_DEFAULTS: [(u32, u16); 4] = [(34, 0x11), (35, 0x52), (36, 0x10), (59, 0x45)];

static KEY_FILE: std::sync::RwLock<Option<GameKeys>> = std::sync::RwLock::new(None);

/// Keeps the keys of the game's key file for [`hidden_inputs`].
pub fn keep_key_file(keys: &GameKeys) {
    *KEY_FILE.write().unwrap_or_else(|e| e.into_inner()) = Some(keys.clone());
}

/// Key file commands without a [`GameCommand`] that the client acts on, with their string keys. A key file also holds
/// commands the client does nothing with, such as Help or the spoken messages. Their keys are free.
const MORE_COMMANDS: [(u32, &str); 10] = [
    (3, "CfgMessageLog"), (34, "CfgRun"), (35, "CfgRunLock"), (36, "CfgStandStill"), (37, "CfgShowItems"), (59, "CfgForceMove"),
    (63, "CfgMoveUp"), (64, "CfgMoveRight"), (65, "CfgMoveDown"), (66, "CfgMoveLeft"),
];

/// Every input the client uses with these Controls bindings, also those no row shows, such as F1-F8 for Skill 1-8.
/// Each has its command's string key. The default keys of mods stay away from them.
pub fn hidden_inputs(bindings: &Bindings) -> Vec<(Input, String)> {
    let file = KEY_FILE.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    let keys = client_keys(file, bindings);
    let name = |id: u32| {
        let more = || KEY_FILE_ROWS.iter().chain(&MORE_COMMANDS).find(|r| r.0 == id).map(|r| r.1.to_string());
        GameCommand::from_id(id).map(|c| c.game_name()).or_else(more)
    };
    let movement = MOVEMENT_DEFAULTS.into_iter().filter(|d| keys.by_id(d.0) == [None, None]).map(|(id, vk)| (id, Input::Key(vk)));
    let show_items = d2r_ui::ground_labels::show_items_keys(&keys).into_iter().flatten().map(|input| (37, input));
    let chat = (Input::Key(0x0D), "CfgChat".to_string());
    keys.bound().filter(|b| b.0 != 37).chain(movement).chain(show_items).filter_map(|(id, input)| Some((input, name(id)?))).chain([chat]).collect()
}

/// The game's keys with the client's skill key rule (module note). Notes go to `keys.notes`.
pub fn client_keys(mut keys: GameKeys, bindings: &Bindings) -> GameKeys {
    if !super::switch_on(ENV) {
        keys.notes.push(format!("skill keys: the key file alone ({ENV}=0)"));
        return keys;
    }
    let file: Vec<_> = (1..=8u8).map(|n| keys.inputs(GameCommand::Skill(n))).collect();
    let own = apply_client_overrides(&mut keys, bindings);
    for n in 1..=8u8 {
        if own.contains(&n) {
            continue; // the user's own Controls keys (step 3)
        }
        let letter = Some(Input::Key(SKILL_KEYS[usize::from(n - 1)]));
        let alias = file[usize::from(n - 1)].iter().flatten().copied().find(|i| Some(*i) != letter);
        keys.set_inputs(GameCommand::Skill(n), [letter, alias]);
    }
    let skill: Vec<_> = (1..=16u8).flat_map(|n| keys.inputs(GameCommand::Skill(n))).flatten().collect();
    for c in 1..=4u8 {
        let belt = keys.inputs(GameCommand::Belt(c));
        let kept = belt.map(|i| i.filter(|i| !skill.contains(i)));
        if kept != belt {
            keys.set_inputs(GameCommand::Belt(c), kept);
            keys.notes.push(format!("skill keys: Belt {c} gave {:?} to a skill key", belt.iter().flatten().filter(|i| skill.contains(i)).collect::<Vec<_>>()));
        }
    }
    keys.notes.push("skill keys: Skill 1-8 on the client's Controls rows (D J L U X Y 5 6 by default), the key file's keys as aliases".into());
    keys
}

/// Whether the applied Controls bindings changed since the last call (the window reloads its keys then).
pub fn bindings_changed(seen: &mut Option<Vec<[Option<d2r_ui::bindings::Input>; 2]>>, bindings: &Bindings) -> bool {
    if seen.as_ref() == Some(&bindings.slots) {
        return false;
    }
    let first = seen.is_none();
    *seen = Some(bindings.slots.clone());
    !first
}

/// Whether the bind row shows (module note): the Display Active Skill Bindings row is on and the switch allows it;
/// Quick Cast plays no part.
pub fn binds_shown(store: &d2r_ui::options::store::Shared) -> bool {
    super::switch_on(BINDS_ENV)
        && store.read().is_ok_and(|s| s.get_bool(d2r_ui::options::store::gameplay::ids::SKILL_BINDINGS))
}

/// The bind row's buttons (module note): the server's hotkey slots with a skill and a key, in slot order, each with
/// its installed icon (`icon_of`, the window's skill tables), key name, quantity and the use check (`unusable` of the
/// skill and its owner, [`super::skill_use::Rule`]). Empty while hidden.
pub fn bind_row<'a>(shown: bool, snapshot: &Snapshot, icon_of: impl Fn(u16) -> Option<Icon<'a>>, unusable: impl Fn(u16, Option<u32>) -> bool, skill_keys: &'a [Option<String>; 16]) -> Vec<SkillSlot<'a>> {
    let Some(view) = snapshot.skills.as_deref().filter(|_| shown) else { return Vec::new() };
    view.hotkeys
        .iter()
        .zip(skill_keys)
        .filter_map(|(slot, key)| {
            let h = (*slot)?;
            let key = key.as_deref().filter(|k| !k.trim().is_empty())?;
            let icon = icon_of(h.skill)?;
            let quantity = view.selectable.iter().find(|s| s.id == h.skill && s.source == h.source).and_then(|s| s.quantity).map(u32::from);
            Some(SkillSlot { icon: Some(icon), hotkey: Some(key), quantity, unusable: unusable(h.skill, h.source) })
        })
        .collect()
}

#[cfg(test)]
mod loot_tests {
    use super::*;
    use d2r_ui::options::Options;

    #[test]
    fn loot_capture_apply_reload_and_conflict_use_the_client_document() {
        let open = row("loot_filter").unwrap();
        let show = row("show_items_unfiltered").unwrap();
        let mut options = Options::in_memory();
        options.set_host(super::super::support::CLIENT);
        let before = options.bindings().clone();
        assert_eq!(before, client_defaults());
        options.begin_edit();
        options.start_capture(open, 1);
        options.capture_key(Input::Key(0x10));
        options.capture_key(Input::Key(0xdb));
        options.start_capture(show, 0);
        options.capture_key(Input::Mouse(5));
        assert_eq!(options.bindings(), &before);
        options.apply();
        options.reload();
        let saved = options.bindings();
        let keys = client_keys(GameKeys::defaults(), saved);
        assert_eq!(loot_action(&keys, saved, Input::ShiftKey(0xdb)), Some(LootAction::OpenFilter));
        assert_eq!(loot_action(&keys, saved, Input::Key(0xdb)), None);
        assert_eq!(loot_action(&keys, saved, Input::Mouse(5)), Some(LootAction::ShowUnfiltered));
        assert_eq!(loot_action(&keys, saved, Input::Key(0xdc)), None);
        for (i, slots) in before.slots.iter().enumerate() {
            if i != open && i != show {
                assert_eq!(&saved.slots[i], slots, "{}", COMMANDS[i].id);
            }
        }
        options.begin_edit();
        options.start_capture(open, 0);
        options.capture_key(Input::Mouse(5));
        options.apply();
        options.reload();
        let saved = options.bindings();
        assert!(saved.unbound(show));
        assert_eq!(loot_action(&keys, saved, Input::Mouse(5)), Some(LootAction::OpenFilter));
        assert_eq!(loot_action(&keys, saved, Input::Key(0xdc)), Some(LootAction::ShowUnfiltered));
        let applied = saved.clone();
        options.begin_edit();
        options.defaults(d2r_ui::options::Page::KeyBindings);
        options.discard();
        assert_eq!(options.bindings(), &applied);
        options.defaults(d2r_ui::options::Page::KeyBindings);
        options.apply();
        options.reload();
        assert_eq!(options.bindings(), &before);
    }

    #[test]
    fn loot_wheel_reassignment_leaves_the_other_skill_cycle_direction_intact() {
        let mut b = client_defaults();
        b.assign(row("show_items_unfiltered").unwrap(), 1, Input::WheelUp);
        let mut keys = GameKeys::defaults();
        apply_client_overrides(&mut keys, &b);
        assert_eq!(loot_action(&keys, &b, Input::WheelUp), Some(LootAction::ShowUnfiltered));
        assert_eq!(loot_action(&keys, &b, Input::WheelDown), None);
        assert!(keys.inputs(GameCommand::SkillNext).contains(&Some(Input::WheelDown)));
    }

    #[test]
    fn loot_backslash_yields_to_other_bindings_and_both_user_slots() {
        let mut b = client_defaults();
        let mut keys = client_keys(GameKeys::defaults(), &b);
        let open = row("loot_filter").unwrap();
        let show = row("show_items_unfiltered").unwrap();
        let slash = Input::Key(0xdc);
        assert_eq!(loot_action(&keys, &b, slash), Some(LootAction::ShowUnfiltered));
        for vk in [b'C', b'L', b'U'] {
            assert_eq!(loot_action(&keys, &b, Input::Key(vk.into())), None);
        }
        keys.set_by_id(1000, [None, Some(slash)]);
        assert_eq!(loot_action(&keys, &b, slash), None);
        keys.set_by_id(1000, [None, None]);
        b.assign(row("record").unwrap(), 1, slash);
        assert_eq!(loot_action(&keys, &b, slash), None);
        b.assign(open, 0, slash);
        assert_eq!(loot_action(&keys, &b, slash), Some(LootAction::OpenFilter));
        b.clear(open, 0);
        b.assign(show, 1, Input::Key(0xdd));
        assert_eq!(loot_action(&keys, &b, slash), None);
        assert_eq!(loot_action(&keys, &b, Input::Key(0xdd)), Some(LootAction::ShowUnfiltered));
        b.assign(show, 0, slash);
        assert_eq!(loot_action(&keys, &b, slash), Some(LootAction::ShowUnfiltered));
        assert_eq!(loot_action(&keys, &b, Input::Key(0xdd)), Some(LootAction::ShowUnfiltered));
    }

    #[test]
    fn loot_rows_do_not_claim_older_documents_backslash() {
        let base = client_defaults();
        let b = Bindings::from_text_over(r#"{"bindings":{"record":["key:0xdc",null]}}"#, base);
        assert_eq!(b.get(row("record").unwrap(), 0), Some(Input::Key(0xdc)));
        assert!(b.unbound(row("loot_filter").unwrap()));
        assert!(b.unbound(row("show_items_unfiltered").unwrap()));
        assert_eq!(loot_action(&GameKeys::defaults(), &b, Input::Key(0xdc)), None);
    }

    #[test]
    fn client_overrides_apply_viewer_default_rebinds_side_mouse_numpad_and_reset() {
        let mut b = client_defaults();
        let weapons = row("weapons").unwrap();
        let zoom = row("zoom").unwrap();
        let skill1 = row("skill1").unwrap();
        let skill2 = row("skill2").unwrap();

        // Rebinding Swap Weapons to G (0x47, viewer default) and Zoom to J (0x4A, viewer default) must apply.
        b.assign(weapons, 0, Input::Key(0x47));
        b.assign(zoom, 0, Input::Key(0x4A));
        // Rebinding Skill 1 to Mouse 4 and Skill 2 to Numpad 3 must survive client_keys().
        b.assign(skill1, 0, Input::Mouse(4));
        b.assign(skill2, 0, Input::Key(0x63));

        let keys = client_keys(GameKeys::defaults(), &b);
        assert_eq!(keys.inputs(GameCommand::SwapWeapons), [Some(Input::Key(0x47)), None]);
        assert_eq!(keys.inputs(GameCommand::Zoom), [Some(Input::Key(0x4A)), None]);
        assert_eq!(keys.inputs(GameCommand::Skill(1)), [Some(Input::Mouse(4)), None]);
        assert_eq!(keys.inputs(GameCommand::Skill(2)), [Some(Input::Key(0x63)), None]);

        // Unbinding Swap Weapons clears it completely instead of falling back to W.
        b.clear(weapons, 0);
        let keys_unbound = client_keys(GameKeys::defaults(), &b);
        assert_eq!(keys_unbound.inputs(GameCommand::SwapWeapons), [None, None]);

        // Resetting to client_defaults restores W (Swap Weapons), F (Zoom), and default skill letters.
        let reset = client_keys(GameKeys::defaults(), &client_defaults());
        assert_eq!(reset.inputs(GameCommand::SwapWeapons), [Some(Input::Key(SWAP_KEY)), None]);
        assert_eq!(reset.inputs(GameCommand::Zoom), [Some(Input::Key(ZOOM_KEY)), None]);
        assert_eq!(reset.inputs(GameCommand::Skill(1))[0], Some(Input::Key(SKILL_KEYS[0])));
    }

    #[test]
    fn keys_without_a_row_are_known_to_the_controls_page() {
        /// The key file is one for the process. A failure must not leave this test's.
        struct Restore(Option<GameKeys>);
        impl Drop for Restore {
            fn drop(&mut self) {
                *KEY_FILE.write().unwrap_or_else(|e| e.into_inner()) = self.0.take();
            }
        }
        let _restore = Restore(KEY_FILE.write().unwrap().take());
        let name = |vk| hidden_inputs(&client_defaults()).into_iter().find(|h| h.0 == Input::Key(vk)).map(|h| h.1);
        assert_eq!(name(0x70).as_deref(), Some("CfgSkill1"), "F1 is the second key of Skill 1");
        assert_eq!(name(0x0D).as_deref(), Some("CfgChat"));
        assert_eq!(name(0x52).as_deref(), Some("CfgRunLock"));
        assert_eq!(name(0x12).as_deref(), Some("CfgShowItems"));
        // A measured key file has a spoken message on F10 and the message log on M.
        let mut file = GameKeys::default();
        file.set_by_id(9, [Some(Input::Key(0x79)), None]);
        file.set_by_id(3, [Some(Input::Key(0x4D)), None]);
        keep_key_file(&file);
        assert_eq!(name(0x4D).as_deref(), Some("CfgMessageLog"));
        assert_eq!(name(0x79), None, "the client does nothing with spoken messages");
    }
}
