//! The player to player trade window state (0x77 trade request, 0x78 trade partner, 0x79 trade
//! values, 0x92 unsocket on the partner's unit).
//!
//! Trade window state transitions
//!
//! | 0x77 action | effect |
//! |---|---|
//! | 0x00 | state 0: open the trade window, state 1 (waiting for the partner); in an open window: close (below) |
//! | 0x01 | state 0 opens the agree dialog (2). Cursor item or open chat declines (0x4F 2, stays 0). Other dialog handling is uncertain. A blocking panel or open trade closes the request (0x4F 2, state 7). |
//! | 0x02 | the partner declined: close the window, state 0 |
//! | 0x05 | without a window (state 0) nothing; state 3 -> 5, 4 -> 6 (accept sounds), 5 / 6 / 7 stay, 1 / 2: close |
//! | 0x06 | without a window nothing; the original sends its trade gold again (C2S 0x4F 8); state 7 / 4 / 5 / 6 / 1 -> 3, state 1 also clears the accepted flags, 2: close |
//! | 0x09 | no room in the local inventory: player sound 0x17 (the can't-carry voice) on the local player, in any state |
//! | 0x0A | no room in the partner's inventory: sound 0x17 on the 0x78 partner unit if the client knows it, in any state |
//! | 0x0C | close the window (cancelled), state 0 |
//! | 0x0D | close the window (trade done), state 0 |
//! | 0x0E / 0x0F | item description pending set / cleared |
//! | 0x10 / 0x11 / 0x15 | the stash and the cube: their owner is play.rs (`stash_view`, `cube_view`, older `Ui` decoder); nothing here |
//! | others | ignored |
//!
//! In state 0, blocking panels prevent action 0x00 from opening a window. [`TradeUiFacts`]
//! reports the NPC menu, shop, anvil, stash, cube and guild panels. Assume state 0 means closed.
//! Opening clears trade gold and acceptance. Close sends 0x4F 2 and waits in state 7 for 0x77 0x0C.
//!
//! Bind 0x78 (16-byte name clamped to 15 and player GUID) to one roster member per trade after
//! 0x77 06 opens the grid. Retire the label if that player leaves or is replaced.
//! 0x79 with nonzero `own_gold` confirms local trade gold, otherwise partner gold. A reset can
//! send zeros before 0x77 06. A confirmed own-gold zero in an open trade page also clears the offer that 0x77 06
//! resends when no partner label is bound. Carried gold and delivered items have separate updates.
//!
//! Actions 0x05 and 0x06 clear both highlights. Then 0x05 marks the partner in states 3 and 5,
//! or both in state 4. Local acceptance stays green in state 7 after Accept until withdrawn
//! or reset. Closing alone leaves it clear.
//!
//! 0x92 names the unit whose inventory `Effect::ClearInventory` clears before replacement.
//! Session replies are queued for `take_replies`; the 0x09 / 0x0A voice cues for `take_no_room_cues` (play.rs plays
//! them). The accept and status sounds of 0x05 / 0x06 remain unresolved here.
//!
//! Server sequences (1.14d server behaviour, public D2MOO reconstruction `PlrTrade.cpp`, described, not ported):
//! - An item added or removed after an accept: 0x79 (0, own) and (0, partner) zeros, then 0x77 06 to both; a removal
//!   also sends 0x77 0x0E (and 0x0F when the lock ends).
//! - No room on execute: 0x77 09 to the side without room, 0x0A to the other, then the reset: 0x92 for both units to
//!   every player, the restored items as new units, 0x79 zeros and 0x77 06.
//! - Cancel and a departing partner: 0x92 for both units, the restored items, then 0x77 0x0C.
//!
//! The CPU edge tests (`player_trade_edges.rs`) drive these sequences through `Wire` and `LiveItems`.
//!
//! `D2R_TRADE_TRACE=1` logs every received 0x77 / 0x78 / 0x79 / 0x92 with its values and the window state after it
//! (`trade trace:` lines on stderr), so a live run shows the server's order and payloads; off by default.

use d2_gs::d2gs::WorldEvent;
use d2_gs::d2gs_messages::{text, ServerMessage};
use d2_gs::monsters::MonsterPacket;
use d2_gs::party_roster::RosterPacket;

use super::Facts;

