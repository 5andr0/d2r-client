//! The player trade request dialogs of window states 1 (we asked, waiting) and 2 (the partner asked),
//! drawn from the server's trade state (`crate::wire::player_trade::TradeView`). Their rows queue
//! [`super::Action::Wire`] trade buttons; the state changes only when the server's 0x77 frames say so.
//!
//! - State 2 (0x77 1) shows title 0xFCA, Agree (0xD49, 0x4F 3, state 3) and Decline (0xD48, 0x4F 2, state 7).
//! - State 1 (0x77 0) shows title 0xFCB and Cancel (0xD48, 0x4F 2, state 7).
//! - Only states 3 to 7 show the trade page.
//! - The commands are `player_trade::TradeButton::Agree`, `Decline` and `CancelRequest`, checked by the guard.
//!
//! Port:
//! - The classic generic dialog is drawn as the NPC menu draws its classic dialog: the installed
//!   `npcdialogpanelhd.json` `NpcDialogPanel` (`d2r_ui::npc_dialog_panel::draw_dialog`). The line without a click is
//!   the dialog's title, the others its rows. HYPOTHESIS: D2R draws every classic generic dialog with this panel.
//! - Text: the installed strings with the classic ids (`wire::strings::ClassicStrings`). A dialog whose strings
//!   are not installed is not drawn (logged once).
//! - Place the bottom centre of the dialog at the middle of the output. Vertical placement is tentative.
//! - Esc and Clear Screen decline or cancel the request. The Esc behavior is unconfirmed in D2R.
//! - One choice per shown state: after a click nothing more is queued until the state changes (the server's answer).
//! - The panel plays a hover sound. The click sound is unresolved.

use d2r_ui::draw::Rect;
use d2r_ui::npc_dialog_panel::{self as panel, DialogLayout, DialogRow, DialogState};
use d2r_ui::ui::Ui;

use crate::wire::commands::WireCommand;
use crate::wire::player_trade::{TradeButton, TradeView};
use crate::wire::strings::ClassicStrings;

/// The state 2 prompt, agree and decline lines; the state 1 prompt (classic string ids, module note).
pub(super) const AGREE_PROMPT: u16 = 0xFCA;
pub(super) const AGREE: u16 = 0xD49;
pub(super) const DECLINE: u16 = 0xD48;
pub(super) const WAIT_PROMPT: u16 = 0xFCB;

/// The NPC menu's AUTHORED anchor (module note).
const ANCHOR: [f32; 2] = [0.5, 0.5];

/// The dialog of a window state: the title line and the rows with their buttons.
fn dialog_of(state: u8) -> Option<(u16, &'static [(u16, TradeButton)])> {
    match state {
        1 => Some((WAIT_PROMPT, &[(DECLINE, TradeButton::CancelRequest)])),
        2 => Some((AGREE_PROMPT, &[(AGREE, TradeButton::Agree), (DECLINE, TradeButton::Decline)])),
        _ => None,
    }
}

/// The cancelling choice of a state (Esc, module note).
fn escape_of(state: u8) -> Option<TradeButton> {
    match state {
        1 => Some(TradeButton::CancelRequest),
        2 => Some(TradeButton::Decline),
        _ => None,
    }
}

#[derive(Default)]
pub struct TradeRequestPresenter {
    /// None until the first draw; then the installed layout or None (logged).
    layout: Option<Option<DialogLayout>>,
    hover: DialogState,
    requests: Vec<super::Action>,
    /// The state a choice was queued in (one per shown state).
    chosen: Option<u8>,
    logged: bool,
    blocked: bool,
}

impl TradeRequestPresenter {
    /// Drops cached dialog layout so Large Font Mode toggles reload it cleanly.
    pub fn reload_layout(&mut self, a: &d2r_ui::assets::Assets) {
        self.layout = Some(DialogLayout::load(a).map_err(|e| eprintln!("d2r-client presentation: trade request dialog: {e}")).ok());
    }

    pub fn take_requests(&mut self) -> Vec<super::Action> {
        std::mem::take(&mut self.requests)
    }

