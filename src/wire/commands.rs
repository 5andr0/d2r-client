//! The C2S call sites of the catalogue client messages that no older module sends
//! (`d2_gs::d2gs_messages::ClientMessage`, sent with `Session::send_message`).
//!
//! Each [`WireCommand`] is checked against the confirmed session state before it is encoded
//! ([`Wire::command`]). A refused command sends nothing. The server owns the result.
//! Only trade window state changes locally on send (`player_trade::TradeButton`).
//!
//! | id | command | payload or trigger | guard here |
//! |---|---|---|---|
//! | 0x14 | [`WireCommand::Overhead`] | chat type 0 | text rules |
//! | 0x15 | [`WireCommand::Say`] (type 1), [`WireCommand::Whisper`] (type 2) | up to 0xFF message bytes and 0x0F target bytes, then zero | text rules and `/w` roster check in `chat_input::parse_line` |
//! | 0x3F | [`WireCommand::Phrase`] | phrase sound | 0x19..=0x20 |
//! | 0x4F | [`WireCommand::Trade`] | trade buttons and gold | trade window state |
//! | 0x36 | [`WireCommand::Hire`], [`WireCommand::HireConfirmed`] | NPC and offer name id | current NPC, listed offer (0x4E), no pending hire, replacement confirmed if needed |
//! | 0x62 | [`WireCommand::ResurrectMerc`] | NPC | NPC interaction |
//! | 0x34 | [`WireCommand::CainIdentify`] | NPC | NPC interaction |
//! | 0x37 | [`WireCommand::GambleIdentify`] | new local item (0x9C PutInContainer or 0x9D Equip), bought (0x2) and unidentified | once per item id, server checks last purchase |
//! | 0x4D | [`WireCommand::NpcGreeting`] | monstats id on first menu open (0x28) after speech update 0x91 | NPC interaction |
//! | 0x48 | [`WireCommand::CinematicEnded`] | acknowledge each act-end 0x61 immediately to release busy state | no video playback here |
//! | 0x58 | [`WireCommand::CloseQuest`] | new quest log entry seen | quest id < 41 |
//! | 0x59 | [`WireCommand::NpcStop`] | NPC type, id and position | known monster with registry position |
//! | 0x3D | [`WireCommand::DoorHover`] | door under cursor | valid id |
//! | 0x3E | [`WireCommand::ReadScroll`] | open quest text | known item or -1 |
//! | 0x38 action 0 | [`WireCommand::ItemService`] | imbue, socket or personalize | window NPC and cursor item |
//! | 0x44 | [`WireCommand::Orifice`] | cancel (2) or submit cursor item (3) | local player, states 2 and 3 |
//! | 0x61 | [`WireCommand::MercItem`], [`WireCommand::MercSlot`] | portrait or cursor item sends 0, otherwise slot ([`merc_slot`]) | local hireling, body location <= 12, no trade, a take-off only while the hireling still wears the drawn item ([`hireling_wears`]) |
//! | 0x46 / 0x47 | [`WireCommand::MercInteract`], [`WireCommand::MoveMerc`] | original triggers unknown | local hireling |
//! | 0x21 / 0x22 | [`WireCommand::StackItem`], [`WireCommand::UnstackItem`] | 0x21 cursor item and target or -1, 0x22 trigger unknown | known items |
//! | 0x28 / 0x29 / 0x2A | [`WireCommand::InsertSocket`], [`WireCommand::ScrollToTome`], [`WireCommand::ItemToCube`] | cursor item and target | known items |
//! | 0x4C | [`WireCommand::Transmogrify`] | item id | known item or -1 |
//! | 0x6E / 0x70 | [`WireCommand::Disconnect`], [`WireCommand::RequestDisconnect`] | unknown | unused |
//! | 0x5D 3 / 4 | [`WireCommand::Relation`] | squelch or hostile | one changed flag at a time, hostile only in town with both roster levels >= 9; an unanswered or unwritten toggle reopens the gate ([`super::party_answer`]) |
//!
//! Never sent: 0x2D, 0x39, 0x45 and 0x52 (the server refuses them and ignores the command). [`NEVER_SEND`] is
//! checked on every encoded command.

use d2_gs::d2gs_messages::{c2s, ClientMessage};

use super::player_trade::{TradeButton, TradeRefusal};
use super::Wire;
use crate::world::ClientWorld;

/// The client message ids the server refuses (it ignores the command).
pub const NEVER_SEND: [u8; 4] = d2_gs::d2gs::CLIENT_NEVER_SEND;

/// The 0x15 message length the original copies (0x100 with its terminator) and the whisper target length (0x10).
pub const MAX_MESSAGE: usize = 0xFF;
pub const MAX_TARGET: usize = 0x0F;

/// English language code.
pub const LANGUAGE_ENGLISH: u8 = 0;

/// Phrase sounds for 0x3F.
pub const PHRASES: std::ops::RangeInclusive<u16> = 0x19..=0x20;

/// The quest ids of the classic quest log (`CloseQuest` guard).
pub const QUEST_COUNT: u16 = 41;

/// A chat text as the classic client sends it: single bytes 1..=0xFE, at most `N` of them (`Copy`, so it travels in
/// the window's `Action`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ChatText<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

/// A 0x15 message (up to 0xFF bytes) and a whisper target name (up to 0x0F bytes).
pub type ChatMessage = ChatText<MAX_MESSAGE>;
pub type ChatName = ChatText<MAX_TARGET>;