/// A C2S 0x4F reply the original sends from a 0x77 receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TradeReply {
    pub action: u16,
    pub gold: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TradeView {
    /// Trade window state, zero when closed.
    pub window_state: u8,
    pub partner_name: Option<String>,
    pub partner_unit: Option<u32>,
    /// The server-confirmed offer from this client (0x79 with `own_gold` != 0).
    pub gold_amount: Option<u32>,
    /// Partner gold from 0x79 with `own_gold` zero, displayed beside string 0x8A7.
    pub partner_gold: Option<u32>,
    /// Local and partner acceptance highlights.
    pub local_accepted: bool,
    pub partner_accepted: bool,
    /// The last 0x77 action, and how the last trade window closed (0x0C cancelled, 0x0D done, 0x02 declined).
    pub last_action: Option<u8>,
    pub closed: Option<u8>,
    /// 0x09 / 0x0A: no room (local, partner).
    pub no_room: Option<bool>,
    pub item_desc_pending: bool,
    /// 0x92 unsocketed the items of this unit.
    pub unsocketed: Option<(u8, u32)>,
}

/// 0x77 09 / 0x0A: the original plays player sound 0x17 (unit event 23, the class can't-carry voice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRoomCue {
    /// 0x09: on the local player.
    Local,
    /// 0x0A: on the trade partner's unit (the GUID from 0x78), played only while that unit is known.
    Partner(u32),
}

/// The window's state the original's 0x77 receiver checks when a trade window opens (module note: Opening a window).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TradeUiFacts {
    /// Server cursor item or inventory panel carry. Treating local carry as equivalent is tentative.
    pub cursor_item: bool,
    /// The chat input is open.
    pub chat_open: bool,
    /// An NPC menu, shop, stash or cube panel blocks the trade window.
    pub refuse_window: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PartnerReceipt {
    #[default]
    Idle,
    Opening,
    AwaitingName,
    Received,
}

#[derive(Default)]
pub struct PlayerTrade {
    view: TradeView,
    partner_receipt: PartnerReceipt,
    /// The local offer carried by 0x4F 4/8, including an edit the server has yet to confirm.
    offer_to_send: u32,
    replies: Vec<TradeReply>,
    no_room_cues: Vec<NoRoomCue>,
    /// The partner GUID of the last 0x78 (the original's `gnTradeGoldUpdateBuffer`) for the 0x0A cue.
    last_0x78_unit: Option<u32>,
    /// The window's facts for the receiver (`WireCommand::TradeUiFacts`, sent by the window when they change).
    pub ui: TradeUiFacts,
}

impl PlayerTrade {
    /// Consume typed identity changes in the same session order as the trade receipts.
    pub(super) fn observe_world(&mut self, event: &WorldEvent) -> bool {
        let player = match event {
            WorldEvent::ActLoaded { .. } | WorldEvent::UnloadComplete => {
                self.partner_receipt = PartnerReceipt::Idle;
                self.last_0x78_unit = None;
                return clear_partner(&mut self.view, &mut self.offer_to_send);
            }
            WorldEvent::PlayerAssigned { id, .. } => *id,
            WorldEvent::Monster(MonsterPacket::Removed { unit }) if unit.unit_type == 0 => unit.id.0,
            WorldEvent::Roster(RosterPacket::Join(join)) => join.player,
            WorldEvent::Roster(RosterPacket::Left { player }) => *player,
            _ => return false,
        };
        // A replacement can reuse this GUID. A duplicate 0x78 or a grid reset cannot bind it
        // again inside this trade.
        self.view.partner_unit == Some(player) && clear_partner(&mut self.view, &mut self.offer_to_send)
    }

    pub fn on_message(&mut self, message: &ServerMessage, facts: &Facts<'_>) -> bool {
        let changed = self.on_message_inner(message, facts);
        if trace_on() {
            if let Some(line) = trace_line(message, &self.view) {
                eprintln!("{line}");
            }
        }
        changed
    }

