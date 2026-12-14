//! The trade window's panel rules: what opening and closing the player trade window does to the
//! other panels, and the window facts the 0x77 receiver reads (`wire::player_trade::TradeUiFacts`).
//!
//! Server 0x77 0 opens our request (state 1) and 0x77 1 opens the partner's request (state 2). The trade window
//! covers states 1 to 7. A conflicting panel can prevent a request from opening. [`UiState::follow_trade`]
//! updates the window each frame and [`UiState::trade_holds_panels`] guards other panel changes.
//!
//! - The flag follows the published window state (`TradeView::window_state` != 0). On its rise the window closes the
//!   inventory, the character panel (and Advanced Stats), the quest log, the skill tree, the hireling panel, the
//!   party screen, the waypoint list and the chat input. On its fall the inventory opens after 0x0D and closes
//!   otherwise, and the chat input closes.
//! - While the trade screen shows the grids (states 3 to 7) the inventory panel stands for the trade screen's own
//!   inventory: it is kept open, and its toggle and every local panel opening are refused while the flag is set.
//! - The receiver facts are sent as `WireCommand::TradeUiFacts` whenever they change.
//!
//! The inventory close button may hide it for only one frame during trade. The skill picker remains open.
//! Behavior with another dialog, Esc handling and inventory toggling on death remain unresolved.

use super::{PanelKind, UiState};
use crate::wire::player_trade::TradeUiFacts;

/// Opening the trade window closes these panels.
const CLOSED_BY_TRADE: [PanelKind; 8] = [
    PanelKind::Inventory,
    PanelKind::Character,
    PanelKind::AdvancedStats,
    PanelKind::QuestLog,
    PanelKind::SkillTree,
    PanelKind::Hireling,
    PanelKind::Party,
    PanelKind::Waypoints,
];

/// The window states the trade screen shows the grids in (module note).
fn page_state(state: u8) -> bool {
    (3..=7).contains(&state)
}

impl UiState {
    /// While trading, block other panels from opening.
    pub(super) fn trade_holds_panels(&self) -> bool {
        self.trade.ui_flag
    }

    pub(super) fn clear_trade_chat_pointer(&mut self) {
        self.reset_panel_pointer = true;
        self.discard_presses("trade-chat-focus");
    }

    /// Adopt the trade window state before accepting local input.
    pub(super) fn follow_trade_window(&mut self) -> u8 {
        let (state, closed) = self.snapshot.wire.as_deref().and_then(|v| v.trade.as_ref())
            .map_or((0, None), |t| (t.window_state, t.closed));
        if !page_state(state) && self.trade.gold_open() {
            self.trade.close_gold();
            self.gold_keys.clear();
        }
        let (set, was) = (state != 0, self.trade.ui_flag);
        if set == was {
            return state;
        }
        self.trade.ui_flag = set;
        self.chat_box.close();
        self.chat_window.close_trade_children();
        self.clear_trade_chat_pointer();
        if set {
            for kind in CLOSED_BY_TRADE {
                self.close_panel(kind);
            }
            if self.trace {
                eprintln!("d2r-client ui: trade window opened (state {state}): the left panels and the inventory closed");
            }
        } else if closed == Some(0x0D) && self.layout.is_some() {
            self.panel.set_open(true);
        } else {
            self.set_inventory_open(false);
        }
        state
    }

    /// Frame start: keep the trade inventory open and publish the current receiver facts.
    pub(super) fn follow_trade(&mut self) {
        let state = self.follow_trade_window();
        if page_state(state) && self.layout.is_some() && !self.panel.is_open() {
            self.panel.set_open(true);
        }
        let carried = self.snapshot.cursor_item.is_some() || {
            let parts = super::InventoryParts::new(self.snapshot.inventory.as_deref());
            self.panel.selected_item(&parts.inventory()).is_some()
        };
        let facts = TradeUiFacts {
            cursor_item: carried,
            chat_open: self.chat_box.is_open(),
            refuse_window: self.npc_menu.is_open() || self.vendor.is_open() || self.stash.is_open() || self.cube.is_open(),
        };
        self.trade.send_facts(facts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_trade_window_closes_the_classic_mode_1_panels() {
        // Only panels the window can dismiss belong in this list.
        assert_eq!(CLOSED_BY_TRADE.len(), 8);
        assert!(!CLOSED_BY_TRADE.contains(&PanelKind::Stash) && !CLOSED_BY_TRADE.contains(&PanelKind::Cube));
        assert!(!CLOSED_BY_TRADE.contains(&PanelKind::Vendor), "the shop refuses the trade window (mode 3)");
        assert!((1..=7).all(|s| page_state(s) == (s >= 3)));
    }
}
