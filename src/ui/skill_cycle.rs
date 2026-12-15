//! Select Previous Skill / Select Next Skill (key file ids 39 / 40, `Cfgskillup` / `Cfgskilldown`).
//!
//! **Keys.** The game key file's bindings, with the client's Controls rows `skill_prev` / `skill_next` applied
//! (`skill_keys::client_keys`, `GameKeys::apply_overrides`). The installed defaults are the mouse wheel: up = Previous,
//! down = Next (`game_keys` defaults, SOURCE installed key file). A key bound to them works as well ([`key_steps`]);
//! the wheel steps once per notch ([`wheel_steps`]) while the pause menu is closed (the menu, Options and Bestiary
//! pages scroll with it).
//!
//! The following cycling rules are tentative.
//! - Skip cycling when confirmed life is zero (assumed dead).
//! - Start one step beyond the last slot activated by a hotkey or a cycle. Wrap once across the 16 slots
//!   in `SkillsView::hotkeys` (0x7B). Before the first activation, start after the current right skill's
//!   slot or just before slot 0 if unbound. The original starting position is unknown.
//! - Keep only right-hand skills selectable by `window::skill_key`. The player must have the skill
//!   from that owner, with charges remaining for item skills.
//! - Select the result with 0x3C, just like pressing its hotkey.
//!
//! ON by default; `D2R_CLIENT_SKILL_CYCLE=0` turns it off.

use d2r_ui::bindings::game_keys::{GameCommand, GameKeys};
use d2r_ui::bindings::Input;

use crate::presentation::{Action, SkillHotkey, SkillSide, Snapshot};

pub const ENV: &str = "D2R_CLIENT_SKILL_CYCLE";
const SLOTS: i32 = 16;

/// Last activated hotkey slot.
#[derive(Default)]
pub struct Cycle {
    last: Option<u8>,
}

/// The steps of one key press: -1 Previous, +1 Next, 0 neither.
pub fn key_steps(keys: &GameKeys, input: Input) -> i32 {
    let bound = |c| keys.inputs(c).contains(&Some(input));
    if bound(GameCommand::SkillPrevious) {
        -1
    } else if bound(GameCommand::SkillNext) {
        1
    } else {
        0
    }
}

/// The steps of `notches` wheel notches (positive = up), through whichever command each wheel direction is bound to.
pub fn wheel_steps(keys: &GameKeys, notches: i32) -> i32 {
    let input = if notches > 0 { Input::WheelUp } else { Input::WheelDown };
    key_steps(keys, input) * notches.abs()
}

/// The slot `steps` usable right-hand slots away from `from` (None starts before slot 0),
/// or None when no slot qualifies. With more steps than usable slots, the last one found.
pub fn pick(hotkeys: &[Option<SkillHotkey>; 16], usable: impl Fn(&SkillHotkey) -> bool, from: Option<u8>, steps: i32) -> Option<u8> {
    if steps == 0 {
        return None;
    }
    let dir = steps.signum();
    let mut left = steps.abs();
    let mut found = None;
    let mut cur = match from {
        Some(f) => i32::from(f) + dir,
        None if dir > 0 => 0,
        None => SLOTS - 1,
    };
    for _ in 0..SLOTS {
        cur = cur.rem_euclid(SLOTS);
        if hotkeys[cur as usize].is_some_and(|h| h.side == SkillSide::Right && usable(&h)) {
            found = Some(cur as u8);
            left -= 1;
            if left == 0 {
                break;
            }
        }
        cur += dir;
    }
    found
}

impl Cycle {
    /// A Skill n key activated `slot` (the window's skill key, any hand).
    pub fn activated(&mut self, slot: Option<u8>) {
        if slot.is_some() {
            self.last = slot;
        }
    }

    /// The right skill select of `steps` (module rule), or None (nothing to send). `picker_open`: a hand picker is
    /// open (a skill key binds its tile then; the cycle does nothing).
    pub fn select(&mut self, snapshot: &Snapshot, picker_open: bool, steps: i32) -> Option<Action> {
        if steps == 0 || picker_open || !super::switch_on(ENV) || snapshot.hud.life == Some(0) {
            return None;
        }
        let weapon_set = snapshot.weapon_set?;
        let view = snapshot.skills.as_deref()?;
        let usable = |h: &SkillHotkey| view.selectable.iter().any(|s| s.id == h.skill && s.source == h.source);
        let from = self.last.or_else(|| {
            let right = snapshot.hud.right_skill?;
            let source = snapshot.hud.right_skill_source;
            view.hotkeys.iter().position(|h| h.is_some_and(|h| h.side == SkillSide::Right && h.skill == right && h.source == source)).map(|i| i as u8)
        });
        let slot = pick(&view.hotkeys, usable, from, steps)?;
        self.last = Some(slot);
        let h = view.hotkeys[usize::from(slot)]?;
        Some(Action::SelectSkill { side: SkillSide::Right, skill: h.skill, source: h.source, weapon_set, owner: snapshot.hud.skill_owner })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn right(skill: u16) -> Option<SkillHotkey> {
        Some(SkillHotkey { side: SkillSide::Right, skill, source: None })
    }

    #[test]
    fn pick_without_origin_starts_at_slot_0_forward_and_slot_15_backward() {
        let mut hotkeys = [None; 16];
        hotkeys[0] = right(36);
        hotkeys[14] = right(45);
        hotkeys[15] = right(54);
        assert_eq!(pick(&hotkeys, |_| true, None, 1), Some(0));
        assert_eq!(pick(&hotkeys, |_| true, None, -1), Some(15));
        assert_eq!(pick(&hotkeys, |_| true, Some(15), -1), Some(14));
        assert_eq!(pick(&hotkeys, |_| true, Some(15), 1), Some(0));
    }
}