    /// A modal (the gold dialog) holds the input: drawn without hover or click.
    pub fn block_input(&mut self, blocked: bool) {
        self.blocked = blocked;
    }

    fn choose(&mut self, state: u8, button: TradeButton) {
        if self.chosen == Some(state) {
            return;
        }
        self.chosen = Some(state);
        self.requests.push(super::Action::Wire(WireCommand::Trade(button)));
    }

    /// Esc / Clear Screen while a request dialog is shown: its decline or cancel (module note).
    pub fn escape(&mut self, trade: Option<&TradeView>) {
        let Some(t) = trade else {
            self.chosen = None;
            return;
        };
        if let Some(b) = escape_of(t.window_state) {
            self.choose(t.window_state, b);
        } else {
            self.chosen = None;
        }
    }

    /// Draws the dialog of states 1 and 2; returns its screen rect (the world click path skips it), or None.
    pub fn draw(&mut self, u: &mut Ui<'_>, trade: Option<&TradeView>) -> Option<Rect> {
        let state = trade.map_or(0, |t| t.window_state);
        let Some((title_id, rows)) = dialog_of(state) else {
            self.chosen = None;
            return None;
        };
        if self.chosen.is_some_and(|c| c != state) {
            self.chosen = None;
        }
        if self.layout.is_none() {
            self.layout = Some(DialogLayout::load(u.assets).map_err(|e| eprintln!("d2r-client presentation: trade request dialog: {e}")).ok());
        }
        let Some(l) = self.layout.as_ref().and_then(Option::as_ref) else { return None };
        let strings = ClassicStrings::installed();
        let title = strings.get(title_id);
        let texts: Option<Vec<&str>> = rows.iter().map(|(id, _)| strings.get(*id)).collect();
        let (Some(title), Some(texts)) = (title, texts) else {
            if !self.logged {
                self.logged = true;
                eprintln!("d2r-client presentation: trade request dialog: classic strings {title_id:#x} / rows not installed; not drawn");
            }
            return None;
        };
        let enabled = self.chosen != Some(state);
        let drawn_rows: Vec<DialogRow<'_>> = texts.iter().map(|t| DialogRow { text: t, enabled }).collect();
        let anchor = [u.w * ANCHOR[0], u.h * ANCHOR[1]];
        let d = panel::draw_dialog(u, l, &mut self.hover, anchor, Some(title), &drawn_rows, !self.blocked)?;
        if u.input.pressed && d.rect.contains(u.input.cursor) {
            u.consumed = true;
            if !self.blocked && let Some(i) = d.hovered {
                self.choose(state, rows[i].1);
            }
        }
        Some(d.rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::Action;

    #[test]
    fn wire_trade_request_dialogs_follow_the_classic_dialogs() {
        assert_eq!(dialog_of(1).map(|(t, r)| (t, r.len())), Some((WAIT_PROMPT, 1)));
        assert_eq!(dialog_of(2).map(|(t, r)| (t, r.iter().map(|x| x.1).collect::<Vec<_>>())), Some((AGREE_PROMPT, vec![TradeButton::Agree, TradeButton::Decline])));
        assert!(dialog_of(0).is_none() && dialog_of(3).is_none() && dialog_of(7).is_none());
        let mut p = TradeRequestPresenter::default();
        let view = |window_state| TradeView { window_state, ..Default::default() };
        p.escape(Some(&view(3)));
        assert!(p.take_requests().is_empty(), "no request dialog in state 3");
        p.escape(Some(&view(2)));
        p.escape(Some(&view(2)));
        assert_eq!(p.take_requests(), vec![Action::Wire(WireCommand::Trade(TradeButton::Decline))], "one choice per state");
        p.escape(Some(&view(1)));
        assert_eq!(p.take_requests(), vec![Action::Wire(WireCommand::Trade(TradeButton::CancelRequest))]);
    }

    /// Needs the installed game files; skipped without them.
    #[test]
    fn wire_trade_request_dialog_draws_the_installed_panel() {
        use d2r_ui::assets::GameReader;
        use d2r_ui::options::store::{MemBackend, Store};
        // The classic strings come from the installed tables (`D2R_GAME_FILES`), not from the D2R install the reader finds.
        d2r_assets::gamefiles::require();
        let reader = GameReader::new().expect("the installed game files");
        let strings = ClassicStrings::installed();
        let report = ClassicStrings::installed_report();
        eprintln!("wire_trade_request: installed strings {report:?}");
        assert!(ClassicStrings::installed_read(crate::wire::strings::STRING_FILES[0]), "the active game files did not give ui.json");
        for id in [AGREE_PROMPT, AGREE, DECLINE, WAIT_PROMPT] {
            eprintln!("wire_trade_request: string {id:#x} = {:?}", strings.get(id));
            assert!(strings.get(id).is_some_and(|s| !s.is_empty()), "{id:#x} not in the installed strings {report:?}");
        }
        let settings = std::sync::Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
        let mut overlay = super::super::window::configured_overlay(Box::new(reader), settings).expect("overlay");
        let (w, h) = (1920u32, 1080u32);
        let mut p = TradeRequestPresenter::default();
        let asked = TradeView { window_state: 2, ..Default::default() };
        let mut rect = None;
        let out = overlay.custom(&d2r_ui::ui::Input::default(), w, h, |u| rect = p.draw(u, Some(&asked)));
        let r = rect.expect("drawn in state 2");
        if let Ok(dir) = std::env::var("WIRE_DUMP_DIR") {
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            d2r_ui::draw::raster(&out.list, overlay.glyphs(), &mut rgba, w, h);
            let path = std::path::Path::new(&dir).join("trade_request_1920x1080.rgba");
            std::fs::write(&path, &rgba).expect("dump");
            eprintln!("wire_trade_request: wrote {}", path.display());
        }
        // The rows sit under the title: title, Agree, Decline in three equal bands inside the padding. Click the
        // last band (Decline) and then the middle band (Agree: refused, one choice per state).
        let band = |i: f32| [r.x + r.w * 0.5, r.y + r.h * (0.5 + i) / 3.];
        let click = |overlay: &mut d2r_ui::overlay::Overlay, p: &mut TradeRequestPresenter, at: [f32; 2]| {
            for (pressed, released) in [(true, false), (false, true)] {
                let input = d2r_ui::ui::Input { cursor: at, down: pressed, pressed, released, ..Default::default() };
                let _ = overlay.custom(&input, w, h, |u| {
                    p.draw(u, Some(&asked));
                });
            }
        };
        click(&mut overlay, &mut p, band(2.));
        click(&mut overlay, &mut p, band(1.));
        assert_eq!(p.take_requests(), vec![Action::Wire(WireCommand::Trade(TradeButton::Decline))]);
        // State 1: the cancel row; a new state allows a new choice.
        let waiting = TradeView { window_state: 1, ..Default::default() };
        let mut rect = None;
        let _ = overlay.custom(&d2r_ui::ui::Input::default(), w, h, |u| rect = p.draw(u, Some(&waiting)));
        let r = rect.expect("drawn in state 1");
        let at = [r.x + r.w * 0.5, r.y + r.h * 0.75];
        for (pressed, released) in [(true, false), (false, true)] {
            let input = d2r_ui::ui::Input { cursor: at, down: pressed, pressed, released, ..Default::default() };
            let _ = overlay.custom(&input, w, h, |u| {
                p.draw(u, Some(&waiting));
            });
        }
        assert_eq!(p.take_requests(), vec![Action::Wire(WireCommand::Trade(TradeButton::CancelRequest))]);
        // Outside states 1 and 2 nothing is drawn.
        let mut shown = None;
        let out = overlay.custom(&d2r_ui::ui::Input::default(), w, h, |u| shown = p.draw(u, Some(&TradeView { window_state: 3, ..Default::default() })));
        assert!(shown.is_none() && out.list.quads.is_empty());
    }
}