    fn on_message_inner(&mut self, message: &ServerMessage, facts: &Facts<'_>) -> bool {
        if let ServerMessage::TradeAction(m) = message {
            if matches!(m.action, 0x10 | 0x11 | 0x15) {
                return false;
            }
        }
        let before = self.view.clone();
        let Self { view: v, partner_receipt, offer_to_send, replies, no_room_cues, last_0x78_unit, ui } = self;
        if let ServerMessage::TradeAccepted(m) = message {
            // The original keeps every 0x78 GUID for its 0x0A sound, whatever the label binding decides.
            *last_0x78_unit = Some(m.player_id);
        }
        match message {
            ServerMessage::TradeAction(m) => {
                v.last_action = Some(m.action);
                match m.action {
                    // A blocking panel keeps the trade closed.
                    0x00 if v.window_state == 0 && ui.refuse_window => {}
                    0x00 if v.window_state == 0 => {
                        open_window(v, partner_receipt, offer_to_send);
                        // The original clears the item description lock when the window opens.
                        v.item_desc_pending = false;
                        v.window_state = 1;
                    }
                    0x00 => close_trade(v, partner_receipt, offer_to_send, replies),
                    0x01 if v.window_state == 0 => {
                        if ui.cursor_item || ui.chat_open {
                            replies.push(TradeReply { action: 2, gold: 0 });
                        } else if ui.refuse_window {
                            // A blocking panel after the agree dialog closes the request.
                            close_trade(v, partner_receipt, offer_to_send, replies);
                        } else {
                            open_window(v, partner_receipt, offer_to_send);
                            v.window_state = 2;
                        }
                    }
                    0x01 => close_trade(v, partner_receipt, offer_to_send, replies),
                    0x02 | 0x0C | 0x0D => {
                        close(v, offer_to_send, m.action);
                        *partner_receipt = PartnerReceipt::Idle;
                    }
                    // Without the trade window up (state 0) the original returns; states 1 and 2 close the trade.
                    0x05 if v.window_state == 0 => {}
                    0x05 => {
                        (v.local_accepted, v.partner_accepted) = (false, false);
                        match v.window_state {
                            3 | 5 => {
                                v.window_state = 5;
                                v.partner_accepted = true;
                            }
                            4 => {
                                v.window_state = 6;
                                (v.local_accepted, v.partner_accepted) = (true, true);
                            }
                            6 | 7 => {}
                            _ => close_trade(v, partner_receipt, offer_to_send, replies),
                        }
                    }
                    0x06 if v.window_state == 0 => {}
                    0x06 => {
                        replies.push(TradeReply { action: 8, gold: *offer_to_send });
                        (v.local_accepted, v.partner_accepted) = (false, false);
                        match v.window_state {
                            1 | 3..=7 => v.window_state = 3,
                            _ => close_trade(v, partner_receipt, offer_to_send, replies),
                        }
                        if v.window_state == 3 && *partner_receipt == PartnerReceipt::Opening {
                            *partner_receipt = PartnerReceipt::AwaitingName;
                        }
                    }
                    0x09 => {
                        v.no_room = Some(true);
                        no_room_cues.push(NoRoomCue::Local);
                    }
                    0x0A => {
                        v.no_room = Some(false);
                        // The original looks the 0x78 GUID up among the known units; play.rs checks presence.
                        if let Some(unit) = last_0x78_unit.filter(|&u| facts.world.player_id != Some(u)) {
                            no_room_cues.push(NoRoomCue::Partner(unit));
                        }
                    }
                    0x0E => v.item_desc_pending = true,
                    0x0F => v.item_desc_pending = false,
                    // 0x10 / 0x11 / 0x15 (play.rs) and unknown actions: the receiver returns.
                    _ => {}
                }
            }
            ServerMessage::TradeAccepted(m) if *partner_receipt == PartnerReceipt::AwaitingName => {
                *partner_receipt = PartnerReceipt::Received;
                let name = text(&m.name[..m.name.len().min(15)]);
                if !name.is_empty()
                    && facts.world.player_id.is_some_and(|local| local != m.player_id)
                    && facts.world.party.member(m.player_id).is_some_and(|member| member.name == name)
                {
                    v.partner_name = Some(name);
                    v.partner_unit = Some(m.player_id);
                }
            }
            ServerMessage::TradeGold(m) if v.partner_unit.is_some() && (3..=7).contains(&v.window_state) => {
                if m.own_gold != 0 {
                    *offer_to_send = m.gold;
                    v.gold_amount = Some(m.gold);
                } else {
                    v.partner_gold = Some(m.gold);
                }
            }
            // Without a bound label the shown values stay unset, but the server's reset of our offer still holds:
            // 0x77 06 must not offer the old gold again.
            ServerMessage::TradeGold(m) if m.own_gold != 0 && m.gold == 0 && (3..=7).contains(&v.window_state) => {
                *offer_to_send = 0;
            }
            ServerMessage::TradeUnit(m) => v.unsocketed = Some((m.unit_type, m.unit_id)),
            _ => {}
        }
        self.view != before
    }

    /// The trade window, while one is open or the last one's outcome is shown.
    pub fn view(&self) -> Option<TradeView> {
        (self.view != TradeView::default()).then(|| self.view.clone())
    }

    /// True while the trade panel is shown (states 3 to 7), including between local `Agree` and
    /// the server's `0x77 0x06` / `0x78` confirmation.
    pub fn page_shown(&self) -> bool {
        (3..=7).contains(&self.view.window_state)
    }