impl<const N: usize> ChatText<N> {
    pub fn new(text: &str) -> Result<Self, Refusal> {
        let encoded = text_bytes(text, N)?;
        let mut bytes = [0; N];
        bytes[..encoded.len()].copy_from_slice(&encoded);
        Ok(Self { bytes, len: encoded.len() })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// The text (every byte is one Latin-1 character).
    pub fn text(&self) -> String {
        self.as_bytes().iter().map(|&b| char::from(b)).collect()
    }
}

impl<const N: usize> std::fmt::Debug for ChatText<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.text())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireCommand {
    Say { text: ChatMessage },
    Whisper { to: ChatName, text: ChatMessage },
    Overhead { text: ChatMessage },
    Phrase(u16),
    Trade(TradeButton),
    /// Local: the window's facts the original's 0x77 receiver reads when a trade window opens
    /// (`player_trade::TradeUiFacts`); nothing is sent (`Refusal::Local`).
    TradeUiFacts(super::player_trade::TradeUiFacts),
    /// Activate an offer: 0x36 at once, or the replace confirmation first (`hire_list::activation`).
    Hire { name_id: u16 },
    /// The replace confirmation answered Yes (0x36).
    HireConfirmed { name_id: u16 },
    /// A normal window offered this name under the given response batch.
    HireFromList { name_id: u16, request: u64, confirmed: bool },
    /// Local: the NPC menu's Hire row opens the hire list; nothing is sent (`Refusal::Local`).
    OpenHireList,
    /// The hire list's Close or Esc returns to the NPC menu and can request fresh offers.
    CloseHireList,
    /// Local: the replace confirmation answered No; the list stays open.
    HireCancel,
    ResurrectMerc,
    CainIdentify,
    GambleIdentify { item: u32 },
    NpcGreeting { monstats: u16 },
    /// 0x48: the cinematic of a 0x61 ended (the server's busy flag ends).
    CinematicEnded,
    CloseQuest { quest: u16 },
    NpcStop { unit_id: u32 },
    DoorHover { door: u32 },
    /// Local: the window's hovered world object (`door_pick::DoorHoverRelay`); play resolves a door to
    /// [`WireCommand::DoorHover`] (`door_pick::DoorBinding::hover`). Nothing is sent from here (`Refusal::Local`).
    HoverObject { key: crate::stash_pick::ObjectKey },
    ReadScroll { item: Option<u32> },
    /// Local: the Scroll of Inifuss window closes (its close button, Esc; `quest_scroll`); nothing is sent.
    CloseScroll,
    Orifice { object: u32, item: Option<u32>, state: u16 },
    /// Local: a click on the item slot's drop box (`item_slot::ItemSlot::click`); nothing is sent.
    SlotClick,
    /// The item slot's "ok" tab: [`WireCommand::Orifice`] state 3 with the placed item (`item_slot::ItemSlot::accept`).
    SlotAccept,
    /// The item slot's "close" tab and Esc: [`WireCommand::Orifice`] state 2 (`item_slot::ItemSlot::cancel`); in the
    /// NPC mode nothing here, the host ends the NPC interaction (`item_slot::ItemSlot::take_npc_close`).
    SlotCancel,
    /// Submit the cursor item to the current NPC with 0x38 action 0 for Charsi’s imbue,
    /// Larzuk’s sockets or Anya’s personalization (`item_slot`).
    ItemService { npc: u32, item: u32 },
    MercItem { body_loc: u16 },
    /// The hireling panel's slot click (`merc_slot`): 0x61 0 with a cursor item, 0x61 with the slot to take its item.
    MercSlot { body_loc: u8, item_id: Option<u32> },
    MercInteract { unit_type: u32, unit_id: u32 },
    MoveMerc { x: u32, y: u32 },
    StackItem { cursor: u32, target: Option<u32> },
    UnstackItem { item: u32 },
    InsertSocket { cursor: u32, item: u32 },
    ScrollToTome { scroll: u32, tome: u32 },
    ItemToCube { item: u32, cube: u32 },
    Transmogrify { item: Option<u32> },
    Disconnect,
    RequestDisconnect,
    /// The Party screen's squelch / hostile button: set the relation toward the roster player to `on` (0x5D).
    Relation { kind: d2_gs::party_roster::RelationKind, player: u32, on: bool },
}

/// Why a command sends nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    EmptyText,
    TextTooLong(usize),
    /// A character the classic single-byte text cannot carry, or the colour escape 0xFF.
    TextNotSendable(char),
    PhraseOutOfRange(u16),
    Trade(TradeRefusal),
    /// No NPC interaction is open (0x27 .. 0x62).
    NoInteraction,
    NotForHire(u16),
    /// The offer replaces the current hireling: the confirmation (0xD18) is shown first; nothing is sent.
    ConfirmReplace(u16),
    /// A hire waits for the server's result (0xD19).
    HireWaiting,
    NoPlayer,
    NoHireling,
    UnknownItem(u32),
    UnknownUnit(u32),
    QuestOutOfRange(u16),
    BadArgument(&'static str),
    /// The relation gate refused the toggle (`RelationRequests::request`).
    Relation(d2_gs::party_roster::RelationRefusal),
    /// The encoded id is one the server refuses.
    NeverSend(u8),
    /// A local command: the state changed, nothing is sent.
    Local,
    /// Sending 0x61 during a player trade can drop the connection.
    Trading,
    /// c2s.61: the clicked hireling slot no longer holds the drawn item (it moved, or another item replaced it).
    StaleHirelingItem(u32),
}

/// A hireling click sends 0x61 with slot 0 for a cursor item or the occupied slot otherwise.
/// Block requests during player trades. The server checks slot, requirements and hireling class.
/// The client omits the refusal sounds (0x55 and 0x56).
pub fn merc_slot(cursor_item: bool, trading: bool, body_loc: u8, item_id: Option<u32>) -> Result<u16, Refusal> {
    if trading {
        return Err(Refusal::Trading);
    }
    match (cursor_item, item_id) {
        (true, _) => Ok(0),
        (false, Some(_)) if body_loc <= 12 => Ok(u16::from(body_loc)),
        (false, Some(_)) => Err(Refusal::BadArgument("body location")),
        (false, None) => Err(Refusal::Local),
    }
}

/// c2s.61: whether the confirmed items put item `id` on hireling unit `merc` in wire body location `body_loc` (the
/// hireling panel's equipment, `hireling_feed::equipment_of`: a 0x9D owner unit of type 1, not last unequipped).
pub fn hireling_wears(items: &crate::live_items::LiveItems, merc: u32, body_loc: u16, id: u32) -> bool {
    use crate::live_items::{Holder, Place};
    items.get(id).is_some_and(|i| {
        i.holder == (Holder::Unit { unit_type: 1, unit_id: merc })
            && matches!(i.place, Place::Equipped(b) if u16::from(b) == body_loc)
            && i.last_action != d2_items::items::ItemAction::Unequip
    })
}

/// -1 in the original's u32 arguments.
const NONE: u32 = u32::MAX;

impl Wire {
    /// One command against the confirmed state; the message to send with `Session::send_message`.
    pub fn command(&mut self, command: &WireCommand, world: &ClientWorld) -> Result<ClientMessage, Refusal> {
        let checked = self.check(command, world);
        self.npc_rows.hide = self.hire.open.is_some();
        let message = checked?;
        let opcode = message.opcode();
        if NEVER_SEND.contains(&opcode) {
            return Err(Refusal::NeverSend(opcode));
        }
        Ok(message)
    }

