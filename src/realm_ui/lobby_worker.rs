//! The lobby's realm messages, a child of the realm worker: the channel members from their chat
//! statstrings, the Join Game filter and the members' ladder ranks.
//!
//! SOURCE (public protocol documentation and open-source server code):
//! - SID_CHATEVENT SHOW_USER (0x01) and JOIN (0x02) carry the user's statstring as the text, USER_FLAGS (0x09) the
//!   new flags, LEAVE (0x03) removes the user, CHANNEL (0x07) starts a new member list (BNETDocs SID_CHATEVENT).
//! - A realm user is named "Character*Account" (BNETDocs, Diablo II realm chat); the statstring is the product tag,
//!   "realm,character," and the character blob (`d2_bnet::statstring`).
//! - MCP_GAMELIST carries search text and a tentative difficulty filter ([`filter_word`]).
//!   The Join list also filters displayed names. Both servers ignore the filter word.
//!   realmd lists available games with the game id in status. PvPGN restricts difficulty unless
//!   `allow_gamelist_showall` is set and returns flags (difficulty bits 12..14, ladder 0x200000).
//!   This difference prevents using status to filter games or draw icons.
//! - A rank: the ladder of the member's kind (`members::rank_ladder`), read page by page (MCP_REQUESTLADDERDATA, start
//!   = entries held) until the character is found or a page adds no rank.

use std::collections::BTreeSet;
use std::sync::mpsc::Sender;

use d2r_ui::frontend::chat::ChatLine;
use d2r_ui::frontend::lobby::members::{self, LobbyMember};
use d2_bnet::bncs_server::{self as bs, chat_event as ev};
use d2_bnet::session::RealmResult;
use d2_bnet::statstring;

use super::{ladder_rows, Realm, Reply};

/// Ladder entries a rank question reads at most (PvPGN keeps 1000 per ladder).
const RANK_LIMIT: u32 = 1000;

pub enum LobbyCmd {
    /// a member's overall or class rank
    Rank { member: LobbyMember, by_class: bool },
    /// the Join Game filter, then the list again
    Filter { difficulty: u8, search: String },
}

pub enum LobbyReply {
    /// the channel's other members, in the server's order
    Members(Vec<LobbyMember>),
}

// other users' names stay out of logs: kinds and counts only
impl std::fmt::Debug for LobbyCmd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LobbyCmd::Rank { member, by_class } => write!(f, "Rank {{ ladder: {:#04x}, by_class: {by_class} }}", crate::realm_ui::mcp_ladder_type(members::rank_ladder(member, *by_class))),
            LobbyCmd::Filter { difficulty, search } => write!(f, "Filter {{ difficulty: {difficulty}, search: {search:?} }}"),
        }
    }
}

impl std::fmt::Debug for LobbyReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LobbyReply::Members(m) => write!(f, "Members ({}, {} with a character)", m.len(), m.iter().filter(|m| m.class.is_some()).count()),
        }
    }
}

/// The worker's lobby state.
#[derive(Debug, Default)]
pub struct LobbyWorker {
    pub members: Vec<LobbyMember>,
    changed: bool,
    /// the Join Game filter (difficulty 0 Normal .. 2 Hell, search text)
    pub difficulty: Option<u8>,
    pub search: String,
}

/// A chat event's user as a member.
pub fn member(e: &bs::ChatEvent) -> LobbyMember {
    let (name, account) = match e.username.split_once('*') {
        Some((c, a)) => (c.to_string(), a.to_string()),
        None => (String::new(), e.username.clone()),
    };
    let s = statstring::parse_chat(&e.text.0);
    let summary = s.as_ref().and_then(|s| s.summary.as_ref());
    let character = s.as_ref().and_then(|s| s.character.clone()).filter(|c| !c.is_empty()).unwrap_or(name);
    LobbyMember {
        user: e.username.clone(),
        character,
        account,
        class: summary.map(|s| s.class),
        level: summary.map_or(0, |s| s.level),
        flags: summary.map_or(0, |s| s.flags),
        user_flags: e.flags,
        statstring: e.text.0.clone(),
    }
}

