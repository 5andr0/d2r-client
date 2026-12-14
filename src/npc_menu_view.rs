//! The open town NPC menu, seen from the game state: the rows of the original menu (`d2_gs::npc_menu`) for
//! the presenter, with the NPC's known identity from the monster registry (`monsters::MonsterRegistry`: monstats row
//! and localized class label, the `0xAC` unit the client already tracks). Nothing here sends anything.
//!
//! - Rows are the original table's entries of the NPC's class, in table order. Trade, Trade/Repair and Gamble are
//!   available ([`NpcMenuRow::available`]), and Talk for an NPC with a talk record once the host enables the talk path
//!   (`NpcMenuSession::enable_talk`); every other row is listed and unavailable.
//! - [`NpcMenuView::talk`]: the open Talk submenu and the line the NPC says (module [`talk`]: installed subtitle and
//!   voice file).
//! - Each row names its classic string id. The presenter resolves the text from the installed strings by that id
//!   (HYPOTHESIS: D2R keeps the classic numeric ids in its strings `id` field; check before drawing).
//! - A trailing Cancel row is the presenter's (HYPOTHESIS from the table count, module `npc_menu`); it closes the
//!   menu (`NpcMenuSession::cancel`).
//!
//! UNRESOLVED: the D2R HD menu layout, run-time entries, quest message rows.

use std::sync::Arc;

use d2_gs::monsters::ServerUnitId;
use d2_gs::npc_menu::talk::TalkState;
use d2_gs::npc_menu::{MenuEntry, NpcMenuSession};

pub mod talk;

use crate::item_sounds::npc_talk::NpcSpeech;
use crate::monsters::MonsterRegistry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NpcMenuRow {
    pub entry: MenuEntry,
    /// Classic string table id of the row text.
    pub string_id: u16,
    /// Offered and supported (Trade, Trade/Repair, Gamble); others are drawn unavailable.
    pub available: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NpcMenuView {
    pub npc: u32,
    /// monstats row
    pub class: u16,
    /// The NPC's localized class name from the monster registry; None: unknown, no title.
    pub title: Option<String>,
    /// `NpcMenuSession::opens`: a change is a new server interaction start.
    pub opened: u32,
    /// Revision of the interaction's Talk state, including a return to the main menu.
    pub talk_changes: u32,
    pub rows: Vec<NpcMenuRow>,
    pub revive_quote: Option<d2_gs::hirelings::HirelingDeath>,
    pub revive_waiting: bool,
    pub revive_ticket: Option<crate::wire::npc_rows::revive_request::ReviveTicket>,
    /// The open Talk submenu (drawn instead of the rows) and its said line; None: closed.
    pub talk: Option<talk::TalkView>,
    /// Incremented when a `C->S 0x30` close write
    /// returned `Ok(false)` or `Err`, keeping the interaction open so the presenter can recover.
    pub close_deferrals: u32,
    /// Akara's Reset Stat/Skill Points row, drawn before `rows[i]` (or last when `i == rows.len()`); None: not offered
    /// (`crate::wire::npc_rows::town_rows`).
    pub respec_at: Option<usize>,
    /// Cain's Identify Items price while The Search for Cain is unfinished; None: the plain row.
    pub identify_cost: Option<u32>,
}

/// The monstats row of a monster GUID the client tracks (the session's `class_of`).
pub fn class_of(registry: &MonsterRegistry) -> impl Fn(u32) -> Option<u16> + '_ {
    move |guid| registry.get(ServerUnitId(guid)).map(|u| u.class.class.0)
}

/// The localized class name of a tracked monster GUID.
pub fn title_of(registry: &MonsterRegistry) -> impl Fn(u32) -> Option<String> + '_ {
    move |guid| registry.get(ServerUnitId(guid)).and_then(|u| u.class.name.clone())
}

/// The open menu right now; None while closed.
pub fn build(session: &NpcMenuSession, title_of: impl Fn(u32) -> Option<String>, mode: NpcSpeech) -> Option<NpcMenuView> {
    let open = session.open()?;
    let rows = open.entries.iter().map(|&entry| NpcMenuRow { entry, string_id: entry.string_id(), available: session.available(entry) }).collect();
    // the installed lines are read only once a line is said
    let speaking = session.talk_open().is_some_and(|t| matches!(t.state, TalkState::Speaking(_)));
    let talk = talk::build(session, if speaking { talk::installed() } else { None }, mode);
    Some(NpcMenuView {
        npc: open.npc,
        class: open.class,
        title: title_of(open.npc),
        opened: session.opens(),
        talk_changes: session.talk_changes(),
        rows,
        revive_ticket: None,
        revive_quote: None,
        revive_waiting: false,
        talk,
        close_deferrals: 0,
        respec_at: None,
        identify_cost: None,
    })
}