    fn check(&mut self, command: &WireCommand, world: &ClientWorld) -> Result<ClientMessage, Refusal> {
        use ClientMessage as M;
        use WireCommand as W;
        let npc = || self.npcs.interacting.ok_or(Refusal::NoInteraction);
        #[cfg(test)]
        let test_items = self.test_items.clone();
        let item = move |id: u32| {
            #[cfg(test)]
            if test_items.contains(&id) {
                return Ok(id);
            }
            world.items.get(id).map(|_| id).ok_or(Refusal::UnknownItem(id))
        };
        let item_or_none = |id: Option<u32>| id.map_or(Ok(NONE), &item);
        let player = || world.player_id.ok_or(Refusal::NoPlayer);
        let merc = || {
            let player = world.player_id.ok_or(Refusal::NoPlayer)?;
            world.pets.local_hireling(player).map(|h| h.entry.pet).ok_or(Refusal::NoHireling)
        };
        Ok(match command {
            W::Say { text } => {
                M::Chat(c2s::Chat { chat_type: 1, language: LANGUAGE_ENGLISH, message: text.as_bytes().to_vec(), ..Default::default() })
            }
            W::Whisper { to, text } => {
                // Whispers (0x15 type 2) keep the typed name. `chat_input::parse_line` checks the `/w` roster.
                M::Chat(c2s::Chat {
                    chat_type: 2,
                    language: LANGUAGE_ENGLISH,
                    message: text.as_bytes().to_vec(),
                    target: to.as_bytes().to_vec(),
                    extra: Vec::new(),
                })
            }
            W::Overhead { text } => M::OverheadMessage(c2s::OverheadMessage {
                chat_type: 0,
                language: LANGUAGE_ENGLISH,
                message: text.as_bytes().to_vec(),
                ..Default::default()
            }),
            W::Phrase(sound) if PHRASES.contains(sound) => M::CharacterPhrase(c2s::CharacterPhrase { sound: *sound }),
            W::Phrase(sound) => return Err(Refusal::PhraseOutOfRange(*sound)),
            W::Trade(button) => {
                let gold = world.hud.attributes.get(&14).copied();
                let reply = self.trade.button(*button, gold).map_err(Refusal::Trade)?;
                self.revision += 1;
                trade_message(reply)
            }
            W::Hire { name_id } | W::HireConfirmed { name_id } | W::HireFromList { name_id, .. } => {
                let npc = self.hire_npc().ok_or(Refusal::NoInteraction)?;
                let request = match command {
                    W::HireFromList { request, .. } => Some(*request),
                    _ => None,
                };
                if (self.hire_offers.is_some() && (self.hire.open != Some(npc)
                    || request.is_none() || request != self.hire_request_serial()))
                    || !self.current_hire_list().iter().any(|h| h.name_id == *name_id)
                {
                    return Err(Refusal::NotForHire(*name_id));
                }
                if self.hire.waiting.is_some() {
                    return Err(Refusal::HireWaiting);
                }
                let confirmed = matches!(command, W::HireConfirmed { .. } | W::HireFromList { confirmed: true, .. });
                if confirmed && self.hire.confirming != Some(*name_id) {
                    return Err(Refusal::BadArgument("no replace confirmation for this offer"));
                }
                let dead = super::npc_rows::dead_hireling(world.pets.last_death());
                let expansion = self.npcs.game.is_some_and(|g| g.expansion);
                if !confirmed
                    && super::hire_list::activation(merc().is_ok(), dead, expansion) == super::hire_list::Activation::Confirm
                {
                    self.hire.confirming = Some(*name_id);
                    self.revision += 1;
                    return Err(Refusal::ConfirmReplace(*name_id));
                }
                // Close the list and show the wait text until the hire result arrives.
                self.hire.confirming = None;
                self.hire.open = None;
                self.hire.waiting = Some((*name_id, self.now_ms + super::hire_list::HIRE_WAIT_MS));
                self.revision += 1;
                M::Hire(c2s::Hire { npc_id: npc, hireling_id: u32::from(*name_id) })
            }
            W::TradeUiFacts(facts) => {
                self.trade.ui = *facts;
                return Err(Refusal::Local);
            }
            W::OpenHireList => {
                let npc = self.hire_npc().ok_or(Refusal::NoInteraction)?;
                self.hire.open = Some(npc);
                self.revision += 1;
                return Err(Refusal::Local);
            }
            W::CloseHireList => self.close_hire_panel(world.player_id).ok_or(Refusal::Local)?,
            W::HoverObject { .. } => return Err(Refusal::Local),
            W::SlotClick => {
                if self.item_slot.click(&world.items, self.now_ms) {
                    self.revision += 1;
                }
                return Err(Refusal::Local);
            }
            W::SlotAccept | W::SlotCancel => {
                // c2s.44: the accept rechecks that the placed staff is still the same held item birth.
                if matches!(command, W::SlotAccept) && self.item_slot.sync_custody(&world.items) {
                    self.revision += 1;
                }
                let before = self.item_slot.view.clone();
                let orifice = if matches!(command, W::SlotAccept) { self.item_slot.accept() } else { self.item_slot.cancel() };
                let Some(orifice) = orifice else {
                    if self.item_slot.view != before {
                        self.revision += 1;
                    }
                    return Err(Refusal::Local);
                };
                return match self.command(&orifice, world) {
                    Ok(message) => {
                        self.revision += 1;
                        Ok(message)
                    }
                    Err(e) => {
                        self.item_slot.view = before;
                        Err(e)
                    }
                };
            }
            W::CloseScroll => {
                if self.quest_scroll.close() {
                    self.revision += 1;
                }
                return Err(Refusal::Local);
            }
            W::HireCancel => {
                self.hire.confirming = None;
                self.revision += 1;
                return Err(Refusal::Local);
            }
            W::Relation { kind, player, on } => {
                let command = self
                    .relations
                    .request(&world.party, *kind, *player, *on, world.in_town() == Some(true))
                    .map_err(Refusal::Relation)?;
                M::SquelchHostile(c2s::SquelchHostile {
                    relation: command.kind.code(),
                    toggle: u8::from(command.on),
                    player_id: command.player,
                })
            }
            W::ResurrectMerc => M::ResurrectMerc(c2s::ResurrectMerc { npc_id: npc()? }),
            W::CainIdentify => M::CainIdentify(c2s::CainIdentify { npc_id: npc()? }),
            W::GambleIdentify { item: id } => {
                npc()?;
                M::GambleIdentify(c2s::GambleIdentify { item_id: item(*id)? })
            }
            W::NpcGreeting { monstats } => {
                npc()?;
                M::PlayNpcMessage(c2s::PlayNpcMessage { monstats: *monstats })
            }
            W::CinematicEnded => M::TurnOffBusyState(c2s::TurnOffBusyState {}),
            W::CloseQuest { quest } if *quest < QUEST_COUNT => M::CloseQuest(c2s::CloseQuest { quest: *quest }),
            W::CloseQuest { quest } => return Err(Refusal::QuestOutOfRange(*quest)),
            W::NpcStop { unit_id } => {
                let unit = world
                    .monsters
                    .get(d2_gs::monsters::ServerUnitId(*unit_id))
                    .ok_or(Refusal::UnknownUnit(*unit_id))?;
                M::MakeEntityMove(c2s::MakeEntityMove {
                    unit_type: 1,
                    unit_id: *unit_id,
                    x: u32::from(unit.position.x),
                    y: u32::from(unit.position.y),
                })
            }
            W::DoorHover { door } if *door != NONE => M::CloseDoor(c2s::CloseDoor { door_id: *door }),
            W::DoorHover { .. } => return Err(Refusal::BadArgument("door id")),
            W::ReadScroll { item: id } => M::UpdateItemStat(c2s::UpdateItemStat { item_id: item_or_none(*id)? }),
            W::Orifice { object, item: id, state } => {
                let item_id = match (state, id) {
                    (2, None) => 0,
                    (3, Some(id)) => item(*id)?,
                    _ => return Err(Refusal::BadArgument("orifice state and item")),
                };
                M::AnvilSlot(c2s::AnvilSlot { player_id: player()?, anvil_id: *object, item_id, state: *state, zero_0f: 0 })
            }
            // The NPC is the window's owner (the reward row's menu); the server checks the interaction and distance.
            W::ItemService { npc: service_npc, item: id } => {
                if world.items.cursor().map(|c| c.id) != Some(*id) {
                    return Err(Refusal::BadArgument("the submitted item is not the cursor item"));
                }
                M::NpcTrade(c2s::NpcTrade { action: 0, npc_id: *service_npc, item_id: item(*id)? })
            }
            W::MercItem { body_loc } if *body_loc <= 12 => {
                merc()?;
                M::DropPickupMercItem(c2s::DropPickupMercItem { body_loc: *body_loc })
            }
            W::MercItem { .. } => return Err(Refusal::BadArgument("body location")),
            W::MercSlot { body_loc, item_id } => {
                let merc = merc()?;
                let trading = self.trade.view().is_some_and(|t| t.window_state != 0);
                let cursor = world.items.cursor().is_some();
                let body_loc = merc_slot(cursor, trading, *body_loc, *item_id)?;
                // c2s.61: a take-off names the drawn item; the confirmed hireling must still wear it in that slot.
                if let (false, Some(id)) = (cursor, *item_id) {
                    if !hireling_wears(&world.items, merc, body_loc, id) {
                        return Err(Refusal::StaleHirelingItem(id));
                    }
                }
                M::DropPickupMercItem(c2s::DropPickupMercItem { body_loc })
            }
            W::MercInteract { unit_type, unit_id } => {
                M::MercInteract(c2s::MercInteract { merc_id: merc()?, unit_id: *unit_id, unit_type: *unit_type })
            }
            W::MoveMerc { x, y } => M::MoveMerc(c2s::MoveMerc { merc_id: merc()?, x: *x, y: *y }),
            W::StackItem { cursor, target } => {
                M::StackItem(c2s::StackItem { cursor_item_id: item(*cursor)?, item_id: item_or_none(*target)? })
            }
            W::UnstackItem { item: id } => M::UnstackItem(c2s::UnstackItem { item_id: item(*id)? }),
            W::InsertSocket { cursor, item: id } => {
                M::InsertSocket(c2s::InsertSocket { cursor_item_id: item(*cursor)?, item_id: item(*id)? })
            }
            W::ScrollToTome { scroll, tome } => {
                M::ScrollToTome(c2s::ScrollToTome { scroll_id: item(*scroll)?, tome_id: item(*tome)? })
            }
            W::ItemToCube { item: id, cube } => M::ItemToCube(c2s::ItemToCube { item_id: item(*id)?, cube_id: item(*cube)? }),
            W::Transmogrify { item: id } => M::Transmogrify(c2s::Transmogrify { item_id: item_or_none(*id)? }),
            W::Disconnect => M::Disconnect(c2s::Disconnect {}),
            W::RequestDisconnect => M::RequestDisconnect(c2s::RequestDisconnect {}),
        })
    }

