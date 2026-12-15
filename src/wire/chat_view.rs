//! The game message log (0x5A event text, 0x26 chat) and the overhead texts (0x26 type 5, 0x76).
//!
//! 0x26 by chat type (the message is the frame's text; `name` is the 16-byte sender name):
//!
//! | type | line |
//! |---|---|
//! | 4 | the message, in the message colour |
//! | 6 | 0xE4A `strwhisperworked` (name, message), colour codes removed, colour 2 |
//! | 2 | whisper: name + 0xE46 `chatmsg1` + message (a name of 15+ bytes: the message only), colour 2 |
//! | 1 | name with the colour prefix 4, then 0xFD0 `SysmsgPlayer1` + message with the colour prefix 0, in the message colour (a name of 15+ bytes: the message only) |
//! | 5 | overhead text on the sender unit (no log line) |
//! | 7 | the original opens a scroll text window: UNRESOLVED here (noted, no line) |
//!
//! Colour prefixes consist of string 0xF9A and a digit before non-empty text.
//!
//! Overhead text
//! - A type 5 text replaces the unit's text; an EMPTY type 5 text clears it.
//! - A single show-type 3 message in 0x27 places the resolved string (id 1..0xFFFE) on the monster.
//! - Text lasts `min(bytes, 254) * 8 + 125` frames at an assumed 25 Hz (`OVERHEAD_FRAME_MS`).
//!   `Overhead::until_ms` holds the deadline. D2R timing remains unconfirmed.
//! - The draw (the presentation host's; classic 800x600 pixels, the HD placement is a HYPOTHESIS): font 13 (the
//!   in-game chat font), word-wrapped at 180 px (`OVERHEAD_WRAP_PX`), 50 px above the unit's screen point
//!   (`OVERHEAD_LIFT_PX`), centred, 15 px per line (`OVERHEAD_LINE_PX`) plus 3, drawn only while the point is on
//!   screen (y inside, x within 100 px of the sides).
//!
//! Filter ignored names and squelched player senders (unit type 0). The 1.14d client drops a 0x26 whose sender unit
//! type is 0 when the local player holds relation flag 4 (SQUELCH) toward the sender GUID; hostility and the reverse
//! direction do not filter (public client reconstruction, `TEXT_ProcessChatMessage` and its roster check). Mute
//! (flag 2) is applied by the server only. The ignore list starts empty.
//! Type 1 chat uses the name form for named senders. Whether unit type affects formatting is unknown.

use d2_gs::d2gs_events::GameEvent;
use d2_gs::d2gs_messages::{s2c, text, ServerMessage};
use d2_gs::party_roster::relation;

use super::event_text::{event_line, EventFacts, NoLine};
use super::strings::{format, ClassicStrings};
use super::Facts;

#[cfg(feature = "world")]
pub mod overhead_receipts;
#[cfg(feature = "world")]
use overhead_receipts::OverheadChange;

/// Lines kept (oldest dropped first).
pub const MAX_LINES: usize = 100;
/// Unresolved notes kept for diagnostics.
pub const MAX_NOTES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// 0x5A system event text.
    Event,
    /// Party message (0x5A type 7).
    Party,
    /// 0x26 overhead chat (types 1 and 4).
    Chat,
    /// 0x26 whispers (types 2 and 6).
    Whisper,
}

/// One log line: the text (it may hold colour escapes, `ÿc<digit>`) in the base colour index `color`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageLine {
    pub text: String,
    pub color: u8,
    pub kind: LineKind,
    pub at_ms: u64,
    /// The line's number in this session (1, 2, ...): the window keys its display time on it.
    pub seq: u64,
}

/// An overhead text the server put on a unit (0x26 type 5, 0x27) until it expires (`until_ms`), 0x76 clears it or
/// the unit leaves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overhead {
    pub unit_type: u8,
    pub unit_id: u32,
    pub text: String,
    pub at_ms: u64,
    /// The original's expire frame in ms (module notes).
    pub until_ms: u64,
}

/// One overhead frame of the 1.14d client (25 frames a second; module notes).
pub const OVERHEAD_FRAME_MS: u64 = 40;
/// The classic overhead draw (module notes; 800x600 pixels).
pub const OVERHEAD_WRAP_PX: u32 = 180;
pub const OVERHEAD_LIFT_PX: u32 = 50;
pub const OVERHEAD_LINE_PX: u32 = 15;
/// The 0x27 show type that puts the message overhead.
pub const PRESET_OVERHEAD_SHOW: u8 = 3;