    /// True once the server has confirmed the trade window open (`0x77 0x06` followed by `0x78`)
    /// and the trade page is still active (states 3 to 7, not locally closing).
    pub fn grid_open(&self) -> bool {
        self.page_shown() && self.partner_receipt == PartnerReceipt::Received
    }

    /// The C2S 0x4F replies the receivers asked for (sent by the session loop).
    pub fn take_replies(&mut self) -> Vec<TradeReply> {
        std::mem::take(&mut self.replies)
    }

    /// The 0x09 / 0x0A can't-carry voice cues received since the last call (played by the session loop).
    pub fn take_no_room_cues(&mut self) -> Vec<NoRoomCue> {
        std::mem::take(&mut self.no_room_cues)
    }
}

/// Trade button actions and their outgoing messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TradeButton {
    /// Agree in state 2, send 0x4F 3 and enter state 3.
    Agree,
    /// The agree dialog's no: state 2 -> 7, 0x4F 2.
    Decline,
    /// The waiting dialog's cancel (state 1): state 7, 0x4F 2.
    CancelRequest,
    /// Close in states 3..=7, send 0x4F 2 and enter state 7.
    Close,
    /// Accept in state 3 or 5, send 0x4F 4 with trade gold and enter state 7.
    Accept,
    /// Withdraw acceptance in states 4, 6 or 7, send 0x4F 7 and return to state 3.
    Unaccept,
    /// In state 3 clamp gold to the carried amount and send 0x4F 8.
    /// In states 4..=6 send 0x4F 7 and return to state 3.
    Gold(u32),
}

/// Why a trade button sends nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TradeRefusal {
    /// The button does not exist in this window state.
    WindowState(u8),
    /// The server has not confirmed carried gold yet.
    GoldUnknown,
    /// Anti-scam lockout (`0x77 0x0E`..`0x0F`) blocks accepting until it expires.
    AcceptLocked,
}

impl PlayerTrade {
    /// One trade window button against the window state; the 0x4F reply to send. `carried_gold` is the confirmed
    /// Local player’s carried gold (stat 14).
    pub fn button(&mut self, button: TradeButton, carried_gold: Option<u32>) -> Result<TradeReply, TradeRefusal> {
        let v = &mut self.view;
        let state = v.window_state;
        let refuse = Err(TradeRefusal::WindowState(state));
        let reply = |action: u16, gold: u32| Ok(TradeReply { action, gold });
        let result = match button {
            TradeButton::Agree if state == 2 => {
                v.window_state = 3;
                reply(3, 0)
            }
            TradeButton::Decline if state == 2 => {
                v.window_state = 7;
                reply(2, 0)
            }
            TradeButton::CancelRequest if state == 1 => {
                v.window_state = 7;
                reply(2, 0)
            }
            TradeButton::Close if (3..=7).contains(&state) => {
                v.window_state = 7;
                reply(2, 0)
            }
            TradeButton::Accept if matches!(state, 3 | 5) && v.item_desc_pending => Err(TradeRefusal::AcceptLocked),
            TradeButton::Accept if matches!(state, 3 | 5) => {
                v.window_state = 7;
                v.local_accepted = true;
                reply(4, self.offer_to_send)
            }
            TradeButton::Unaccept if matches!(state, 4 | 6 | 7) => {
                v.window_state = 3;
                v.local_accepted = false;
                reply(7, 0)
            }
            TradeButton::Gold(_) if (4..=6).contains(&state) || (state == 7 && v.local_accepted) => {
                v.window_state = 3;
                v.local_accepted = false;
                v.partner_accepted = false;
                reply(7, 0)
            }
            TradeButton::Gold(amount) if state == 3 => {
                let carried = carried_gold.ok_or(TradeRefusal::GoldUnknown)?;
                let gold = amount.min(carried);
                self.offer_to_send = gold;
                reply(8, gold)
            }
            _ => refuse,
        };
        if matches!(result, Ok(TradeReply { action: 2, .. })) {
            self.partner_receipt = PartnerReceipt::Idle;
            clear_partner(v, &mut self.offer_to_send);
        }
        result
    }
}

/// `D2R_TRADE_TRACE=1` (module note), read once.
fn trace_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("D2R_TRADE_TRACE").as_deref() == Some(std::ffi::OsStr::new("1")))
}

