//! Confirmation for assigning all remaining stat points to one attribute.
//!
//! SOURCE (installed `data/local/lng/strings/ui.json`, read from the local CASC storage 2026-12-08):
//! - `AssignAllStatPointsConfirmation` (id 27226) "Are you sure you want to assign all available stat points?" is the
//!   prompt. No "do not show again" string exists next to it.
//! - The box is the installed in-game `confirmationmodalhd.json` (`ConfirmationModal`, read by
//!   `vendor_panel::transaction::ConfirmLayout`), with its Confirm / Dismiss buttons and the layout's labels.
//!
//! Every Shift+click asks for confirmation. Ctrl+click spends five points immediately.
//! Yes (`@Yes`, 22965) spends all remaining points, and No (`@No`, 22966) sends nothing.
//! Enter chooses Yes and Esc chooses No.
//! `D2R_ASSIGN_ALL_CONFIRM=0` spends at once without the box.

use d2r_ui::draw::Rect;
use d2r_ui::text::{HAlign, VAlign};
use d2r_ui::ui::{id, Ui};
use d2r_ui::vendor_panel::transaction::ConfirmLayout;

/// The installed prompt key.
pub(super) const PROMPT_KEY: &str = "@AssignAllStatPointsConfirmation";
/// The installed button labels of the retail box ("YES" / "NO").
const YES_KEY: &str = "@Yes";
const NO_KEY: &str = "@No";

/// `D2R_ASSIGN_ALL_CONFIRM=0` turns the box off.
pub(super) fn assign_all_confirm_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_ASSIGN_ALL_CONFIRM").map_or(true, |v| v.trim() != "0"))
}

/// The confirmation state: the attribute slot asked about and a key answer for the next draw.
#[derive(Debug, Default)]
pub(super) struct AssignAllConfirm {
    layout: Option<ConfirmLayout>,
    layout_failed: bool,
    asking: Option<usize>,
    key_answer: Option<bool>,
}

impl AssignAllConfirm {
    pub(super) fn is_open(&self) -> bool {
        self.asking.is_some()
    }

    /// Whether a Shift spend on `slot` must ask first (every Shift spend asks); if so the box opens for it.
    pub(super) fn needs_confirmation(&mut self, slot: usize) -> bool {
        if !assign_all_confirm_on() || self.layout_failed {
            return false;
        }
        self.asking = Some(slot);
        self.key_answer = None;
        true
    }

    /// Enter (Yes) or Esc (No) while the box is open.
    pub(super) fn key(&mut self, yes: bool) {
        if self.is_open() {
            self.key_answer = Some(yes);
        }
    }

    /// Close without an answer (the Character panel closed).
    pub(super) fn cancel(&mut self) {
        self.asking = None;
        self.key_answer = None;
    }

    /// Resolve a Yes / No for the open box: `Some(slot)` after a Yes (spend all on it now).
    fn answer(&mut self, yes: bool) -> Option<usize> {
        let slot = self.asking.take()?;
        self.key_answer = None;
        yes.then_some(slot)
    }

    /// Draw the open box over the panels; `Some(slot)` when the user said Yes this frame.
    pub(super) fn draw(&mut self, u: &mut Ui<'_>) -> Option<usize> {
        self.asking?;
        if let Some(yes) = self.key_answer {
            return self.answer(yes);
        }
        if self.layout.is_none() {
            match ConfirmLayout::load(u.assets) {
                Ok(l) => self.layout = Some(l),
                Err(e) => {
                    // Without the installed box the spend goes ahead unasked (logged once).
                    eprintln!("d2r-client: assign-all confirmation layout not read ({e}); spending without the box");
                    self.layout_failed = true;
                    return self.answer(true);
                }
            }
        }
        let layout = self.layout.as_ref()?;
        let origin = u.anchored(layout.anchor, layout.frame.at);
        let size = u.sheet_px(&layout.frame.sheet);
        u.interact(id(&["assign_all", "modal"]), Rect::new(origin[0], origin[1], size[0], size[1]), true);
        u.image(&layout.frame.sheet, layout.frame.frame, origin, [1.; 4]);
        let prompt = u.assets.text(PROMPT_KEY);
        layout.draw_prompt(u, origin, &prompt);
        let mut answer = None;
        for (b, wid, yes) in [(&layout.confirm, "assign_all/confirm", true), (&layout.dismiss, "assign_all/dismiss", false)] {
            let at = [origin[0] + u.px(b.at[0]), origin[1] + u.px(b.at[1])];
            // The box labels its buttons YES / NO using `Yes` / `No` (ui.json 22965 /
            // 22966) instead of the layout's `VerifyTransaction1/2` ("Yes" / "No", drawn in small capitals).
            let label = u.assets.text(if yes { YES_KEY } else { NO_KEY });
            let style = b.style.clone().align(HAlign::Center, VAlign::Center);
            if u.button(wid, &b.sheet, b.frames, at, &label, &style, true, false, None).clicked {
                answer = Some(yes);
            }
        }
        answer.and_then(|yes| self.answer(yes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assign_all_asks_on_every_shift_spend() {
        let mut c = AssignAllConfirm::default();
        assert!(!c.is_open());
        assert!(c.needs_confirmation(3), "the first Shift spend asks");
        assert!(c.is_open());
        c.key(false);
        assert_eq!(c.key_answer, Some(false));
        assert_eq!(c.answer(false), None, "No spends nothing");
        assert!(!c.is_open());
        assert!(c.needs_confirmation(0), "after a No it asks again");
        assert_eq!(c.answer(true), Some(0), "Yes spends on the asked slot");
        assert!(c.needs_confirmation(2), "after a Yes the next Shift spend asks again (retail: every Shift+click)");
        assert!(c.is_open());
        assert_eq!(c.answer(true), Some(2));
        let mut d = AssignAllConfirm::default();
        d.needs_confirmation(1);
        d.cancel();
        assert!(!d.is_open(), "closing the panel drops the question");
    }
}