impl LobbyWorker {
    /// One chat event; `me` is the account's own unique name (SID_ENTERCHAT). The account is not a member of its own
    /// strip: its chat name is `me` or "Character*me".
    pub fn event(&mut self, e: &bs::ChatEvent, me: Option<&str>) {
        let own = me.is_some_and(|me| {
            e.username.eq_ignore_ascii_case(me)
                || e.username.split_once('*').is_some_and(|(_, a)| a.eq_ignore_ascii_case(me))
        });
        match e.event_id {
            ev::CHANNEL => {
                self.members.clear();
                self.changed = true;
            }
            ev::SHOW_USER | ev::JOIN if !own => {
                let m = member(e);
                match self.members.iter_mut().find(|x| x.user.eq_ignore_ascii_case(&m.user)) {
                    Some(x) => *x = m,
                    None => self.members.push(m),
                }
                self.changed = true;
            }
            ev::USER_FLAGS => {
                if let Some(x) = self.members.iter_mut().find(|x| x.user.eq_ignore_ascii_case(&e.username)) {
                    x.user_flags = e.flags;
                    self.changed = true;
                }
            }
            ev::LEAVE => {
                let before = self.members.len();
                self.members.retain(|x| !x.user.eq_ignore_ascii_case(&e.username));
                self.changed |= self.members.len() != before;
            }
            _ => {}
        }
    }

    /// The member list to the window once it changed.
    pub fn flush(&mut self, tx: &Sender<Reply>) {
        if std::mem::take(&mut self.changed) {
            let _ = tx.send(Reply::Lobby(LobbyReply::Members(self.members.clone())));
        }
    }
}

/// Assume MCP_GAMELIST uses bits 12..14 like MCP_CREATEGAME (0x1000 Nightmare, 0x2000 Hell).
/// The original filter value is unknown. See https://bnetdocs.org/packet/177/mcp-creategame.
pub(super) fn filter_word(difficulty: Option<u8>) -> u32 {
    difficulty.map_or(0, |d| u32::from(d.min(2)) << 12)
}

impl Realm {
    pub(super) fn lobby_cmd(&mut self, c: LobbyCmd) -> RealmResult<Reply> {
        match c {
            LobbyCmd::Filter { difficulty, search } => {
                self.lobby.difficulty = Some(difficulty.min(2));
                self.lobby.search = search.trim().to_string();
                self.games()
            }
            LobbyCmd::Rank { member, by_class } => self.rank(&member, by_class),
        }
    }