/// The trace line of a received trade message and the view after it (module note); None for other messages.
pub fn trace_line(message: &ServerMessage, after: &TradeView) -> Option<String> {
    let what = match message {
        ServerMessage::TradeAction(m) => format!("0x77 action 0x{:02x}", m.action),
        ServerMessage::TradeAccepted(m) => format!("0x78 name {:?} unit {}", text(&m.name[..m.name.len().min(15)]), m.player_id),
        ServerMessage::TradeGold(m) => format!("0x79 own {} gold {}", m.own_gold, m.gold),
        ServerMessage::TradeUnit(m) => format!("0x92 unit type {} id {}", m.unit_type, m.unit_id),
        _ => return None,
    };
    Some(format!(
        "trade trace: {what} -> state {} accepted local {} partner {} gold {:?}/{:?} no_room {:?} desc_pending {}",
        after.window_state, after.local_accepted, after.partner_accepted, after.gold_amount, after.partner_gold, after.no_room, after.item_desc_pending
    ))
}

fn clear_partner(v: &mut TradeView, offer_to_send: &mut u32) -> bool {
    *offer_to_send = 0;
    v.gold_amount = None;
    v.partner_gold = None;
    v.partner_name = None;
    v.partner_unit.take().is_some()
}

/// A new window starts without trade gold or acceptance flags.
fn open_window(v: &mut TradeView, partner_receipt: &mut PartnerReceipt, offer_to_send: &mut u32) {
    clear_partner(v, offer_to_send);
    *partner_receipt = PartnerReceipt::Opening;
    v.closed = None;
    v.no_room = None;
    (v.local_accepted, v.partner_accepted) = (false, false);
}

/// Send 0x4F 2 and enter state 7.
fn close_trade(v: &mut TradeView, partner_receipt: &mut PartnerReceipt, offer_to_send: &mut u32, replies: &mut Vec<TradeReply>) {
    *partner_receipt = PartnerReceipt::Idle;
    clear_partner(v, offer_to_send);
    replies.push(TradeReply { action: 2, gold: 0 });
    v.window_state = 7;
}

fn close(v: &mut TradeView, offer_to_send: &mut u32, how: u8) {
    clear_partner(v, offer_to_send);
    v.window_state = 0;
    (v.local_accepted, v.partner_accepted) = (false, false);
    v.closed = Some(how);
    v.item_desc_pending = false;
}