/// Overhead display duration in milliseconds.
pub fn overhead_duration_ms(text: &str) -> u64 {
    (text.len().min(254) as u64 * 8 + 125) * OVERHEAD_FRAME_MS
}

#[derive(Default)]
pub struct MessageLog {
    lines: Vec<MessageLine>,
    overhead: Vec<Overhead>,
    #[cfg(feature = "world")]
    overhead_change: Option<OverheadChange>,
    /// Names whose chat is dropped (the original's ignore list).
    pub ignored: Vec<String>,
    /// Sender name of the most recent incoming whisper (`0x26` type 2) for `/r` reply.
    last_whisper_from: Option<String>,
    /// Messages this port could not turn into a line (missing string, unresolved branch).
    pub notes: Vec<String>,
    strings: Option<ClassicStrings>,
    printed: u64,
}

/// The session facts the event text reads (`event_text::EventFacts`) over a `ClientWorld`.
struct WorldFacts<'a>(&'a Facts<'a>);

impl EventFacts for WorldFacts<'_> {
    fn local_name(&self) -> Option<String> {
        let party = &self.0.world.party;
        party.local().and_then(|me| party.member(me)).map(|m| m.name)
    }
    fn roster_name(&self, player: u32) -> Option<String> {
        self.0.world.party.member(player).map(|m| m.name)
    }
    fn squelched(&self, player: u32) -> bool {
        let party = &self.0.world.party;
        party.local().and_then(|me| party.flags(me, player)).is_some_and(|f| f & relation::SQUELCH != 0)
    }
    fn monster_name(&self, class: u32) -> Option<String> {
        self.0.world.monsters.catalog()?.resolve_wire(class).ok()?.name.clone()
    }
    fn superunique_name(&self, id: u16) -> Option<String> {
        self.0.world.monsters.catalog()?.superunique(id)?.name.clone()
    }
}

/// Remove `ÿc<x>` colour escapes.
pub fn strip_colors(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == 'ÿ' && chars.peek() == Some(&'c') {
            chars.next();
            chars.next();
            continue;
        }
        out.push(c);
    }
    out
}

impl MessageLog {
    /// A log reading these string tables instead of the installed ones (tests).
    #[cfg(test)]
    pub fn with_strings(strings: ClassicStrings) -> Self {
        Self { strings: Some(strings), ..Self::default() }
    }

    fn strings(&self) -> &ClassicStrings {
        self.strings.as_ref().unwrap_or_else(|| ClassicStrings::installed())
    }

    pub fn lines(&self) -> &[MessageLine] {
        &self.lines
    }

    /// Sender of the most recent incoming whisper (`0x26` type 2), for `/r` reply.
    pub fn last_whisper_from(&self) -> Option<&str> {
        self.last_whisper_from.as_deref()
    }

    pub fn overhead(&self) -> Vec<Overhead> {
        self.overhead.clone()
    }

    fn push(&mut self, text: String, color: u8, kind: LineKind, at_ms: u64) {
        if self.lines.len() == MAX_LINES {
            self.lines.remove(0);
        }
        self.printed += 1;
        self.lines.push(MessageLine { text, color, kind, at_ms, seq: self.printed });
    }

    /// Append a local UI notice line (e.g. Horadric Cube invalid-recipe / full-cube feedback)
    /// into the in-game message log so players see immediate feedback alongside the hero voice cue.
    pub fn push_local_notice(&mut self, text: impl Into<String>, color: u8, at_ms: u64) {
        self.push(text.into(), color, LineKind::Event, at_ms);
    }

    /// ui: a local [Game] channel speech line (`crate::hero_speech`: "<name> says: <line>").
    pub fn push_local_speech(&mut self, text: impl Into<String>, color: u8, at_ms: u64) {
        self.push(text.into(), color, LineKind::Chat, at_ms);
    }

    fn note(&mut self, note: String) {
        if self.notes.len() < MAX_NOTES {
            self.notes.push(note);
        }
    }