    /// The member's rank on its ladder as a chat line.
    fn rank(&mut self, m: &LobbyMember, by_class: bool) -> RealmResult<Reply> {
        let ladder_type = crate::realm_ui::mcp_ladder_type(members::rank_ladder(m, by_class));
        let mut held = BTreeSet::new();
        let mut rank = None;
        while rank.is_none() && (held.len() as u32) < RANK_LIMIT {
            let (_, lists) = self.mcp_mut()?.ladder(ladder_type, held.len() as u16)?;
            let rows = ladder_rows(&lists);
            rank = rows.iter().find(|r| r.name.eq_ignore_ascii_case(&m.character)).map(|r| r.rank);
            let before = held.len();
            held.extend(rows.iter().map(|r| r.rank));
            if held.len() == before {
                break;
            }
        }
        Ok(Reply::Chat(vec![ChatLine::Rank { who: m.name().to_string(), rank }]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_bnet::wire::CBytes;

    fn event(id: u32, user: &str, flags: u32, text: &[u8]) -> bs::ChatEvent {
        bs::ChatEvent { event_id: id, flags, ping: 0, ip_address: 0, account_number: 0, registration_authority: 0, username: user.into(), text: CBytes(text.to_vec()) }
    }

    /// A realm statstring: product, "realm,character," and a 33-byte blob (class + 1 at 13, level at 25, flags 26..28).
    fn statstring(character: &str, class: u8, level: u8, flags: u16) -> Vec<u8> {
        let mut b = format!("PX2DLocal D2,{character},").into_bytes();
        let mut blob = vec![0x80u8; 33];
        blob[13] = class + 1;
        blob[25] = level;
        blob[26] = 0x80 | (flags & 0x7f) as u8;
        blob[27] = 0x80 | ((flags >> 7) & 0x7f) as u8;
        b.extend(blob);
        b
    }

    #[test]
    fn filter_word_holds_the_create_difficulty_bits() {
        assert_eq!([None, Some(0), Some(1), Some(2), Some(7)].map(super::filter_word), [0, 0, 0x1000, 0x2000, 0x2000]);
    }

    #[test]
    fn members_follow_the_chat_events() {
        let mut w = LobbyWorker::default();
        let (tx, rx) = std::sync::mpsc::channel();
        w.event(&event(ev::CHANNEL, "", 0, b"Diablo II"), Some("me"));
        w.event(&event(ev::SHOW_USER, "Me*me", 0, &statstring("Me", 1, 5, 0x20)), Some("me"));
        w.event(&event(ev::SHOW_USER, "Pala*acct", 0, &statstring("Pala", 3, 99, 0x20 | 0x04 | (15 << 8))), Some("me"));
        w.event(&event(ev::JOIN, "plain", 0, b"PX2D"), Some("me"));
        w.flush(&tx);
        let Ok(Reply::Lobby(LobbyReply::Members(m))) = rx.try_recv() else { panic!("no member list") };
        assert_eq!(m.len(), 2, "the account itself is not a member");
        assert_eq!((m[0].character.as_str(), m[0].account.as_str(), m[0].class, m[0].level), ("Pala", "acct", Some(3), 99));
        assert!(m[0].hardcore() && m[0].expansion() && m[0].progression() == 15);
        assert!(members::title_key(&m[0]).is_some(), "a hardcore expansion character with 15 steps has a title");
        assert_eq!((m[1].class, m[1].account.as_str()), (None, "plain"));
        w.event(&event(ev::USER_FLAGS, "Pala*acct", 0x20, b""), None);
        w.event(&event(ev::LEAVE, "plain", 0, b""), None);
        w.flush(&tx);
        let Ok(Reply::Lobby(LobbyReply::Members(m))) = rx.try_recv() else { panic!("no update") };
        assert!(m.len() == 1 && m[0].squelched());
        w.flush(&tx);
        assert!(rx.try_recv().is_err(), "no change, no reply");
    }

    #[test]
    fn members_match_case_insensitively_across_events() {
        let mut w = LobbyWorker::default();
        let (tx, rx) = std::sync::mpsc::channel();
        w.event(&event(ev::CHANNEL, "", 0, b"Diablo II"), Some("MyAcct"));
        w.event(&event(ev::SHOW_USER, "myacct", 0, b"PX2D"), Some("MyAcct"));
        w.event(&event(ev::SHOW_USER, "Hero*MyAcct", 0, &statstring("Hero", 1, 10, 0x20)), Some("myacct"));
        w.event(&event(ev::SHOW_USER, "Pala*Acct", 0, &statstring("Pala", 3, 50, 0x20)), Some("MyAcct"));
        // Case-only update replaces rather than duplicating.
        w.event(&event(ev::JOIN, "pala*acct", 0, &statstring("Pala", 3, 51, 0x20)), Some("MyAcct"));
        w.event(&event(ev::USER_FLAGS, "PALA*ACCT", 0x20, b""), Some("MyAcct"));
        w.flush(&tx);
        let Ok(Reply::Lobby(LobbyReply::Members(m))) = rx.try_recv() else { panic!("no member list") };
        assert_eq!(m.len(), 1, "own entries excluded and case variants deduplicated");
        assert_eq!(m[0].level, 51);
        assert!(m[0].squelched());

        w.event(&event(ev::LEAVE, "Pala*ACCT", 0, b""), Some("MyAcct"));
        w.flush(&tx);
        let Ok(Reply::Lobby(LobbyReply::Members(m))) = rx.try_recv() else { panic!("no leave update") };
        assert!(m.is_empty(), "case-insensitive LEAVE must remove member");
    }
}