/// One Arc per menu open and Talk submenu change.
#[derive(Default)]
pub struct NpcMenuViews {
    cache: Option<((u32, u32, u32), Arc<NpcMenuView>)>,
}

impl NpcMenuViews {
    pub fn publish(&mut self, session: &NpcMenuSession, title_of: impl Fn(u32) -> Option<String>, mode: NpcSpeech) -> Option<Arc<NpcMenuView>> {
        self.publish_with_deferrals(session, title_of, mode, 0)
    }

    pub fn publish_with_deferrals(
        &mut self,
        session: &NpcMenuSession,
        title_of: impl Fn(u32) -> Option<String>,
        mode: NpcSpeech,
        close_deferrals: u32,
    ) -> Option<Arc<NpcMenuView>> {
        if session.open().is_none() {
            self.cache = None;
            return None;
        }
        let key = (session.opens(), session.talk_changes(), close_deferrals);
        if let Some((cached, view)) = &self.cache
            && *cached == key
        {
            return Some(view.clone());
        }
        let mut view = build(session, title_of, mode)?;
        view.close_deferrals = close_deferrals;
        let view = Arc::new(view);
        self.cache = Some((key, view.clone()));
        Some(view)
    }
}

#[cfg(test)]
mod tests {
    //! Synthetic 0x27 with `npc_menu` table rows, placeholder GUIDs and a placeholder title.
    use super::*;
    use d2_gs::npc_menu::NpcInfo;

    #[test]
    fn rows_of_the_original_menu_with_store_rows_available() {
        let mut s = NpcMenuSession::new();
        let mut views = NpcMenuViews::default();
        let title = |g: u32| (g == 7).then(|| "Asheara".to_owned());
        assert!(views.publish(&s, title, NpcSpeech::default()).is_none());
        let info = NpcInfo { unit_type: 1, guid: 7, count: 0, messages: [(0, 0); 8] };
        s.on_npc_info(&info, |_| Some(252)).unwrap(); // Asheara: Talk, Hire, Trade
        let v = views.publish(&s, title, NpcSpeech::default()).unwrap();
        assert_eq!((v.npc, v.class, v.title.as_deref(), v.opened), (7, 252, Some("Asheara"), 1));
        let got: Vec<(MenuEntry, u16, bool)> = v.rows.iter().map(|r| (r.entry, r.string_id, r.available)).collect();
        assert_eq!(got, [(MenuEntry::Talk, 0x0D35, false), (MenuEntry::Hire, 0x0D45, false), (MenuEntry::Trade, 0x0D44, true)]);
        assert!(views.publish(&s, title, NpcSpeech::default()).is_some_and(|w| Arc::ptr_eq(&w, &v)));
        assert!(v.talk.is_none());
        s.cancel();
        assert!(views.publish(&s, title, NpcSpeech::default()).is_none());
    }

    #[test]
    fn a_talk_change_publishes_a_new_view() {
        use d2_gs::npc_menu::talk::{TalkFacts, TalkRow};
        let mut s = NpcMenuSession::new();
        let mut views = NpcMenuViews::default();
        s.enable_talk(true);
        let info = NpcInfo { unit_type: 1, guid: 8, count: 0, messages: [(0, 0); 8] };
        s.on_npc_info(&info, |_| Some(155)).unwrap(); // Warriv: Talk
        let menu = views.publish(&s, |_| None, NpcSpeech::AudioAndText).unwrap();
        assert_eq!(menu.rows.iter().map(|r| (r.entry, r.available)).collect::<Vec<_>>(), [(MenuEntry::Talk, true)]);
        s.talk(8).unwrap();
        let talk = views.publish(&s, |_| None, NpcSpeech::AudioAndText).unwrap();
        assert!(!Arc::ptr_eq(&menu, &talk));
        assert_eq!(talk.talk.as_ref().map(|t| t.rows.len()), Some(3), "Introduction, Gossip, Back");
        let none = |_: u8| -> Option<bool> { None };
        s.talk_choose(8, TalkRow::Gossip, 3, &TalkFacts { player_class: 0, quest_done: &none }).unwrap();
        let said = views.publish(&s, |_| None, NpcSpeech::AudioAndText).unwrap();
        assert!(said.talk.as_ref().is_some_and(|t| t.speech.is_some()));
        assert!(views.publish(&s, |_| None, NpcSpeech::AudioAndText).is_some_and(|w| Arc::ptr_eq(&w, &said)));
    }
}