    /// A 0x5A or 0x26 / 0x76 message; true when the view changed.
    pub fn on_message(&mut self, message: &ServerMessage, facts: &Facts<'_>) -> bool {
        match message {
            ServerMessage::GameEvent(event) => self.on_event(event, facts),
            ServerMessage::Chat(chat) => self.on_chat(chat, facts),
            ServerMessage::PlayerInProximity(m) => self.on_removed(m.unit_type, m.unit_id),
            _ => false,
        }
    }

    fn on_event(&mut self, event: &s2c::GameEvent, facts: &Facts<'_>) -> bool {
        let parsed = GameEvent::parse(event);
        match event_line(&parsed, self.strings(), &WorldFacts(facts)) {
            Ok(line) => {
                let kind = if line.party { LineKind::Party } else { LineKind::Event };
                self.push(line.text, line.color, kind, facts.now_ms);
                true
            }
            Err(NoLine::Silent) => false,
            Err(why) => {
                self.note(format!("0x5a type 0x{:02x}: {why:?}", event.event_type));
                false
            }
        }
    }

    /// The local player's confirmed SQUELCH toward `player` (the 1.14d unit-type-0 chat filter).
    fn squelched(facts: &Facts<'_>, player: u32) -> bool {
        WorldFacts(facts).squelched(player)
    }