    /// c2s.5d.pending-refusal: a squelch / hostile toggle ([`WireCommand::Relation`]) like [`Self::command`]. A toggle
    /// still pending after its written request's whole answer window is a silent refusal: the gate reopens and the
    /// click is checked again (`super::party_answer`).
    pub fn relation_command(&mut self, command: &WireCommand, world: &ClientWorld, now_ms: u64) -> Result<ClientMessage, Refusal> {
        use d2_gs::party_roster::RelationRefusal;
        match self.command(command, world) {
            Err(Refusal::Relation(RelationRefusal::Pending)) if self.relation_answer.expired(now_ms) => {
                eprintln!("party relation: the last toggle had no flag answer (silent refusal); the gate reopens");
                self.relation_unsent();
                self.command(command, world)
            }
            result => result,
        }
    }

    /// The relation toggle [`Self::relation_command`] returned was written completely.
    pub fn relation_written(&mut self, now_ms: u64) {
        self.relation_answer.written(now_ms);
    }

    /// The relation toggle was not written: nothing waits for the server's flags, a fresh click may ask again.
    pub fn relation_unsent(&mut self) {
        self.relations.cancel();
        self.relation_answer.clear();
    }

    /// play.rs clientwire HOOK: the messages to send now: the hire list request (0x38 3, `hire_list`) and the 0x4F
    /// replies the trade receiver asked for (`player_trade`).
    pub fn take_outgoing(&mut self) -> Vec<ClientMessage> {
        let mut out = std::mem::take(&mut self.outgoing);
        out.extend(self.trade.take_replies().into_iter().map(trade_message));
        out
    }
}

/// A 0x4F trade button with its gold (`param_high` = gold >> 16, `param_low` = gold & 0xFFFF).
fn trade_message(reply: super::player_trade::TradeReply) -> ClientMessage {
    ClientMessage::UiButton(c2s::UiButton {
        button: reply.action,
        param_high: (reply.gold >> 16) as u16,
        param_low: reply.gold as u16,
    })
}

