//! The game message line of a server 0x5A event (`d2_gs::d2gs_events::GameEvent`).
//!
//! The 40-byte event is encoded as
//! `{type, color, arg u32, arg type u8, name1[16], name2[16]}` (`GameEvent::Text`) and prints one line in `color`:
//!
//! | type | line (classic string ids; installed `ui.json` key) |
//! |---|---|
//! | 0x00 | name1 + 0xE37 `sysmsg1` |
//! | 0x01 | name1 + 0xE38 `sysmsg2` |
//! | 0x02 | nothing for the local player's own name; else 0xE3B `sysmsg3a` (name1, name2) or 0xE39 `sysmsg3` (name1) |
//! | 0x03 | 0xE3C `sysmsg4a` (name1, name2) or 0xE3A `sysmsg4` (name1) |
//! | 0x04 | name1 + 0xE3D `sysmsg5` |
//! | 0x05 | name1 + 0xE3E `sysmsg6` |
//! | 0x06 | kill: arg type 0 = player killer (name2): name1 + 0xE40 `sysmsg8` + name2; 1 = monster: with name2 the u16 of name2 is a superuniques row, name1 + 0xE40 + its name, else the monstats row `arg`, name1 + 0xE3F `sysmsg7` + its name; 2 = object; no killer: name1 + 0xE41 `sysmsg9` |
//! | 0x07 | party and relation text of the roster player `arg` (arg type 1..11, below); suppressed when the local player squelched that player |
//! | 0x08 | name1 + 0xFCC `strTradeBusy` |
//! | 0x09 | 0xFCF `strTradeTimeout` |
//! | 0x0A | name1 + 0x1026 `strTradeOtherBox`, or 0x1027 `strTradeBox` without a name |
//! | 0x0B | 0x69B `strGuildMasterKicked` (name1) |
//! | 0x0D | name1 + 0xE44 `sysmsg12` |
//! | 0x0F | 0xE43 `sysmsg11` (arg) |
//! | 0x10 | 0x2A38 `strHostileTimeout` |
//! | 0x11 | 0x2AFC `SOJSold` (arg) |
//! | 0x12 | 0x2AFD `DiabloWalksEarth` (the original also shakes the view and plays sound 0x1220: UNRESOLVED here) |
//! | others | nothing |
//!
//! Type 0x07 by arg type: 1 0x277A `Party1X` (name), 2 0x277B `Party2X`, 3 name + 0xFBA `Party3` (the original also
//! plays a cursor sound: UNRESOLVED here), 4 name + 0xFBB `Party4`, 5 name + 0xFBC, 6 name + 0xFBD, 7 name + 0xFBE,
//! 8 0xFBF `Party8` + name, 9 name + 0xFC0 `Party9`, 10 0x277C `Party10` (name), 11 0x277D `Party11`; the name is the
//! roster name of `arg` (empty when the roster does not hold it, as in the original).
//!
//! UNRESOLVED: the kill message's object branch (arg type 2: objects.txt `NameWideString`, and 0xC98 for object 11)
//! is not shown; the line is logged instead. The original's name field clamps (16 bytes) are kept by the decoder.

use d2_gs::d2gs_events::GameEvent;
use d2_gs::d2gs_messages::text;

use super::strings::{format, ClassicStrings};

/// The session facts the event text reads.
pub trait EventFacts {
    /// Local roster name for matching type 2 events.
    fn local_name(&self) -> Option<String>;
    /// The roster name of a player GUID.
    fn roster_name(&self, player: u32) -> Option<String>;
    /// Whether the local player squelched this roster player (relation flag 4).
    fn squelched(&self, player: u32) -> bool;
    /// The localized name of a monstats row (the server's class id).
    fn monster_name(&self, class: u32) -> Option<String>;
    /// The localized name of a superuniques row (`hcIdx`).
    fn superunique_name(&self, id: u16) -> Option<String>;
}

/// One event line with its colour index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventLine {
    pub text: String,
    pub color: u8,
    pub party: bool,
}

/// Why an event gives no line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoLine {
    /// The original prints nothing for this event.
    Silent,
    /// A string id the installed tables do not hold.
    MissingString(u16),
    /// A branch this port does not resolve (module note).
    Unresolved(&'static str),
}