    fn on_chat(&mut self, chat: &s2c::Chat, facts: &Facts<'_>) -> bool {
        if chat.unit_type == 0 && Self::squelched(facts, chat.unit_id) {
            return false;
        }
        // Resolve ordinary player chat by character name only for unit type 2 with GUID zero.
        if chat.chat_type == 1
            && chat.unit_type == 2
            && chat.unit_id == 0
            && !chat.name.eq_ignore_ascii_case(facts.world.character().as_bytes())
            && facts.world.party.confirmed_chat_squelch(&chat.name)
        {
            return false;
        }
        let roster = (chat.unit_type == 0).then(|| facts.world.party.member(chat.unit_id)).flatten();
        let name = roster.map(|m| m.name).unwrap_or_else(|| text(&chat.name));
        if !name.is_empty() && self.ignored.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            return false;
        }
        let message = text(&chat.message);
        let short = name.len() < 15;
        let now = facts.now_ms;
        let s = |id: u16| self.strings().get(id).map(str::to_owned);
        let missing = |log: &mut Self, id: u16| {
            log.note(format!("0x26 type {}: string 0x{id:x} not installed", chat.chat_type));
            false
        };
        match chat.chat_type {
            4 => {
                self.push(message, chat.message_color, LineKind::Chat, now);
                true
            }
            6 => {
                let Some(t) = s(0xE4A) else { return missing(self, 0xE4A) };
                self.push(strip_colors(&format(&t, &[&name, &message])), 2, LineKind::Whisper, now);
                true
            }
            2 => {
                let clean = strip_colors(&name);
                let trimmed = clean.trim();
                let sender = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                let line = if short {
                    let Some(t) = s(0xE46) else { return missing(self, 0xE46) };
                    name + &t + &message
                } else {
                    message
                };
                if let Some(sender) = sender {
                    self.last_whisper_from = Some(sender);
                }
                self.push(line, 2, LineKind::Whisper, now);
                true
            }
            1 => {
                let line = if short && !name.is_empty() {
                    let (Some(escape), Some(sep)) = (s(0xF9A), s(0xFD0)) else { return missing(self, 0xF9A) };
                    format!("{escape}4{name}{escape}0{sep}{message}")
                } else {
                    message
                };
                self.push(line, chat.message_color, LineKind::Chat, now);
                true
            }
            5 => {
                // Object hover text is a decimal string id (3683 + shrine code).
                // Draw only ids in 1..=0xFFFE that resolve in the string table.
                let message = if chat.unit_type == 2 && super::unit_overlay_visual::object_overhead_on() {
                    match message.trim().parse::<u16>().ok().filter(|id| (1..=0xFFFE).contains(id)) {
                        Some(id) => match s(id) {
                            Some(t) => t,
                            None => return missing(self, id),
                        },
                        None if message.is_empty() => message,
                        None => {
                            self.note(format!("0x26 type 5 object hover text {message:?} is not a string id"));
                            return false;
                        }
                    }
                } else {
                    message
                };
                #[cfg(feature = "world")]
                let show = !message.is_empty();
                let changed = self.set_overhead(chat.unit_type, chat.unit_id, message, now);
                #[cfg(feature = "world")]
                if show {
                    self.overhead_change = Some(OverheadChange::Show);
                }
                changed
            }
            7 => {
                self.note("0x26 type 7: scroll text window (unresolved)".into());
                false
            }
            other => {
                self.note(format!("0x26 type {other}: no 1.14d receiver branch"));
                false
            }
        }
    }

    /// Replace the unit’s overhead text or clear it for an empty message.
    fn set_overhead(&mut self, unit_type: u8, unit_id: u32, text: String, now: u64) -> bool {
        let had = self.on_removed(unit_type, unit_id);
        self.overhead.retain(|o| o.until_ms > now);
        if text.is_empty() {
            return had;
        }
        let until_ms = now + overhead_duration_ms(&text);
        self.overhead.push(Overhead { unit_type, unit_id, text, at_ms: now, until_ms });
        true
    }

    /// 0x27 on a known monster (module notes): one message of show type 3 goes overhead. True when the view changed.
    pub fn on_preset_talk(&mut self, info: &s2c::NpcInfo, facts: &Facts<'_>) -> bool {
        let one = (info.count == 1).then(|| info.entries.first()).flatten();
        let Some(entry) = one.filter(|e| e.menu == PRESET_OVERHEAD_SHOW) else { return false };
        if info.unit_type != 1 || facts.world.monsters.get(d2_gs::monsters::ServerUnitId(info.unit_id)).is_none() {
            return false;
        }
        let Some(text) = self.strings().get(entry.string_id).map(str::to_owned) else {
            self.note(format!("0x27 overhead string 0x{:04x} not installed", entry.string_id));
            return false;
        };
        self.set_overhead(info.unit_type, info.unit_id, text, facts.now_ms)
    }

    /// A unit left (0x0A) or the server cleared its overhead text (0x76).
    pub fn on_removed(&mut self, unit_type: u8, unit_id: u32) -> bool {
        #[cfg(feature = "world")]
        {
            // A preset line supersedes the shared log slot without becoming an ordinary show.
            self.overhead_change = Some(OverheadChange::Retire(unit_type, unit_id));
        }
        let before = self.overhead.len();
        self.overhead.retain(|o| (o.unit_type, o.unit_id) != (unit_type, unit_id));
        self.overhead.len() != before
    }

    /// A new act (0x03): every unit is gone.
    pub fn reset_act(&mut self) {
        self.overhead.clear();
        #[cfg(feature = "world")]
        {
            self.overhead_change = Some(OverheadChange::Reset);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::strings::table;
    use crate::world::ClientWorld;

    fn chat(t: u8, unit_type: u8, name: &str, message: &str) -> ServerMessage {
        ServerMessage::Chat(s2c::Chat {
            chat_type: t,
            language: 0,
            unit_type,
            unit_id: 5,
            message_color: 0,
            name_color: 0,
            name: name.as_bytes().to_vec(),
            message: message.as_bytes().to_vec(),
        })
    }

    #[test]
    fn object_hover_text_resolves_the_shrine_string_id() {
        let world = ClientWorld::new("Sage");
        let facts = Facts { world: &world, now_ms: 1000 };
        let mut log = MessageLog::with_strings(table(&[(3684, "ShrMsg1", "You feel refreshed.")]));
        // Refilling Shrine uses code 1, so its string id is 3684.
        assert!(log.on_message(&chat(5, 2, "", "3684"), &facts));
        assert_eq!(log.overhead().len(), 1);
        assert_eq!(log.overhead()[0].text, "You feel refreshed.");
        assert_eq!(log.overhead()[0].unit_type, 2);
        // An id the table lacks, or a text that is no id, draws nothing (classic).
        assert!(!log.on_message(&chat(5, 2, "", "3690"), &facts));
        assert!(!log.on_message(&chat(5, 2, "", "hello"), &facts));
        assert_eq!(log.overhead()[0].text, "You feel refreshed.");
    }

    #[test]
    fn wire_overhead_text_lasts_and_clears_as_the_original() {
        let world = ClientWorld::new("Sage");
        let facts = Facts { world: &world, now_ms: 1000 };
        let mut log = MessageLog::with_strings(table(&[(0x1234, "npcline", "Hello")]));
        // min(bytes, 254) * 8 + 125 frames of 40 ms.
        assert_eq!(overhead_duration_ms(""), 5000);
        assert_eq!(overhead_duration_ms("abcd"), (32 + 125) * 40);
        assert_eq!(overhead_duration_ms(&"x".repeat(400)), (254 * 8 + 125) * 40);
        assert!(log.on_message(&chat(5, 0, "Bob", "look"), &facts));
        assert_eq!(log.overhead()[0].until_ms, 1000 + (4 * 8 + 125) * 40);
        // An empty type 5 text clears the unit's text; a second empty one changes nothing.
        assert!(log.on_message(&chat(5, 0, "Bob", ""), &facts));
        assert!(log.overhead().is_empty());
        assert!(!log.on_message(&chat(5, 0, "Bob", ""), &facts));
        // 0x27: one show-type-3 message on a monster the client does not know puts nothing overhead.
        let info = |count, menu| s2c::NpcInfo {
            unit_type: 1,
            unit_id: 5,
            count,
            padding: 0,
            entries: vec![s2c::NpcMenuEntry { menu, padding: 0, string_id: 0x1234 }; 8],
        };
        assert!(!log.on_preset_talk(&info(1, PRESET_OVERHEAD_SHOW), &facts));
        assert!(!log.on_preset_talk(&info(2, PRESET_OVERHEAD_SHOW), &facts) && !log.on_preset_talk(&info(1, 0), &facts));
        assert!(log.overhead().is_empty());
    }

    #[test]
    fn chat_types_follow_the_receiver() {
        let world = ClientWorld::new("Sage");
        let facts = Facts { world: &world, now_ms: 9 };
        let mut log = MessageLog::with_strings(table(&[
            (3654, "chatmsg1", " whispers: "),
            (3658, "strwhisperworked", "ÿc0You whispered to ÿc1%sÿc0: %s"),
            (3994, "colorcode", "ÿc"),
            (4048, "SysmsgPlayer1", ": "),
        ]));
        assert!(log.on_message(&chat(1, 0, "Bob", "hi"), &facts));
        assert!(log.on_message(&chat(2, 0, "Bob", "psst"), &facts));
        assert!(log.on_message(&chat(6, 0, "Bob", "ok"), &facts));
        assert!(log.on_message(&chat(4, 2, "", "Stay awhile"), &facts));
        assert!(log.on_message(&chat(5, 1, "", "Help!"), &facts));
        assert!(!log.on_message(&chat(7, 1, "", "scroll"), &facts));
        let texts: Vec<_> = log.lines().iter().map(|l| (l.text.as_str(), l.color)).collect();
        assert_eq!(texts, [("ÿc4Bobÿc0: hi", 0), ("Bob whispers: psst", 2), ("You whispered to Bob: ok", 2), ("Stay awhile", 0)]);
        assert_eq!(log.overhead().len(), 1);
        assert!(log.on_message(&ServerMessage::PlayerInProximity(s2c::PlayerInProximity { unit_type: 1, unit_id: 5 }), &facts));
        assert!(log.overhead().is_empty());
        log.ignored.push("bob".into());
        assert!(!log.on_message(&chat(1, 0, "Bob", "hi"), &facts));
        assert_eq!(log.notes.len(), 1);
    }

    #[test]
    fn incoming_chat_mixed_color_codes_reach_log_and_overhead() {
        const BODY: &str = "ÿc1Emberÿc0 and |cFF36A9C4ice|r on stone";
        let world = ClientWorld::new("Wren");
        let facts = Facts { world: &world, now_ms: 50 };
        let mut wire = crate::wire::Wire::new();
        wire.log = MessageLog::with_strings(table(&[
            (0xE46, "chatmsg1", " writes: "),
            (0xE4A, "strwhisperworked", "To ÿc4%sÿc0 > %s"),
            (0xF9A, "colorcode", "ÿc"),
            (0xFD0, "SysmsgPlayer1", " > "),
        ]));

        for (kind, unit_type, id) in [(1, 2, 0), (2, 2, 0), (5, 0, 37u32), (6, 2, 0)] {
            let mut frame = vec![0x26, kind, 0, unit_type];
            frame.extend(id.to_le_bytes());
            frame.extend([3, 0]); // message and name colours
            frame.extend(b"Finch\0");
            frame.extend(BODY.as_bytes());
            frame.push(0);
            wire.on_frame(&frame, &facts);
            assert_eq!(wire.refused, 0, "0x26 type {kind}");
        }

        let view = wire.publish();
        let lines = &view.lines;
        assert_eq!(lines.len(), 3);
        assert_eq!((lines[0].kind, lines[0].color), (LineKind::Chat, 3));
        assert_eq!(lines[0].text, format!("ÿc4Finchÿc0 > {BODY}"));
        assert_eq!((lines[1].kind, lines[1].color), (LineKind::Whisper, 2));
        assert_eq!(lines[1].text, format!("Finch writes: {BODY}"));
        // Type 6 strips classic codes from both template and body. Whether it should
        // also strip PvPGN colours and resets is unresolved. Record current behaviour.
        assert_eq!((lines[2].kind, lines[2].color), (LineKind::Whisper, 2));
        assert_eq!(lines[2].text, "To Finch > Ember and |cFF36A9C4ice|r on stone");

        let overhead = &view.overhead;
        assert_eq!(overhead.len(), 1);
        assert_eq!((overhead[0].unit_type, overhead[0].unit_id), (0, 37));
        assert_eq!(overhead[0].text, BODY);
    }

    // Staged with chat_view.rs. Keep the real roster decoder and ordered relation reducer in this test.
    fn admit(world: &mut ClientWorld, id: u32, name: &str) {
        admit_bytes(world, id, name.as_bytes());
    }

    fn admit_bytes(world: &mut ClientWorld, id: u32, name: &[u8]) {
        let mut frame = [0; 36];
        frame[0] = 0x5b;
        frame[1] = 36;
        frame[3..7].copy_from_slice(&id.to_le_bytes());
        frame[8..8 + name.len()].copy_from_slice(name);
        frame[0x18] = 30;
        frame[0x1a..0x1c].copy_from_slice(&u16::MAX.to_le_bytes());
        apply_roster(world, &frame);
    }

    fn apply_roster(world: &mut ClientWorld, frame: &[u8]) {
        let packet = d2_gs::party_roster::parse(frame).expect("valid roster frame");
        world.party.apply(&packet);
    }

    fn attributed_chat(kind: u8, unit_type: u8, id: u32, name: &str) -> ServerMessage {
        let mut frame = vec![0x26, kind, 0, unit_type];
        frame.extend(id.to_le_bytes());
        frame.extend([0, 0]);
        frame.extend(name.as_bytes());
        frame.extend(b"\0line\0");
        ServerMessage::decode(&frame).expect("valid 0x26 chat frame")
    }

    fn deliver(log: &mut MessageLog, world: &ClientWorld, message: &ServerMessage) -> bool {
        log.on_message(message, &Facts { world, now_ms: 50 })
    }

    fn squelch_log() -> MessageLog {
        MessageLog::with_strings(table(&[
            (0xE46, "chatmsg1", " whispers: "),
            (0xE4A, "strwhisperworked", "You whispered to %s: %s"),
            (0xF9A, "colorcode", "ÿc"),
            (0xFD0, "SysmsgPlayer1", ": "),
        ]))
    }

    #[test]
    fn ordinary_chat_uses_only_confirmed_outgoing_squelch() {
        use d2_gs::party_roster::{RelationKind, RelationRequests};
        let mut world = ClientWorld::new("Local");
        world.party.set_local(1);
        admit(&mut world, 1, "Local");
        admit(&mut world, 2, "Peer");
        let frame = attributed_chat(1, 2, 0, "pEeR");
        let mut log = squelch_log();
        // Reverse Squelch and the outgoing Ignore bit do not mute this peer locally.
        apply_roster(&mut world, &[0x8c, 2, 0, 0, 0, 1, 0, 0, 0, 4, 0]);
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 2, 0]);
        assert!(deliver(&mut log, &world, &frame));
        let mut requests = RelationRequests::default();
        let request = requests.request(&world.party, RelationKind::Squelch, 2, true, true).unwrap();
        assert_eq!(request.encode(), [0x5d, 3, 1, 2, 0, 0, 0]);
        assert!(deliver(&mut log, &world, &frame));

        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 6, 0]);
        assert!(!deliver(&mut log, &world, &frame));
        // A later 0x75 clears flag 4 and reinstates the next message only.
        apply_roster(&mut world, &[0x75, 2, 0, 0, 0, 255, 255, 30, 0, 2, 0, 0, 0]);
        assert!(deliver(&mut log, &world, &frame));
        assert_eq!(log.lines().iter().map(|line| line.seq).collect::<Vec<_>>(), [1, 2, 3]);
        apply_roster(&mut world, &[0x75, 2, 0, 0, 0, 255, 255, 30, 0, 4, 0, 0, 0]);
        assert!(!deliver(&mut log, &world, &frame));
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0]);
        assert!(deliver(&mut log, &world, &frame));
    }

    #[test]
    fn ordinary_chat_squelch_tracks_current_roster_identity() {
        let mut world = ClientWorld::new("Local");
        admit(&mut world, 2, "Peer");
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 4, 0]);
        let mut log = squelch_log();
        let peer = attributed_chat(1, 2, 0, "Peer");
        assert!(deliver(&mut log, &world, &peer)); // No confirmed local GUID.
        world.party.set_local(1);
        admit(&mut world, 1, "Local");
        assert!(!deliver(&mut log, &world, &peer));
        assert!(deliver(&mut log, &world, &attributed_chat(1, 2, 0, "PeerSuffix")));
        admit(&mut world, 3, "PEER");
        assert!(deliver(&mut log, &world, &peer)); // Ambiguous names cannot mute either player.
        apply_roster(&mut world, &[0x5c, 3, 0, 0, 0]);
        assert!(!deliver(&mut log, &world, &peer));
        apply_roster(&mut world, &[0x5c, 2, 0, 0, 0]);
        assert!(deliver(&mut log, &world, &peer));
        admit(&mut world, 2, "Replacement");
        admit(&mut world, 3, "Peer");
        assert_eq!(world.party.flags(1, 2), None);
        assert!(deliver(&mut log, &world, &attributed_chat(1, 2, 0, "Replacement")));
        assert!(deliver(&mut log, &world, &peer));
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 3, 0, 0, 0, 4, 0]);
        assert!(!deliver(&mut log, &world, &peer));
    }

    #[test]
    fn ordinary_chat_requires_a_fresh_confirmation_after_id_reuse() {
        let mut world = ClientWorld::new("Local");
        world.party.set_local(1);
        admit(&mut world, 1, "Local");
        admit(&mut world, 2, "Peer");
        let squelch = [0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 4, 0];
        apply_roster(&mut world, &squelch);
        let mut log = squelch_log();
        let peer = attributed_chat(1, 2, 0, "Peer");
        let replacement = attributed_chat(1, 2, 0, "Replacement");

        admit(&mut world, 2, "PEER");
        assert!(!deliver(&mut log, &world, &peer));
        admit(&mut world, 2, "Replacement");
        assert!(deliver(&mut log, &world, &replacement));
        apply_roster(&mut world, &squelch);
        assert!(!deliver(&mut log, &world, &replacement));

        apply_roster(&mut world, &[0x5c, 2, 0, 0, 0]);
        apply_roster(&mut world, &squelch);
        assert!(deliver(&mut log, &world, &replacement));
        admit(&mut world, 2, "Replacement");
        assert!(deliver(&mut log, &world, &replacement));
        apply_roster(&mut world, &[0x75, 2, 0, 0, 0, 255, 255, 30, 0, 4, 0, 0, 0]);
        assert!(!deliver(&mut log, &world, &replacement));

        apply_roster(&mut world, &[0x5c, 1, 0, 0, 0]);
        apply_roster(&mut world, &squelch);
        assert!(deliver(&mut log, &world, &replacement));
        admit(&mut world, 1, "Local");
        assert!(deliver(&mut log, &world, &replacement));
        apply_roster(&mut world, &squelch);
        assert!(!deliver(&mut log, &world, &replacement));

        let mut rejoined = ClientWorld::new("Local");
        rejoined.party.set_local(1);
        admit(&mut rejoined, 1, "Local");
        admit(&mut rejoined, 2, "Replacement");
        assert!(deliver(&mut log, &rejoined, &replacement));
    }

    #[test]
    fn ordinary_chat_matches_sender_bytes_before_display_decoding() {
        let mut world = ClientWorld::new("Local");
        world.party.set_local(1);
        admit(&mut world, 1, "Local");
        admit_bytes(&mut world, 2, &[0xff]);
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 4, 0]);
        let mut log = squelch_log();
        assert!(deliver(&mut log, &world, &attributed_chat(1, 2, 0, "\u{fffd}")));

        let ServerMessage::Chat(mut raw) = attributed_chat(1, 2, 0, "Peer") else { unreachable!() };
        raw.name = vec![0xff];
        assert!(!deliver(&mut log, &world, &ServerMessage::Chat(raw)));
    }

    #[test]
    fn ordinary_chat_squelch_preserves_local_system_and_other_subtypes() {
        let mut world = ClientWorld::new("Local");
        world.party.set_local(1);
        admit(&mut world, 1, "Local");
        admit(&mut world, 2, "Peer");
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 1, 0, 0, 0, 4, 0]);
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 4, 0]);
        let mut log = squelch_log();
        for (kind, unit_type, id, name) in [
            (1, 2, 0, "Local"), (1, 2, 0, ""), (4, 0, 0, ""),
            (4, 2, 0, "Peer"), (2, 2, 0, "Peer"), (6, 2, 0, "Peer"),
            (1, 1, 2, "Peer"), (1, 2, 2, "Peer"),
        ] {
            assert!(deliver(&mut log, &world, &attributed_chat(kind, unit_type, id, name)));
        }
        assert_eq!(log.lines().len(), 8);
        // 1.14d drops every 0x26 from a squelched unit-type-0 sender, overhead text included.
        assert!(!deliver(&mut log, &world, &attributed_chat(5, 0, 2, "Peer")));
        assert!(!deliver(&mut log, &world, &attributed_chat(1, 0, 2, "Peer")));
        assert!(log.overhead().is_empty());
        assert!(!deliver(&mut log, &world, &attributed_chat(7, 2, 0, "Peer")));
        assert_eq!(log.notes.len(), 1);
    }

    #[test]
    fn unit_chat_filters_only_the_local_squelch_not_hostility_or_reverse_squelch() {
        let mut world = ClientWorld::new("Local");
        world.party.set_local(1);
        admit(&mut world, 1, "Local");
        admit(&mut world, 2, "Peer");
        let mut log = squelch_log();
        let overhead = attributed_chat(5, 0, 2, "Peer");
        // Hostile in both directions, the peer squelching us and our mute bit do not hide the peer's overhead.
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 8 | 2, 0]);
        apply_roster(&mut world, &[0x8c, 2, 0, 0, 0, 1, 0, 0, 0, 8 | 4, 0]);
        assert!(deliver(&mut log, &world, &overhead));
        assert_eq!(log.overhead().len(), 1);
        // Our squelch drops it; un-squelching restores the next text.
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 8 | 4, 0]);
        assert!(!deliver(&mut log, &world, &overhead));
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 8, 0]);
        assert!(deliver(&mut log, &world, &overhead));
        // A departed sender carries no relation, so nothing is filtered by a stale flag.
        apply_roster(&mut world, &[0x8c, 1, 0, 0, 0, 2, 0, 0, 0, 4, 0]);
        apply_roster(&mut world, &[0x5c, 2, 0, 0, 0]);
        admit(&mut world, 2, "Other");
        assert!(deliver(&mut log, &world, &attributed_chat(5, 0, 2, "Other")));
    }

    #[test]
    fn whisper_reply_target_strips_color_codes_and_expired_overheads_prune() {
        let world = ClientWorld::new("Local");
        let mut log = squelch_log();
        assert!(log.on_message(&chat(2, 2, " ÿc4Ivyÿc0 ", "meet in town"), &Facts { world: &world, now_ms: 100 }));
        assert_eq!(log.last_whisper_from(), Some("Ivy"));

        // Overhead on unit 5 expires at 100 + overhead_duration_ms("hi").
        assert!(log.on_message(&chat(5, 0, "PeerA", "hi"), &Facts { world: &world, now_ms: 100 }));
        let expired_at = log.overhead()[0].until_ms;
        // Another unit speaks after unit 5's deadline: expired row is pruned cleanly.
        let mut peer_b = chat(5, 0, "PeerB", "hello");
        if let ServerMessage::Chat(ref mut c) = peer_b {
            c.unit_id = 6;
        }
        assert!(log.on_message(&peer_b, &Facts { world: &world, now_ms: expired_at }));
        assert_eq!(log.overhead().len(), 1);
        assert_eq!(log.overhead()[0].unit_id, 6);
    }
}