/// The classic single-byte text of a chat line (`SStrCopy` into the packet).
fn text_bytes(text: &str, max: usize) -> Result<Vec<u8>, Refusal> {
    if text.is_empty() {
        return Err(Refusal::EmptyText);
    }
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        match u32::from(ch) {
            0 | 0xFF => return Err(Refusal::TextNotSendable(ch)),
            c @ 1..=0xFE => out.push(c as u8),
            _ => return Err(Refusal::TextNotSendable(ch)),
        }
    }
    if out.len() > max {
        return Err(Refusal::TextTooLong(out.len()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIVE: &str = d2_gs::fixtures::D2GS_LIVE;

    fn live_c2s(id: u8) -> Vec<Vec<u8>> {
        LIVE.lines()
            .filter_map(|l| l.strip_prefix("c2s "))
            .map(|hex| (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect::<Vec<u8>>())
            .filter(|f| f[0] == id)
            .collect()
    }

    /// The Party screen's 0x5D toggles go through the protocol's relation gate on the published roster: the live
    /// squelch bytes (`5d03 01` .. player), one toggle at a time, and no hostile declaration outside a town.
    #[test]
    fn wire_relation_toggles_follow_the_published_roster() {
        use d2_gs::party_roster::{RelationKind, RelationRefusal, SRV_PLAYER_JOIN, SRV_RELATION};
        let apply = |world: &mut ClientWorld, bytes: &[u8]| {
            let (event, used) = d2_gs::d2gs::decode_world(bytes).unwrap().unwrap();
            assert_eq!(used, bytes.len());
            world.apply(&event);
        };
        let join = |player: u32, name: &str, level: u16| {
            let mut p = vec![SRV_PLAYER_JOIN, 0, 0];
            p.extend_from_slice(&player.to_le_bytes());
            p.push(3);
            let mut n = [0u8; 16];
            n[..name.len()].copy_from_slice(name.as_bytes());
            p.extend_from_slice(&n);
            for v in [level, 0xFFFF, 0, 0, 0] {
                p.extend_from_slice(&v.to_le_bytes());
            }
            p.extend_from_slice(&[0, 0]);
            let len = p.len() as u16;
            p[1..3].copy_from_slice(&len.to_le_bytes());
            p
        };
        let mut world = ClientWorld::new("Me");
        let mut assign = [0u8; 26];
        assign[0] = 0x59;
        assign[1] = 1;
        assign[5] = 3;
        assign[6..8].copy_from_slice(b"Me");
        assign[22..26].copy_from_slice(&[40, 0, 50, 0]);
        apply(&mut world, &assign);
        apply(&mut world, &join(1, "Me", 30));
        apply(&mut world, &join(2, "Paly", 24));
        let mut wire = Wire::new();
        let squelch = |on| WireCommand::Relation { kind: RelationKind::Squelch, player: 2, on };
        let hostile = WireCommand::Relation { kind: RelationKind::Hostile, player: 2, on: true };
        // No published flags toward the player yet.
        assert_eq!(wire.command(&squelch(true), &world), Err(Refusal::Relation(RelationRefusal::UnknownFlags)));
        apply(&mut world, &[SRV_RELATION, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0]);
        assert_eq!(wire.command(&squelch(false), &world), Err(Refusal::Relation(RelationRefusal::Unchanged)));
        // The room set names no town here: the declaration is refused before a byte is sent.
        assert_eq!(wire.command(&hostile, &world), Err(Refusal::Relation(RelationRefusal::NotInTown)));
        let sent = wire.command(&squelch(true), &world).unwrap();
        assert_eq!(sent.encode(), vec![0x5D, 3, 1, 2, 0, 0, 0]);
        assert_eq!(wire.command(&squelch(true), &world), Err(Refusal::Relation(RelationRefusal::Pending)));
        // The server publishes the squelch flag (4): the toggle is answered, and the next one asks to clear it.
        apply(&mut world, &[SRV_RELATION, 1, 0, 0, 0, 2, 0, 0, 0, 4, 0]);
        assert_eq!(wire.command(&squelch(true), &world), Err(Refusal::Relation(RelationRefusal::Unchanged)));
        assert_eq!(wire.command(&squelch(false), &world).unwrap().encode(), vec![0x5D, 3, 0, 2, 0, 0, 0]);
    }

    fn cursor(world: &mut ClientWorld, id: u32, code: &[u8; 4], flags: u32, quality: d2_items::items::ItemQuality) {
        use d2_items::items::{BodyLoc, CompleteHeader, ItemAction, ItemBase, ItemBits, ItemCode, ItemFlags, ItemLocation, ItemMode, ItemPacket, ItemStop};
        let item = ItemBits {
            flags: Some(ItemFlags(flags)),
            format: Some(101),
            mode: Some(ItemMode::OnCursor),
            location: Some(ItemLocation::Stored { body_loc: BodyLoc::None, x: 0, y: 0, page: None }),
            base: Some(ItemBase::Code(ItemCode(*code))),
            complete: Some(CompleteHeader { sockets_filled: 0, item_level: 30, quality, inv_gfx: None, auto_affix: None }),
            stop: Some(ItemStop::Tables),
            ..ItemBits::default()
        };
        world.items.apply(&ItemPacket { opcode: 0x9c, action: ItemAction::ToCursor, length: 0, component: 0, item_id: id, owner: None, item });
    }

    #[test]
    fn charsi_slot_accept_rolls_back_after_cursor_replacement() {
        use super::super::item_slot::{SlotCue, SlotState};
        use d2_gs::npc_menu::MenuEntry;
        use d2_items::items::{ItemFlags, ItemQuality};

        const FLAGS: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        let mut world = ClientWorld::new("Sage");
        world.player_id = Some(1);
        world.items.set_player(1);
        let mut wire = Wire::new();
        wire.now_ms = 1000;
        assert!(wire.open_item_service(0x22, MenuEntry::Imbue));
        cursor(&mut world, 42, b"axe ", FLAGS, ItemQuality::Normal);
        wire.now_ms = 1500;
        assert_eq!(wire.command(&WireCommand::SlotClick, &world), Err(Refusal::Local));
        let placed = wire.item_slot.view.clone();
        let revision = wire.revision();
        assert_eq!((placed.state, placed.item), (SlotState::Placed, Some(42)));
        assert_eq!(placed.cues.last().map(|c| c.1), Some(SlotCue::ItemIn { item: 42 }));

        // A new cursor arrives after placement. Custody sync clears the stale placement on Accept;
        // neither attempt may publish Waiting or Select, submit the replacement, or consume the interaction.
        world.items.remove(42);
        cursor(&mut world, 43, b"axe ", FLAGS, ItemQuality::Normal);
        assert!(world.items.get(42).is_none());
        let mut expected_rev = revision + 1;
        for _ in 0..2 {
            assert_eq!(wire.command(&WireCommand::SlotAccept, &world), Err(Refusal::Local));
            assert_eq!((wire.item_slot.view.state, wire.item_slot.view.item), (SlotState::Empty, None));
            assert_eq!(wire.item_slot.view.cues, placed.cues);
            assert_eq!(wire.revision(), expected_rev);
            assert_eq!(world.items.cursor().map(|item| item.id), Some(43));
            assert!(wire.take_outgoing().is_empty());
            assert_eq!(wire.item_slot.take_npc_close(), None);
            expected_rev = wire.revision();
        }
        assert_eq!(
            wire.command(&WireCommand::ItemService { npc: 0x22, item: 42 }, &world),
            Err(Refusal::BadArgument("the submitted item is not the cursor item"))
        );

        assert_eq!(wire.command(&WireCommand::SlotCancel, &world), Err(Refusal::Local));
        assert_eq!(wire.item_slot.view.state, SlotState::Closed);
        assert_eq!(wire.item_slot.take_npc_close(), Some(0x22));
        assert_eq!(wire.item_slot.take_npc_close(), None);
        assert!(wire.take_outgoing().is_empty());

        // The replacement itself is eligible once explicitly placed in a new dialog.
        assert!(wire.open_item_service(0x22, MenuEntry::Imbue));
        wire.now_ms = 2000;
        assert_eq!(wire.command(&WireCommand::SlotClick, &world), Err(Refusal::Local));
        assert_eq!(wire.item_slot.view.item, Some(43));
        let sent = wire.command(&WireCommand::SlotAccept, &world).unwrap();
        assert_eq!(hex(&sent.encode()), "3800000000220000002b000000");
        assert_eq!(wire.item_slot.view.state, SlotState::Waiting);
    }

    /// NET.client-wiring.c2s.44: the Orifice accept writes 0x44 state 3 only for the staff the player still holds (the
    /// same item birth). A failed write keeps the placed staff and its offer for the retry, and a confirmed cursor
    /// clear empties the slot on the event path. Frame layouts of the live vr1 run (wiki "Connected client wiring",
    /// orifice object 0x1F0, staff 44); the frames themselves are SYNTHETIC.
    #[test]
    fn orifice_accept_keeps_cursor_custody_and_survives_a_failed_write() {
        use super::super::item_slot::{SlotCue, SlotState};
        use d2_items::items::{ItemFlags, ItemQuality};
        const FLAGS: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        const ACCEPT: &str = "4401000000f00100002c00000003000000";
        let mut world = ClientWorld::new("Sorc");
        world.player_id = Some(1);
        world.items.set_player(1);
        let mut wire = Wire::new();
        feed(&mut wire, &world, &[vec![0x58, 0xf0, 0x01, 0, 0, 0, 0]]);
        assert_eq!((wire.item_slot.view.object, wire.item_slot.view.state), (Some(0x1f0), SlotState::Empty));
        cursor(&mut world, 44, b"hst ", FLAGS, ItemQuality::Normal);
        wire.now_ms = 1000;
        assert_eq!(wire.command(&WireCommand::SlotClick, &world), Err(Refusal::Local));
        assert_eq!((wire.item_slot.view.state, wire.item_slot.view.item), (SlotState::Placed, Some(44)));
        let placed = wire.item_slot.clone();

        // The write fails: nothing reached the server. The staff stays placed with its offer; the retry sends the same.
        assert_eq!(hex(&wire.command(&WireCommand::SlotAccept, &world).unwrap().encode()), ACCEPT);
        assert_eq!(wire.item_slot.view.state, SlotState::Waiting);
        let revision = wire.revision();
        wire.item_slot_unsent(placed.clone());
        assert_eq!(wire.item_slot.view, placed.view);
        assert_eq!(wire.item_slot.view.cues.last().map(|c| c.1), Some(SlotCue::ItemIn { item: 44 }), "no Select cue");
        assert!(wire.revision() > revision);
        assert_eq!(hex(&wire.command(&WireCommand::SlotAccept, &world).unwrap().encode()), ACCEPT);
        wire.item_slot_unsent(placed);

        // A reused GUID is another item birth: the placed staff left the cursor, so the accept writes nothing.
        world.items.remove(44);
        cursor(&mut world, 44, b"hst ", FLAGS, ItemQuality::Normal);
        let revision = wire.revision();
        assert_eq!(wire.command(&WireCommand::SlotAccept, &world), Err(Refusal::Local));
        assert_eq!((wire.item_slot.view.state, wire.item_slot.view.item), (SlotState::Empty, None));
        assert!(wire.revision() > revision);
        assert!(wire.take_outgoing().is_empty());

        // Placed again, then the server's 0x42 clears the local cursor: the slot empties on the event path.
        wire.now_ms = 2000;
        assert_eq!(wire.command(&WireCommand::SlotClick, &world), Err(Refusal::Local));
        assert_eq!((wire.item_slot.view.state, wire.item_slot.view.item), (SlotState::Placed, Some(44)));
        world.items.clear_cursor();
        let clear = [0x42, 0, 1, 0, 0, 0];
        let (event, _) = d2_gs::d2gs::decode_world_typed(&clear).unwrap().unwrap();
        wire.on_world(&event, &clear, &super::super::Facts { world: &world, now_ms: 2100 });
        assert_eq!((wire.item_slot.view.state, wire.item_slot.view.item), (SlotState::Empty, None));
        assert_eq!(wire.command(&WireCommand::SlotAccept, &world), Err(Refusal::Local));
        assert!(wire.take_outgoing().is_empty());
    }

    /// town: Charsi's / Larzuk's / Anya's item window (SOURCE-DERIVED SYNTHETIC frames: the 0x9C cursor item, the
    /// 0x58 result layout; GUIDs are PLACEHOLDERS).
    #[test]
    fn town_item_service_window_submits_once_and_ends_the_interaction() {
        use d2_items::items::{ItemFlags, ItemQuality};
        use d2_gs::npc_menu::MenuEntry;
        use super::super::item_slot::{SlotCue, SlotState};
        const ID: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM;
        let mut world = ClientWorld::new("Sage");
        world.player_id = Some(1);
        world.items.set_player(1);
        let mut wire = Wire::new();
        wire.now_ms = 1000;
        assert!(wire.open_item_service(0x22, MenuEntry::Imbue));
        assert_eq!((wire.item_slot.view.state, wire.item_slot.view.object), (SlotState::Empty, None));
        assert!(!wire.open_item_service(0x22, MenuEntry::Imbue), "one dialog at a time");
        // Charsi: a magic item and an unidentified item are refused with the error cue; a normal item goes in.
        cursor(&mut world, 40, b"axe ", ID, ItemQuality::Magic);
        wire.now_ms = 1500;
        assert_eq!(wire.command(&WireCommand::SlotClick, &world), Err(Refusal::Local));
        assert_eq!((wire.item_slot.view.state, wire.item_slot.view.cues.last().map(|c| c.1)), (SlotState::Empty, Some(SlotCue::Error)));
        world.items.remove(40);
        cursor(&mut world, 41, b"axe ", ItemFlags::ITEM, ItemQuality::Normal);
        wire.now_ms = 2000;
        let _ = wire.command(&WireCommand::SlotClick, &world);
        assert_eq!(wire.item_slot.view.state, SlotState::Empty, "unidentified");
        world.items.remove(41);
        cursor(&mut world, 42, b"axe ", ID | ItemFlags::ETHEREAL, ItemQuality::Superior);
        wire.now_ms = 2500;
        let _ = wire.command(&WireCommand::SlotClick, &world);
        assert_eq!((wire.item_slot.view.state, wire.item_slot.view.item), (SlotState::Placed, Some(42)));
        // Tab 0 sends 0x38 {0, npc, item} once and waits.
        let sent = wire.command(&WireCommand::SlotAccept, &world).unwrap();
        assert_eq!(hex(&sent.encode()), ["38", "00000000", "22000000", "2a000000"].concat());
        assert_eq!(wire.item_slot.view.state, SlotState::Waiting);
        assert_eq!(wire.command(&WireCommand::SlotAccept, &world), Err(Refusal::Local));
        assert_eq!(wire.item_slot.take_npc_close(), None, "no close before the result");
        // The server's 0x58 action 6 (granted) closes the window and the NPC interaction is owed its 0x30 once.
        feed(&mut wire, &world, &[vec![0x58, 0x22, 0, 0, 0, 6, 1]]);
        assert_eq!(wire.item_slot.view.state, SlotState::Closed);
        assert_eq!(wire.item_slot.view.service, None);
        assert_eq!(wire.item_slot.take_npc_close(), Some(0x22));
        assert_eq!(wire.item_slot.take_npc_close(), None);
        // Larzuk: action 7 (refused, the server drops the item) also ends the interaction.
        assert!(wire.open_item_service(0x23, MenuEntry::AddSockets));
        feed(&mut wire, &world, &[vec![0x58, 0x23, 0, 0, 0, 7, 0]]);
        assert_eq!((wire.item_slot.view.state, wire.item_slot.take_npc_close()), (SlotState::Closed, Some(0x23)));
        // Anya: cancel (tab 1 / Esc) sends no 0x44 and ends the interaction; a personalized item is refused.
        assert!(wire.open_item_service(0x24, MenuEntry::Personalize));
        world.items.remove(42);
        cursor(&mut world, 43, b"axe ", ID | ItemFlags::PERSONALIZED, ItemQuality::Rare);
        wire.now_ms = 9000;
        let _ = wire.command(&WireCommand::SlotClick, &world);
        assert_eq!(wire.item_slot.view.state, SlotState::Empty, "already personalized");
        world.items.remove(43);
        cursor(&mut world, 44, b"axe ", ID, ItemQuality::Rare);
        wire.now_ms = 9500;
        let _ = wire.command(&WireCommand::SlotClick, &world);
        assert_eq!(wire.item_slot.view.state, SlotState::Placed, "a rare axe can be personalized (installed misc.txt leaves Nameable empty on rin / amu)");
        assert_eq!(wire.command(&WireCommand::SlotCancel, &world), Err(Refusal::Local));
        assert_eq!((wire.item_slot.view.state, wire.item_slot.take_npc_close()), (SlotState::Closed, Some(0x24)));
        // An NPC interaction retired elsewhere closes the window without a second 0x30 request.
        assert!(wire.open_item_service(0x25, MenuEntry::Imbue));
        wire.retire_window_npc(0x25);
        assert_eq!((wire.item_slot.view.state, wire.item_slot.take_npc_close()), (SlotState::Closed, None));
        // The submit is refused when the cursor item is no longer the placed one.
        assert_eq!(wire.command(&WireCommand::ItemService { npc: 0x25, item: 99 }, &world),
            Err(Refusal::BadArgument("the submitted item is not the cursor item")));
    }

    fn feed(wire: &mut Wire, world: &ClientWorld, frames: &[Vec<u8>]) {
        let facts = super::super::Facts { world, now_ms: 0 };
        for frame in frames {
            wire.on_frame(frame, &facts);
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn wire_commands_encode_the_live_client_frames() {
        let mut world = ClientWorld::new("Sage");
        world.player_id = Some(1);
        let mut wire = Wire::new();

        // Without an interaction or hire list nothing NPC-bound is sent.
        assert_eq!(wire.command(&WireCommand::CainIdentify, &world), Err(Refusal::NoInteraction));
        assert_eq!(wire.command(&WireCommand::Hire { name_id: 0x0D57 }, &world), Err(Refusal::NoInteraction));

        // The live hire list at NPC 4, then the live 0x36 / 0x62 / 0x34 frames.
        wire.npcs.on_interaction(4);
        let hire: Vec<Vec<u8>> = LIVE
            .lines()
            .filter_map(|l| l.strip_prefix("s2c "))
            .filter(|h| h.starts_with("4f") || h.starts_with("4e"))
            .map(|hex| (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect())
            .collect();
        let ordered: Vec<Vec<u8>> = hire.iter().filter(|f| f[0] == 0x4F).chain(hire.iter().filter(|f| f[0] == 0x4E)).cloned().collect();
        feed(&mut wire, &world, &ordered);
        // The Hire row opens the list (local) and hides the NPC menu; the close button shows it again.
        assert_eq!(wire.command(&WireCommand::OpenHireList, &world), Err(Refusal::Local));
        assert_eq!((wire.hire.open, wire.npc_rows.hide), (Some(4), true));
        assert_eq!(wire.command(&WireCommand::CloseHireList, &world), Err(Refusal::Local));
        assert_eq!((wire.hire.open, wire.npc_rows.hide), (None, false));
        assert_eq!(wire.command(&WireCommand::OpenHireList, &world), Err(Refusal::Local));
        assert_eq!(wire.command(&WireCommand::Hire { name_id: 0x0D61 }, &world), Err(Refusal::NotForHire(0x0D61)));
        let sent = wire.command(&WireCommand::Hire { name_id: 0x0D57 }, &world).unwrap().encode();
        assert!(live_c2s(0x36).contains(&sent), "{}", hex(&sent));
        assert_eq!(hex(&sent), "3604000000570d0000");
        assert_eq!((wire.hire.open, wire.npc_rows.hide), (None, false), "the list closes with the hire");
        // A 0x2A from a different service cannot end the hire wait.
        assert_eq!(wire.hire.waiting, Some((0x0D57, super::super::hire_list::HIRE_WAIT_MS)));
        assert_eq!(wire.command(&WireCommand::Hire { name_id: 0x0D59 }, &world), Err(Refusal::HireWaiting));
        let result = LIVE.lines().filter_map(|l| l.strip_prefix("s2c ")).find(|h| h.starts_with("2a")).expect("live 0x2A");
        let result: Vec<u8> = (0..result.len()).step_by(2).map(|i| u8::from_str_radix(&result[i..i + 2], 16).unwrap()).collect();
        let (event, _) = d2_gs::d2gs::decode_world_typed(&result).unwrap().unwrap();
        wire.on_world(&event, &result, &super::super::Facts { world: &world, now_ms: 5 });
        assert_eq!(wire.hire.waiting, Some((0x0D57, super::super::hire_list::HIRE_WAIT_MS)));
        wire.on_world(&event, &result, &super::super::Facts { world: &world, now_ms: super::super::hire_list::HIRE_WAIT_MS });
        assert_eq!(wire.hire.waiting, None);
        // With a hireling (the live 0x81 of the hire: owner 1, unit 0x0E) the replace confirmation comes first.
        let pet: Vec<u8> = (0..40).step_by(2).map(|i| u8::from_str_radix(&"81070f01010000000e0000003985df66570d0000"[i..i + 2], 16).unwrap()).collect();
        world.apply(&d2_gs::d2gs::decode_world_typed(&pet).unwrap().unwrap().0);
        assert_eq!(wire.command(&WireCommand::Hire { name_id: 0x0D59 }, &world), Err(Refusal::ConfirmReplace(0x0D59)));
        assert_eq!(wire.hire.confirming, Some(0x0D59));
        assert!(wire.command(&WireCommand::HireConfirmed { name_id: 0x0D57 }, &world).is_err(), "another offer");
        assert_eq!(wire.command(&WireCommand::HireCancel, &world), Err(Refusal::Local));
        assert!(wire.command(&WireCommand::HireConfirmed { name_id: 0x0D59 }, &world).is_err(), "answered No");
        assert_eq!(wire.command(&WireCommand::Hire { name_id: 0x0D59 }, &world), Err(Refusal::ConfirmReplace(0x0D59)));
        let sent = wire.command(&WireCommand::HireConfirmed { name_id: 0x0D59 }, &world).unwrap().encode();
        assert_eq!(hex(&sent), "3604000000590d0000");
        assert_eq!(wire.hire.confirming, None);
        wire.npcs.on_interaction(0x0A);
        let sent = wire.command(&WireCommand::ResurrectMerc, &world).unwrap().encode();
        assert_eq!(live_c2s(0x62), [sent]);
        wire.npcs.on_interaction(3);
        let sent = wire.command(&WireCommand::CainIdentify, &world).unwrap().encode();
        assert!(live_c2s(0x34).contains(&sent));

        // Trade buttons: the live 0x4F 8 with 5000, 0x4F 4 with 0 and 0x4F 7.
        assert_eq!(wire.command(&WireCommand::Trade(TradeButton::Accept), &world), Err(Refusal::Trade(TradeRefusal::WindowState(0))));
        let open = [vec![0x77u8, 0x00], vec![0x77, 0x06]];
        feed(&mut wire, &world, &open);
        assert_eq!(wire.take_outgoing().iter().map(|m| hex(&m.encode())).collect::<Vec<_>>(), ["4f080000000000"]);
        assert_eq!(
            wire.command(&WireCommand::Trade(TradeButton::Gold(5000)), &world),
            Err(Refusal::Trade(TradeRefusal::GoldUnknown))
        );
        world.hud.attributes.insert(14, 9000);
        let gold = wire.command(&WireCommand::Trade(TradeButton::Gold(5000)), &world).unwrap().encode();
        assert_eq!(live_c2s(0x4F).iter().find(|f| f[1] == 8), Some(&gold));
        world.hud.attributes.insert(14, 0);
        let mut zero = Wire::new();
        feed(&mut zero, &world, &open);
        zero.take_outgoing();
        let accept = zero.command(&WireCommand::Trade(TradeButton::Accept), &world).unwrap().encode();
        assert_eq!(live_c2s(0x4F).iter().find(|f| f[1] == 4), Some(&accept));
        assert_eq!(zero.trade.view().map(|t| t.window_state), Some(7));
        let unaccept = zero.command(&WireCommand::Trade(TradeButton::Unaccept), &world).unwrap().encode();
        assert_eq!(live_c2s(0x4F).iter().find(|f| f[1] == 7), Some(&unaccept));
        // Gold after the acceptance: the original takes it back instead (0x4F 7, state 3).
        let mut accepted = Wire::new();
        feed(&mut accepted, &world, &open);
        feed(&mut accepted, &world, &[vec![0x77, 0x05]]);
        assert_eq!(accepted.trade.view().map(|t| t.window_state), Some(5));
        let taken = accepted.command(&WireCommand::Trade(TradeButton::Gold(1)), &world).unwrap().encode();
        assert_eq!(hex(&taken), "4f070000000000");
        // A second request closes the open window (0x4F 2, state 7).
        accepted.take_outgoing();
        feed(&mut accepted, &world, &[vec![0x77, 0x00]]);
        assert_eq!(accepted.take_outgoing().iter().map(|m| hex(&m.encode())).collect::<Vec<_>>(), ["4f020000000000"]);
        assert_eq!(accepted.trade.view().map(|t| t.window_state), Some(7));
        // An unknown action changes nothing (`default: return`).
        feed(&mut accepted, &world, &[vec![0x77, 0x03]]);
        assert_eq!(accepted.trade.view().map(|t| t.window_state), Some(7));
        assert!(accepted.take_outgoing().is_empty());

        // Item moves against known items: the live 0x28 and 0x2A frames.
        wire.test_items.extend([0x16u32, 0x2C, 0x30, 0x31, 0x79]);
        assert_eq!(
            wire.command(&WireCommand::InsertSocket { cursor: 0x31, item: 0x16 }, &world).unwrap().encode(),
            live_c2s(0x28)[0]
        );
        assert_eq!(
            wire.command(&WireCommand::ItemToCube { item: 0x30, cube: 0x2C }, &world).unwrap().encode(),
            live_c2s(0x2A)[0]
        );
        assert_eq!(wire.command(&WireCommand::ItemToCube { item: 0x99, cube: 0x2C }, &world), Err(Refusal::UnknownItem(0x99)));
        wire.npcs.on_interaction(4);
        let gamble = wire.command(&WireCommand::GambleIdentify { item: 0x79 }, &world).unwrap().encode();
        assert_eq!(live_c2s(0x37)[0], gamble);
        assert_eq!(hex(&wire.command(&WireCommand::Transmogrify { item: None }, &world).unwrap().encode()), "4cffffffff");
        assert_eq!(hex(&wire.command(&WireCommand::StackItem { cursor: 0x16, target: None }, &world).unwrap().encode()), "2116000000ffffffff");

        // Chat: 0x15 type 1 with the empty target and the zero count; whispers carry the typed name.
        assert_eq!(hex(&wire.command(&WireCommand::Say { text: ChatText::new("hi").unwrap() }, &world).unwrap().encode()), "1501006869000000");
        assert_eq!(hex(&wire.command(&WireCommand::Overhead { text: ChatText::new("!").unwrap() }, &world).unwrap().encode()), "14000021000000");
        assert_eq!(
            hex(&wire.command(&WireCommand::Whisper { to: ChatText::new("Ab").unwrap(), text: ChatText::new("hi").unwrap() }, &world).unwrap().encode()),
            "15020068690041620000"
        );
        assert_eq!(ChatMessage::new(""), Err(Refusal::EmptyText));
        assert_eq!(ChatMessage::new(&"x".repeat(256)), Err(Refusal::TextTooLong(256)));
        assert_eq!(ChatMessage::new("\u{ff}c1"), Err(Refusal::TextNotSendable('\u{ff}')));
        assert_eq!(ChatName::new("CapSorcwzavnxs1x"), Err(Refusal::TextTooLong(16)));
        assert_eq!(hex(&wire.command(&WireCommand::Phrase(0x19), &world).unwrap().encode()), "3f1900");
        assert_eq!(wire.command(&WireCommand::Phrase(0x21), &world), Err(Refusal::PhraseOutOfRange(0x21)));

        // The hireling commands need the local hireling (this world got the live hireling 0x0E above).
        let mut no_merc = ClientWorld::new("Sage");
        no_merc.player_id = Some(1);
        assert_eq!(wire.command(&WireCommand::MoveMerc { x: 0x14BF, y: 0x18A2 }, &no_merc), Err(Refusal::NoHireling));
        assert_eq!(hex(&wire.command(&WireCommand::MoveMerc { x: 0x14BF, y: 0x18A2 }, &world).unwrap().encode()), "470e000000bf140000a2180000");
        assert_eq!(wire.command(&WireCommand::CloseQuest { quest: 41 }, &world), Err(Refusal::QuestOutOfRange(41)));
        // The hireling slot click: take the shown item (0x61 slot); an empty slot sends nothing.
        assert_eq!(wire.command(&WireCommand::MercSlot { body_loc: 4, item_id: Some(7) }, &no_merc), Err(Refusal::NoHireling));
        // This session still has the live trade window open: no 0x61 (the server would refuse it).
        assert_eq!(wire.command(&WireCommand::MercSlot { body_loc: 4, item_id: Some(7) }, &world), Err(Refusal::Trading));
        let mut no_trade = Wire::new();
        // c2s.61: the drawn item must still be the hireling's (0x0E) item in that slot.
        assert_eq!(no_trade.command(&WireCommand::MercSlot { body_loc: 4, item_id: Some(7) }, &world), Err(Refusal::StaleHirelingItem(7)));
        {
            use crate::live_items::Holder;
            use d2_items::items::{ItemAction, ItemFlags};
            let merc = Holder::Unit { unit_type: 1, unit_id: 0x0E };
            world.items.test_insert_equipped(7, merc, 4, "axe", ItemFlags(0), ItemAction::Equip, None);
            assert_eq!(hex(&no_trade.command(&WireCommand::MercSlot { body_loc: 4, item_id: Some(7) }, &world).unwrap().encode()), "610400");
            // Another slot, another owner or an item the hireling took off: the drawn row is stale, nothing is sent.
            assert_eq!(no_trade.command(&WireCommand::MercSlot { body_loc: 5, item_id: Some(7) }, &world), Err(Refusal::StaleHirelingItem(7)));
            world.items.test_insert_equipped(8, Holder::Unit { unit_type: 1, unit_id: 0x0F }, 3, "cap", ItemFlags(0), ItemAction::Equip, None);
            assert_eq!(no_trade.command(&WireCommand::MercSlot { body_loc: 3, item_id: Some(8) }, &world), Err(Refusal::StaleHirelingItem(8)));
            world.items.test_insert_equipped(7, merc, 4, "axe", ItemFlags(0), ItemAction::Unequip, None);
            assert_eq!(no_trade.command(&WireCommand::MercSlot { body_loc: 4, item_id: Some(7) }, &world), Err(Refusal::StaleHirelingItem(7)));
            // A replacement in the same slot under a new id: the old row names the old id.
            world.items.test_insert_equipped(9, merc, 4, "axe", ItemFlags(0), ItemAction::Equip, None);
            assert_eq!(no_trade.command(&WireCommand::MercSlot { body_loc: 4, item_id: Some(7) }, &world), Err(Refusal::StaleHirelingItem(7)));
            assert_eq!(hex(&no_trade.command(&WireCommand::MercSlot { body_loc: 4, item_id: Some(9) }, &world).unwrap().encode()), "610400");
        }
        assert_eq!(no_trade.command(&WireCommand::MercSlot { body_loc: 4, item_id: None }, &world), Err(Refusal::Local));
        assert_eq!(merc_slot(true, false, 4, None), Ok(0), "a cursor item: the server picks the slot");
        assert_eq!(merc_slot(true, true, 4, None), Err(Refusal::Trading));
        assert_eq!(merc_slot(false, false, 13, Some(7)), Err(Refusal::BadArgument("body location")));
        assert_eq!(hex(&wire.command(&WireCommand::CloseQuest { quest: 3 }, &world).unwrap().encode()), "580300");
        assert_eq!(
            hex(&wire.command(&WireCommand::Orifice { object: 0x40, item: None, state: 2 }, &world).unwrap().encode()),
            ["44", "01000000", "40000000", "00000000", "0200", "0000"].concat()
        );
    }

    /// Backlog 6.5: no command encodes an id the server refuses.
    #[test]
    fn wire_commands_never_send_the_refused_ids() {
        let world = ClientWorld::new("Sage");
        let mut wire = Wire::new();
        let all = [
            WireCommand::Say { text: ChatText::new("a").unwrap() },
            WireCommand::Overhead { text: ChatText::new("a").unwrap() },
            WireCommand::Phrase(0x20),
            WireCommand::CloseQuest { quest: 0 },
            WireCommand::DoorHover { door: 1 },
            WireCommand::ReadScroll { item: None },
            WireCommand::Transmogrify { item: None },
            WireCommand::Disconnect,
            WireCommand::RequestDisconnect,
        ];
        for command in &all {
            let message = wire.command(command, &world).unwrap_or_else(|e| panic!("{command:?}: {e:?}"));
            assert!(!NEVER_SEND.contains(&message.opcode()), "{command:?}");
        }
    }
}