/// The line of one 0x5A event (module note).
pub fn event_line(event: &GameEvent, strings: &ClassicStrings, facts: &dyn EventFacts) -> Result<EventLine, NoLine> {
    let GameEvent::Text { event_type, color, param, param_byte, .. } = event else {
        return Err(NoLine::Silent);
    };
    let name = |slot| event.name(slot).map_or_else(String::new, |n| text(n));
    let (name1, name2) = (name(0), name(1));
    let s = |id: u16| strings.get(id).ok_or(NoLine::MissingString(id));
    let line = |text: String| Ok(EventLine { text, color: *color, party: false });
    match *event_type {
        0x00 => line(name1 + s(0xE37)?),
        0x01 => line(name1 + s(0xE38)?),
        0x02 | 0x03 => {
            if *event_type == 0x02 && facts.local_name().is_some_and(|me| me == name1) {
                return Err(NoLine::Silent);
            }
            let (one, two) = if *event_type == 0x02 { (0xE39, 0xE3B) } else { (0xE3A, 0xE3C) };
            if name2.is_empty() { line(format(s(one)?, &[&name1])) } else { line(format(s(two)?, &[&name1, &name2])) }
        }
        0x04 => line(name1 + s(0xE3D)?),
        0x05 => line(name1 + s(0xE3E)?),
        0x0D => line(name1 + s(0xE44)?),
        0x06 => {
            let killer = match *param_byte {
                0 if !name2.is_empty() => Some((0xE40, name2.clone())),
                1 => match event.killer_superunique() {
                    Some(id) => Some((0xE40, facts.superunique_name(id).ok_or(NoLine::Unresolved("superunique name not installed"))?)),
                    None => Some((0xE3F, facts.monster_name(*param).ok_or(NoLine::Unresolved("monster name not installed"))?)),
                },
                2 => return Err(NoLine::Unresolved("kill by an object (objects.txt name)")),
                _ => None,
            };
            match killer {
                Some((fmt, who)) => line(name1 + s(fmt)? + &who),
                None => line(name1 + s(0xE41)?),
            }
        }
        0x07 => {
            let name = facts.roster_name(*param).unwrap_or_default();
            let text = match *param_byte {
                1 => format(s(0x277A)?, &[&name]),
                2 => format(s(0x277B)?, &[&name]),
                3 => name.clone() + s(0xFBA)?,
                4 => name.clone() + s(0xFBB)?,
                5 => name.clone() + s(0xFBC)?,
                6 => name.clone() + s(0xFBD)?,
                7 => name.clone() + s(0xFBE)?,
                8 => s(0xFBF)?.to_owned() + &name,
                9 => name.clone() + s(0xFC0)?,
                10 => format(s(0x277C)?, &[&name]),
                11 => format(s(0x277D)?, &[&name]),
                _ => String::new(),
            };
            if facts.squelched(*param) {
                return Err(NoLine::Silent);
            }
            Ok(EventLine { text, color: *color, party: true })
        }
        0x08 => line(name1 + s(0xFCC)?),
        0x09 => line(s(0xFCF)?.to_owned()),
        0x0A => {
            if name1.is_empty() { line(s(0x1027)?.to_owned()) } else { line(name1 + s(0x1026)?) }
        }
        0x0B => line(format(s(0x69B)?, &[&name1])),
        0x0F => line(format(s(0xE43)?, &[&param.to_string()])),
        0x10 => line(s(0x2A38)?.to_owned()),
        0x11 => line(format(s(0x2AFC)?, &[&param.to_string()])),
        0x12 => line(format(s(0x2AFD)?, &[])),
        _ => Err(NoLine::Silent),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::wire::strings::table;

    pub(crate) struct Fixed {
        pub me: Option<&'static str>,
        pub roster: Vec<(u32, &'static str)>,
        pub squelched: Vec<u32>,
        pub monsters: Vec<(u32, &'static str)>,
    }

    impl EventFacts for Fixed {
        fn local_name(&self) -> Option<String> {
            self.me.map(str::to_owned)
        }
        fn roster_name(&self, player: u32) -> Option<String> {
            self.roster.iter().find(|(p, _)| *p == player).map(|(_, n)| n.to_string())
        }
        fn squelched(&self, player: u32) -> bool {
            self.squelched.contains(&player)
        }
        fn monster_name(&self, class: u32) -> Option<String> {
            self.monsters.iter().find(|(c, _)| *c == class).map(|(_, n)| n.to_string())
        }
        fn superunique_name(&self, _: u16) -> Option<String> {
            Some("Captain Bramble".into())
        }
    }

    pub(crate) fn synthetic_strings() -> ClassicStrings {
        // Keep the classic ids and keys, with distinct text for each row so a wrong lookup is visible.
        table(&[
            (3639, "sysmsg1", " missed the last check-in."),
            (3641, "sysmsg3", "%s reached the outpost. The watch's bell rang."),
            (3642, "sysmsg4", "%s left the outpost. The watch's bell fell silent."),
            (3643, "sysmsg3a", "%s(%s) reached the outpost. The watch's bell rang."),
            (3647, "sysmsg7", " fell prey to "),
            (3648, "sysmsg8", " lost a duel to "),
            (3649, "sysmsg9", " fell in battle."),
            (4026, "Party3", " challenged you to a duel."),
            (4031, "Party8", "Your new teammate is "),
            (10106, "Party1X", "%s lets you recover their gear."),
            (10808, "strHostileTimeout", "Wait for the bell before issuing another challenge."),
            (11004, "SOJSold", "%d tokens sold at the outpost"),
        ])
    }

    fn event(t: u8, color: u8, param: u32, param_byte: u8, n1: &str, n2: &[u8]) -> GameEvent {
        let mut text = [0u8; 32];
        text[..n1.len()].copy_from_slice(n1.as_bytes());
        text[16..16 + n2.len()].copy_from_slice(n2);
        GameEvent::Text { event_type: t, color, param, param_byte, text }
    }

    #[test]
    fn every_branch_reads_its_string() {
        let s = synthetic_strings();
        let f = Fixed { me: Some("Me"), roster: vec![(7, "Bob")], squelched: vec![9], monsters: vec![(459, "Bog Moth")] };
        let t = |e: GameEvent| event_line(&e, &s, &f).map(|l| l.text);
        assert_eq!(t(event(0, 4, 0, 0, "Al", b"")), Ok("Al missed the last check-in.".into()));
        assert_eq!(t(event(2, 4, 0, 0, "Al", b"")), Ok("Al reached the outpost. The watch's bell rang.".into()));
        assert_eq!(t(event(2, 4, 0, 0, "Al", b"acc")), Ok("Al(acc) reached the outpost. The watch's bell rang.".into()));
        assert_eq!(t(event(2, 4, 0, 0, "Me", b"")), Err(NoLine::Silent));
        assert_eq!(t(event(3, 4, 0, 0, "Al", b"")), Ok("Al left the outpost. The watch's bell fell silent.".into()));
        assert_eq!(t(event(6, 4, 459, 1, "Al", b"")), Ok("Al fell prey to Bog Moth".into()));
        assert_eq!(t(event(6, 4, 0, 0, "Al", b"Bob")), Ok("Al lost a duel to Bob".into()));
        assert_eq!(t(event(6, 4, 0, 3, "Al", b"")), Ok("Al fell in battle.".into()));
        assert_eq!(t(event(6, 4, 1, 1, "Al", b"")), Err(NoLine::Unresolved("monster name not installed")));
        assert_eq!(t(event(6, 4, 3, 1, "Al", &[2, 0])), Ok("Al lost a duel to Captain Bramble".into()));
        assert_eq!(t(event(7, 4, 7, 3, "", b"")), Ok("Bob challenged you to a duel.".into()));
        assert_eq!(t(event(7, 4, 7, 8, "", b"")), Ok("Your new teammate is Bob".into()));
        assert_eq!(t(event(7, 4, 7, 1, "", b"")), Ok("Bob lets you recover their gear.".into()));
        assert_eq!(t(event(7, 4, 9, 3, "", b"")), Err(NoLine::Silent));
        assert_eq!(t(event(0x10, 4, 0, 0, "", b"")), Ok("Wait for the bell before issuing another challenge.".into()));
        assert_eq!(t(event(0x11, 4, 12, 0, "", b"")), Ok("12 tokens sold at the outpost".into()));
        assert_eq!(t(event(0x05, 4, 0, 0, "Al", b"")), Err(NoLine::MissingString(0xE3E)));
        assert_eq!(t(event(0x0E, 4, 0, 0, "Al", b"")), Err(NoLine::Silent));
        assert_eq!(t(event(6, 4, 11, 2, "Al", b"")), Err(NoLine::Unresolved("kill by an object (objects.txt name)")));
    }
}
