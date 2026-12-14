//! clientwire 0x3E: the Scroll of Inifuss window (client 0x3E `WireCommand::ReadScroll`, server 0x50 quest 4).
//!
//! With an empty cursor, right-clicking an owned bag scroll toggles the window after the
//! transmogrify check. Use codes `bks` and `bkd` directly. Both are unique and have `useable` 0
//! in 1.14d misc.txt, but the installed D2R table sets it to 1. Retail parity remains tentative.
//! Other grids and `trs` (absent from 1.14d) are unsupported.
//!
//! Both scrolls show the background. The deciphered scroll (`bkd`) sends 0x3E with the item id
//! on every toggle, including closing, and waits for 0x50 quest 4 before displaying the order.
//! The response contains five u16 stone indices below 5 and a u16 pad. Store it and clear the wait
//! even if the window closed. Log invalid indices and omit them. Esc and the close button act locally.

use d2_gs::d2gs_messages::s2c::QuestSpecial;
use d2_gs::d2gs_messages::ClientMessage;
use d2_gs::quest_status::QuestValues;

use super::commands::WireCommand;
use super::Wire;
use crate::live_items::{LiveItems, Place};
use crate::presentation::Location;
use crate::world::ClientWorld;

/// `QUEST_A1Q4_CAIN`: the 0x50 quest id that carries the stone order.
pub const QUEST_A1Q4: u16 = 4;
/// Five stone indices.
pub const STONES: usize = 5;

/// The scroll a window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollKind {
    /// `bks`: the Bark Scroll (the background only).
    Bark,
    /// `bkd`: the deciphered Bark Scroll (the stone order once the server sent it).
    Deciphered,
}

impl ScrollKind {
    /// The classic right-click codes (module note; `trs` is not ported).
    pub fn of_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "bks" => Some(Self::Bark),
            "bkd" => Some(Self::Deciphered),
            _ => None,
        }
    }
}

/// What the window draws.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestScrollView {
    /// The open window's scroll; None: closed.
    pub open: Option<ScrollKind>,
    /// The classic wait flag: a `bkd` window draws the background only until the server's 0x50.
    pub waiting: bool,
    /// The last stone order (the six u16s of a 0x50 quest 4; the first five are used), None before the first.
    pub order: Option<[u16; 6]>,
}

impl QuestScrollView {
    /// The stone order the window shows now: a `bkd` window that does not wait for the server.
    pub fn shown_order(&self) -> Option<&[u16; 6]> {
        (self.open == Some(ScrollKind::Deciphered) && !self.waiting).then_some(self.order.as_ref()).flatten()
    }
}

#[derive(Clone, Debug, Default)]
pub struct QuestScroll {
    pub view: QuestScrollView,
}

impl QuestScroll {
    /// Toggle the window and report whether to send 0x3E for `bkd`.
    pub fn toggle(&mut self, kind: ScrollKind) -> bool {
        self.view.open = if self.view.open.is_some() { None } else { Some(kind) };
        let send = kind == ScrollKind::Deciphered;
        if send {
            self.view.waiting = true;
        }
        send
    }

    pub fn close(&mut self) -> bool {
        self.view.open.take().is_some()
    }

    /// Report whether this message carried the stone order.
    pub fn on_quest_special(&mut self, m: &QuestSpecial) -> bool {
        if m.quest != QUEST_A1Q4 {
            return false;
        }
        let mut values = QuestValues { quest_id: m.quest, payload: [0; 12] };
        values.payload.iter_mut().zip(&m.payload).for_each(|(v, b)| *v = *b);
        let order: [u16; 6] = std::array::from_fn(|i| values.word(i).unwrap_or(0));
        if order[..STONES].iter().any(|&v| usize::from(v) >= STONES) {
            eprintln!("clientwire: 0x50 stone order {order:?} has a value of 5 or more (the classic client halts); those stones are not drawn");
        }
        self.view.order = Some(order);
        self.view.waiting = false;
        true
    }
}

/// The classic right-click rule for item `id` (module notes): Some(kind) when the click opens the scroll window.
pub fn right_click(items: &LiveItems, id: u32) -> Option<ScrollKind> {
    if items.cursor().is_some() {
        return None;
    }
    let item = items.get(id)?;
    if item.place == Place::Cursor || !matches!(items.panel_location(item), Some(Location::Bag { .. })) {
        return None;
    }
    ScrollKind::of_code(item.code.as_ref()?.as_str())
}

impl Wire {
    /// play.rs HOOK in the `UseItem` arm: None keeps the other uses; Some toggles the scroll window and carries the
    /// `bkd` 0x3E (or why it was not built).
    pub fn quest_scroll_use(&mut self, world: &ClientWorld, id: u32) -> Option<Option<Result<ClientMessage, super::commands::Refusal>>> {
        let kind = right_click(&world.items, id)?;
        let send = self.quest_scroll.toggle(kind);
        self.bump();
        Some(send.then(|| self.command(&WireCommand::ReadScroll { item: Some(id) }, world)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_quest_scroll_follows_the_classic_flags() {
        assert_eq!(ScrollKind::of_code("BKD "), Some(ScrollKind::Deciphered));
        assert_eq!(ScrollKind::of_code("bks"), Some(ScrollKind::Bark));
        assert!(ScrollKind::of_code("trs").is_none() && ScrollKind::of_code("tr1").is_none() && ScrollKind::of_code("tsc").is_none());
        let mut s = QuestScroll::default();
        // The Bark Scroll opens without a request and draws no order.
        assert!(!s.toggle(ScrollKind::Bark));
        assert_eq!(s.view.open, Some(ScrollKind::Bark));
        assert!(s.view.shown_order().is_none());
        assert!(!s.toggle(ScrollKind::Bark), "a second right-click closes it");
        assert!(s.view.open.is_none());
        // The deciphered scroll asks the server and waits for its 0x50.
        assert!(s.toggle(ScrollKind::Deciphered));
        assert!(s.view.waiting && s.view.shown_order().is_none());
        // Another quest's 0x50 does not answer it.
        assert!(!s.on_quest_special(&QuestSpecial { quest: 13, payload: vec![0; 12] }));
        assert!(s.view.waiting);
        let payload = [3u16, 1, 4, 0, 2, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert!(s.on_quest_special(&QuestSpecial { quest: QUEST_A1Q4, payload }));
        assert_eq!(s.view.shown_order(), Some(&[3, 1, 4, 0, 2, 0]));
        // Closing and opening again waits for the next 0x50 but keeps the last order.
        assert!(s.close() && !s.close());
        assert!(s.toggle(ScrollKind::Deciphered));
        assert!(s.view.waiting && s.view.shown_order().is_none() && s.view.order.is_some());
        // A short payload reads as zeros.
        assert!(s.on_quest_special(&QuestSpecial { quest: QUEST_A1Q4, payload: vec![2, 0] }));
        assert_eq!(s.view.order, Some([2, 0, 0, 0, 0, 0]));
    }
}
