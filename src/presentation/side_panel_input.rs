//! Pointer lifetime for a newly shown or replaced left panel snapshot.

use d2r_ui::ui::Input;

#[derive(Default)]
pub(super) struct PanelPress {
    awaiting_up: bool,
}

impl PanelPress {
    pub(super) fn reset(&mut self) {
        self.awaiting_up = true;
    }

    /// Keep input out of the first draw and through release of any inherited press.
    pub(super) fn blocks(&mut self, input: &Input) -> bool {
        let blocked = self.awaiting_up;
        self.awaiting_up &= input.down;
        blocked
    }
}