#[cfg(test)]
#[path = "player_trade_edges.rs"]
mod edges;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trace_names_each_trade_message_and_the_state_after_it() {
        let world = crate::world::ClientWorld::new("TestTradeUserA");
        let mut trade = PlayerTrade::default();
        let mut line = |frame: &[u8]| {
            let message = ServerMessage::decode(frame).unwrap();
            trade.on_message(&message, &Facts { world: &world, now_ms: 0 });
            trace_line(&message, &trade.view)
        };
        assert!(line(&[0x77, 0x00]).unwrap().starts_with("trade trace: 0x77 action 0x00 -> state 1 "));
        assert!(line(&[0x77, 0x09]).unwrap().contains("action 0x09 -> state 1 accepted local false partner false gold None/None no_room Some(true)"));
        assert!(line(&[0x79, 0x01, 0, 0, 0, 0]).unwrap().starts_with("trade trace: 0x79 own 1 gold 0 -> "));
        assert!(line(&ServerMessage::TradeUnit(d2_gs::d2gs_messages::s2c::TradeUnit { unit_type: 0, unit_id: 2 }).encode()).unwrap().starts_with("trade trace: 0x92 unit type 0 id 2 -> "));
        assert!(line(b"\x78TestTradeUserB\0\0\x02\0\0\0").unwrap().starts_with("trade trace: 0x78 name \"TestTradeUserB\" unit 2 -> "));
        assert_eq!(trace_line(&ServerMessage::decode(&[0x77, 0x00]).unwrap(), &TradeView::default()).map(|l| l.contains("state 0")), Some(true));
    }

    #[test]
    fn wire_s2c78_scopes_the_named_player_to_the_current_trade() {
        use d2_gs::d2gs::decode_world_typed;

        const PARTNER: &[u8] = b"\x78TestTradeUserB\0\0\x02\0\0\0";
        const JOIN: &[u8] = b"\x5b\x24\0\x02\0\0\0\x03TestTradeUserB\0\0\x01\0\xff\xff\0\0\0\0\0\0\0\0";
        const REASSIGNED: &[u8] = b"\x59\x02\0\0\0\x03TestTradeUserB\0\0\x01\0\x02\0";
        let mut world = crate::world::ClientWorld::new("TestTradeUserA");
        world.player_id = Some(1);
        let mut trade = PlayerTrade::default();
        let receive = |trade: &mut PlayerTrade, world: &crate::world::ClientWorld, frame: &[u8]| {
            trade.on_message(&ServerMessage::decode(frame).unwrap(), &Facts { world, now_ms: 0 });
        };
        let observe = |trade: &mut PlayerTrade, world: &mut crate::world::ClientWorld, frame: &[u8]| {
            let (event, used) = decode_world_typed(frame).unwrap().unwrap();
            assert_eq!(used, frame.len());
            world.apply(&event);
            trade.observe_world(&event)
        };
        let label = |trade: &PlayerTrade, partner: Option<u32>| {
            assert_eq!((trade.view.partner_unit, trade.view.partner_name.as_deref()),
                       (partner, partner.map(|_| "TestTradeUserB")));
        };
        let open = |trade: &mut PlayerTrade, world: &crate::world::ClientWorld| {
            receive(trade, world, &[0x77, 0x00]);
            receive(trade, world, &[0x77, 0x06]);
        };

        observe(&mut trade, &mut world, JOIN);
        receive(&mut trade, &world, PARTNER);
        receive(&mut trade, &world, &[0x77, 0x00]);
        receive(&mut trade, &world, PARTNER);
        label(&trade, None);
        receive(&mut trade, &world, &[0x77, 0x06]);
        receive(&mut trade, &world, PARTNER);
        label(&trade, Some(2));
        receive(&mut trade, &world, &[0x79, 0, 86, 0, 0, 0]);
        assert_eq!(trade.view.partner_gold, Some(86));
        assert!(!observe(&mut trade, &mut world, &[0x0A, 1, 2, 0, 0, 0]));
        trade.button(TradeButton::Accept, Some(500)).unwrap();
        label(&trade, Some(2));
        assert!(observe(&mut trade, &mut world, REASSIGNED), "same-name GUID reuse retires the receipt");
        receive(&mut trade, &world, &[0x77, 0x06]);
        receive(&mut trade, &world, PARTNER);
        label(&trade, None);
        assert_eq!(trade.view.partner_gold, None);
        receive(&mut trade, &world, &[0x77, 0x0D]);
        receive(&mut trade, &world, PARTNER);
        label(&trade, None);

        receive(&mut trade, &world, &[0x77, 0x01]);
        trade.button(TradeButton::Agree, None).unwrap();
        receive(&mut trade, &world, PARTNER);
        label(&trade, None);
        receive(&mut trade, &world, &[0x77, 0x06]);
        receive(&mut trade, &world, PARTNER);
        label(&trade, Some(2));
        assert_eq!(trade.button(TradeButton::Close, None), Ok(TradeReply { action: 2, gold: 0 }));
        receive(&mut trade, &world, &[0x77, 0x06]);
        receive(&mut trade, &world, PARTNER);
        label(&trade, None);
        receive(&mut trade, &world, &[0x77, 0x0C]);

        open(&mut trade, &world);
        let mut mismatched = PARTNER.to_vec();
        mismatched[1] = b'X';
        receive(&mut trade, &world, &mismatched);
        receive(&mut trade, &world, PARTNER);
        label(&trade, None);
        receive(&mut trade, &world, &[0x77, 0x02]);

        for retirement in [&[0x0A, 0, 2, 0, 0, 0][..], &[0x5C, 2, 0, 0, 0], &[0x05]] {
            observe(&mut trade, &mut world, JOIN);
            open(&mut trade, &world);
            receive(&mut trade, &world, PARTNER);
            label(&trade, Some(2));
            assert!(observe(&mut trade, &mut world, retirement));
            receive(&mut trade, &world, PARTNER);
            label(&trade, None);
            receive(&mut trade, &world, &[0x77, 0x0C]);
        }
    }


    #[test]
    fn wire_s2c79_gold_follows_the_named_trade_through_reset_and_close() {
        const OWN_5000: &[u8] = b"\x79\x01\x88\x13\0\0";
        const PEER_5000: &[u8] = b"\x79\0\x88\x13\0\0";
        const JOIN: &[u8] = b"\x5b\x24\0\x02\0\0\0\x03TestTradeUserB\0\0\x01\0\xff\xff\0\0\0\0\0\0\0\0";
        const PARTNER: &[u8] = b"\x78TestTradeUserB\0\0\x02\0\0\0";
        let mut world = crate::world::ClientWorld::new("TestTradeUserA");
        world.player_id = Some(1);
        let joined = d2_gs::d2gs::decode_world_typed(JOIN).unwrap().unwrap().0;
        world.apply(&joined);
        let facts = Facts { world: &world, now_ms: 0 };
        let mut trade = PlayerTrade::default();
        let receive = |trade: &mut PlayerTrade, frame: &[u8]| {
            trade.on_message(&ServerMessage::decode(frame).unwrap(), &facts);
        };
        let gold = |trade: &PlayerTrade| (trade.view.gold_amount, trade.view.partner_gold);
        let open = |trade: &mut PlayerTrade| {
            receive(trade, &[0x77, 0x00]);
            receive(trade, &[0x77, 0x06]);
        };

        receive(&mut trade, OWN_5000);
        open(&mut trade);
        receive(&mut trade, PEER_5000);
        assert_eq!(gold(&trade), (None, None), "no current accepted partner");
        assert_eq!(trade.take_replies(), [TradeReply { action: 8, gold: 0 }]);
        receive(&mut trade, PARTNER);
        assert_eq!(trade.button(TradeButton::Gold(5000), Some(9000)), Ok(TradeReply { action: 8, gold: 5000 }));
        assert_eq!(gold(&trade), (None, None), "the local request does not update the label");
        receive(&mut trade, OWN_5000);
        assert_eq!(gold(&trade), (Some(5000), None));
        receive(&mut trade, PEER_5000);
        assert_eq!(gold(&trade), (Some(5000), Some(5000)));
        assert_eq!(trade.button(TradeButton::Accept, Some(9000)), Ok(TradeReply { action: 4, gold: 5000 }));
        assert_eq!(trade.view.window_state, 7);

        // Both 0x79 zeroes arrive before 0x77/06 on reset.
        receive(&mut trade, &[0x77, 0x09]);
        receive(&mut trade, &[0x79, 0, 0, 0, 0, 0]);
        receive(&mut trade, &[0x79, 1, 0, 0, 0, 0]);
        assert_eq!(gold(&trade), (Some(0), Some(0)));
        receive(&mut trade, &[0x77, 0x06]);
        assert_eq!(trade.take_replies(), [TradeReply { action: 8, gold: 0 }]);
        assert_eq!((trade.view.window_state, trade.view.partner_unit), (3, Some(2)));
        receive(&mut trade, PEER_5000);
        assert_eq!(gold(&trade), (Some(0), Some(5000)));

        assert_eq!(trade.button(TradeButton::Close, None), Ok(TradeReply { action: 2, gold: 0 }));
        receive(&mut trade, OWN_5000);
        receive(&mut trade, &[0x77, 0x06]);
        receive(&mut trade, PEER_5000);
        assert_eq!(gold(&trade), (None, None), "pending local close and crossing grid reset");
        assert_eq!(trade.take_replies(), [TradeReply { action: 8, gold: 0 }]);
        receive(&mut trade, &[0x77, 0x0C]);
        receive(&mut trade, OWN_5000);
        assert_eq!(gold(&trade), (None, None));

        open(&mut trade);
        receive(&mut trade, PARTNER);
        receive(&mut trade, OWN_5000);
        let reassigned = d2_gs::d2gs::decode_world_typed(
            b"\x59\x02\0\0\0\x03TestTradeUserB\0\0\x01\0\x02\0",
        ).unwrap().unwrap().0;
        assert!(trade.observe_world(&reassigned));
        receive(&mut trade, PARTNER);
        receive(&mut trade, PEER_5000);
        assert_eq!(gold(&trade), (None, None));
        receive(&mut trade, &[0x77, 0x0D]);
        open(&mut trade);
        receive(&mut trade, PARTNER);
        receive(&mut trade, PEER_5000);
        assert_eq!(gold(&trade), (None, Some(5000)), "the next trade admits fresh gold");
    }


    /// The own accept box (module note): set by Accept and kept in state 7, cleared by Unaccept, by 0x77 0x05 and
    /// by a close; a Close in state 3 leaves it clear.
    #[test]
    fn wire_trade_local_accept_follows_the_pending_flag() {
        let mut t = PlayerTrade::default();
        t.view.window_state = 3;
        assert_eq!(t.button(TradeButton::Accept, Some(0)), Ok(TradeReply { action: 4, gold: 0 }));
        assert_eq!((t.view.window_state, t.view.local_accepted), (7, true));
        assert_eq!(t.button(TradeButton::Unaccept, Some(0)), Ok(TradeReply { action: 7, gold: 0 }));
        assert_eq!((t.view.window_state, t.view.local_accepted), (3, false));
        t.button(TradeButton::Accept, Some(0)).unwrap();
        let world = crate::world::ClientWorld::new("Sage");
        let facts = Facts { world: &world, now_ms: 0 };
        // 0x77 0x05 clears the flags without leaving state 7.
        let five = ServerMessage::decode(&[0x77, 0x05]).unwrap();
        t.on_message(&five, &facts);
        assert_eq!((t.view.window_state, t.view.local_accepted), (7, false));
        t.view.window_state = 3;
        t.button(TradeButton::Close, Some(0)).unwrap();
        assert_eq!((t.view.window_state, t.view.local_accepted), (7, false));
    }

    /// The receiver's window facts (module note: Opening a window): our request with a refusing panel keeps state 0;
    /// the partner's request is declined with an item on the cursor or the chat input open, and closed
    /// with a blocking panel.
    #[test]
    fn wire_trade_requests_follow_the_window_facts() {
        let world = crate::world::ClientWorld::new("Sage");
        let facts = Facts { world: &world, now_ms: 0 };
        let ours = ServerMessage::decode(&[0x77, 0x00]).unwrap();
        let theirs = ServerMessage::decode(&[0x77, 0x01]).unwrap();
        let run = |ui: TradeUiFacts, m: &ServerMessage| {
            let mut t = PlayerTrade { ui, ..PlayerTrade::default() };
            t.on_message(m, &facts);
            (t.view.window_state, t.take_replies())
        };
        let refuse = TradeUiFacts { refuse_window: true, ..TradeUiFacts::default() };
        assert_eq!(run(TradeUiFacts::default(), &ours), (1, vec![]));
        assert_eq!(run(refuse, &ours), (0, vec![]), "SetUIFlag refused: the receiver breaks");
        assert_eq!(run(TradeUiFacts::default(), &theirs), (2, vec![]));
        let decline = vec![TradeReply { action: 2, gold: 0 }];
        assert_eq!(run(TradeUiFacts { cursor_item: true, ..TradeUiFacts::default() }, &theirs), (0, decline.clone()));
        assert_eq!(run(TradeUiFacts { chat_open: true, ..TradeUiFacts::default() }, &theirs), (0, decline.clone()));
        assert_eq!(run(refuse, &theirs), (7, decline), "TRADE_CloseTrade: 0x4F 2, state 7");
    }

    #[test]
    fn wire_trade_accept_lockout_and_gold_reset_clear_stale_acceptance() {
        let world = crate::world::ClientWorld::new("Sage");
        let facts = Facts { world: &world, now_ms: 0 };
        let mut t = PlayerTrade::default();
        t.on_message(&ServerMessage::decode(&[0x77, 0x00]).unwrap(), &facts);
        t.on_message(&ServerMessage::decode(&[0x77, 0x06]).unwrap(), &facts);
        t.on_message(&ServerMessage::decode(&[0x77, 0x0E]).unwrap(), &facts);
        assert!(t.view.item_desc_pending);
        assert_eq!(t.button(TradeButton::Accept, Some(500)), Err(TradeRefusal::AcceptLocked));
        assert_eq!((t.view.window_state, t.view.local_accepted), (3, false));
        t.on_message(&ServerMessage::decode(&[0x77, 0x0F]).unwrap(), &facts);
        assert!(!t.view.item_desc_pending);

        // Partner accepts (state 5): modifying gold resets both highlights cleanly and sends 0x4F 7.
        t.on_message(&ServerMessage::decode(&[0x77, 0x05]).unwrap(), &facts);
        assert_eq!((t.view.window_state, t.view.partner_accepted), (5, true));
        assert_eq!(t.button(TradeButton::Gold(250), Some(500)), Ok(TradeReply { action: 7, gold: 0 }));
        assert_eq!((t.view.window_state, t.view.local_accepted, t.view.partner_accepted), (3, false, false));

        // Local accepts (state 7, local_accepted): modifying gold unaccepts cleanly instead of refusing.
        assert_eq!(t.button(TradeButton::Accept, Some(500)), Ok(TradeReply { action: 4, gold: 0 }));
        assert_eq!((t.view.window_state, t.view.local_accepted), (7, true));
        assert_eq!(t.button(TradeButton::Gold(100), Some(500)), Ok(TradeReply { action: 7, gold: 0 }));
        assert_eq!((t.view.window_state, t.view.local_accepted), (3, false));

        // Setting gold to 0 withdraws the offered gold in state 3.
        assert_eq!(t.button(TradeButton::Gold(400), Some(500)), Ok(TradeReply { action: 8, gold: 400 }));
        assert_eq!(t.button(TradeButton::Gold(0), Some(500)), Ok(TradeReply { action: 8, gold: 0 }));
        assert_eq!(t.button(TradeButton::Accept, Some(500)), Ok(TradeReply { action: 4, gold: 0 }));
    }
}
