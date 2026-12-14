//! The talk scroll of an operated object (server 0x27 with unit type 2): the Altar of the Heavens on the Arreat
//! Summit, the Tower Tome, Horazon's Journal and Frozen Anya.
//!
//! An object offer (0x27, unit type 2) carries the object's GUID and one row with show kind 0 and a string ID.
//! The altar uses 0x4E22 (`AncientsAct5IntroGossip1` in `vo.json`). Closing the scroll sends client 0x31 with
//! sentinel GUID -1 and the string ID. The server needs that message to awaken the Ancients.
//!
//! - [`ObjectScrollLine::from_snapshot`]: row 0 of the current offer when its unit type is 2. Show kind 3 (the static
//!   popup) is not drawn (UNRESOLVED: no 1.14d producer sends it for an object).
//! - The text is the installed `vo.json` row of the string id, drawn on the installed `ScrollSpeechPanel` (the NPC
//!   quest speech panel, `super::npc_menu`). The voice is the same row's installed audio (the NPC quest speech rule,
//!   `item_sounds::quest_voice`); it stops when the scroll closes.
//! - Close: Esc (window `close_panels`), a click on the panel outside its scroll bar, or a free click in the world
//!   (eaten, the hero does not walk). The close asks the game state owner once per offer for the sentinel 0x31
//!   ([`super::Action::ObjectScrollClosed`]); the owner checks it against the current offer
//!   ([`ObjectScrollOwner::confirm`]).
//! - KNOWN DIFFERENCE: the classic scroll also closes by itself at the end of its automatic scroll; the HD panel's
//!   automatic scroll is UNRESOLVED here (as for the NPC speech), so the scroll stays until the player closes it.
//! - HYPOTHESIS: the NPC Speech option's Text Only also mutes this voice; the text is always drawn, since the
//!   server waits for the close.
//! - `D2R_OBJECT_SCROLL=0` turns the scroll off (nothing drawn, no 0x31).
//!
//! Party play (ancients-party 1211, [`AltarAwakening`]):
//! - Only the operator receives 0x27. The altar switches to mode 1 immediately and refuses a second operation.
//!   A 0x4E22 scroll message starts the event for the whole party. The server sends statue mode 3 (0x0E)
//!   to every client with the summit room. After 0x14 frames it assigns the Ancients (0xAC, monstats 540..542)
//!   and sets the statues to mode 4. Other players receive no explicit scroll-end message.
//! - Port: while this client shows the altar's 0x4E22 offer, the first confirmed awakening signal (a statue 474..476
//!   in mode 3 or 4, or an Ancient's assignment) ends that offer as a count-zero 0x27 would: the scroll hides, its
//!   voice stops and no 0x31 is written (the event already started). Statue mode 3 is the earliest signal.
//! - CLIENT LIMITATION (1.14d wire): the other party members never receive the altar's 0x27. The display-only text
//!   below stands in for it.
//! - `D2R_ALTAR_PARTY_CLOSE=0` turns the watcher off.
//!
//! Display-only text of the other members (altar-display 1211, [`AltarPartyDisplay`]):
//! - Whether other party members see or hear the altar text in D2R is unresolved. This optional display
//!   defaults to off, so only the operator sees the scroll.
//! - The 1.14d server sends the 0x27 only to the operator, but the altar's mode change (0 -> 1, `altar_activate`)
//!   reaches every client that has the summit room. That confirmed change, seen while no known statue is awake or
//!   defeated (the server's own `message` 0x4E22 condition: every statue in mode 0), opens the same scroll and voice
//!   on this client as a display-only line. An altar that arrives already in mode 1 (0x51) opens nothing.
//! - Display only: closing it (Esc, a click) is local and writes NO 0x31 (the 1.14d server would accept one from
//!   any Act V player and wake the Ancients; this client leaves that to the operator). The confirmed awakening (the
//!   party-play signals above) ends it like the operator's offer. The altar's own 0x27 on this client (we are the
//!   operator) replaces it without restarting the scroll or the voice.
//! - HYPOTHESIS: the server's `altar_activate` also moves the altar to mode 1 without any text once the quest state
//!   is 4 or more; the statue condition (awakened statues are in mode 3/4, defeated ones in mode 1) keeps those
//!   later operations silent here.
//! - `D2R_ALTAR_PARTY_DISPLAY=1` turns the display-only text on (default off, UNRESOLVED above).

use std::collections::HashMap;

use d2_gs::d2gs::WorldEvent;
use d2_gs::monsters::MonsterPacket;
use d2_gs::npc_menu::{NpcInfo, NPC_INFO_MESSAGES};
use d2_gs::quest_status::{QuestMessage, QuestTextOffer, QuestTextState};
use d2_gs::skill_casts::CastPacket;
use d2r_ui::draw::Rect;
use d2r_ui::npc_dialog_panel::{self as panel, SpeechLayout};
use d2r_ui::ui::Ui;

use super::{Action, Snapshot};

/// The classic unit type of an object in a 0x27.
pub const UNIT_OBJECT: u8 = 2;
/// The classic show kind of the static popup (module note).
pub const SHOW_STATIC: u8 = 3;
/// The GUID a closed object scroll writes in its 0x31 (module note).
pub const SENTINEL_GUID: u32 = u32::MAX;
const WIDGET: &str = "object_scroll/speech";

pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("D2R_OBJECT_SCROLL").is_none_or(|v| v != "0"))
}

/// The scroll text one object 0x27 offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectScrollLine {
    /// The object's GUID (the 0x27's unit).
    pub object: u32,
    /// The offer serial (`QuestTextOffer::offer`).
    pub offer: u32,
    /// The string id (installed `vo.json` `id`).
    pub text: u16,
    /// A local line without a server offer (another player operated the altar, [`AltarPartyDisplay`]): its
    /// close writes nothing; `offer` is then the local serial.
    pub display_only: bool,
}

impl ObjectScrollLine {
    pub fn from_offer(offer: &QuestTextOffer) -> Option<Self> {
        if offer.unit_type != UNIT_OBJECT {
            return None;
        }
        let row = offer.texts.first()?;
        if row.menu == SHOW_STATIC {
            return None;
        }
        Some(Self { object: offer.unit, offer: offer.offer, text: row.string_id, display_only: false })
    }

    /// The server's object offer, else the display-only altar line of another player's operation.
    pub fn from_snapshot(snapshot: &Snapshot) -> Option<Self> {
        if !enabled() {
            return None;
        }
        snapshot.quests.as_ref().and_then(|q| q.npc_texts.as_ref()).and_then(Self::from_offer).or(snapshot.altar_display)
    }

    /// The same scroll on screen: same object and text, and the same offer unless one of them is display-only (the
    /// server offer that replaces a display-only line keeps the scroll position and the voice).
    pub fn same_scroll(&self, other: &Self) -> bool {
        self.object == other.object
            && self.text == other.text
            && (self.display_only != other.display_only || self.offer == other.offer)
    }
}

/// The presenter's state without drawing: which line shows and which offer was closed.
#[derive(Debug, Default)]
pub struct ObjectScrollState {
    shown: Option<ObjectScrollLine>,
    /// The closed offer (or display-only serial) and whether it was display-only.
    closed: Option<(u32, bool)>,
}

impl ObjectScrollState {
    /// The line to draw this frame; `fresh` when it was not drawn the frame before.
    pub fn follow(&mut self, line: Option<ObjectScrollLine>) -> Option<(ObjectScrollLine, bool)> {
        let line = line.filter(|l| self.closed != Some((l.offer, l.display_only)));
        let fresh = line.is_some_and(|l| !self.shown.is_some_and(|s| s.same_scroll(&l)));
        self.shown = line;
        line.map(|l| (l, fresh))
    }

    pub fn shown(&self) -> Option<ObjectScrollLine> {
        self.shown
    }

    /// Closes the shown line: its request for the owner, once per offer. A display-only line closes locally.
    pub fn close(&mut self) -> Option<Action> {
        let line = self.shown.take()?;
        self.closed = Some((line.offer, line.display_only));
        if line.display_only {
            eprintln!("object scroll: display-only altar text {} of altar {} closed locally; no 0x31", line.offer, line.object);
            return None;
        }
        Some(Action::ObjectScrollClosed { object: line.object, offer: line.offer, message: line.text })
    }
}

/// Draws the scroll and collects its close requests (module note).
#[derive(Default)]
pub struct ObjectScrollPresenter {
    state: ObjectScrollState,
    layout: Option<Option<SpeechLayout>>,
    voiced: Option<ObjectScrollLine>,
    requests: Vec<Action>,
}

impl ObjectScrollPresenter {
    pub fn is_open(&self) -> bool {
        self.state.shown().is_some()
    }

    /// Draws `line` (None: nothing offered or the scroll is blocked). Returns the drawn panel.
    pub fn draw(&mut self, u: &mut Ui<'_>, line: Option<ObjectScrollLine>) -> Option<Rect> {
        let Some((line, fresh)) = self.state.follow(line) else {
            self.stop_voice();
            return None;
        };
        let Some(text) = crate::npc_menu_view::talk::quest_caption(line.text) else {
            eprintln!("object scroll: string {} of object {} has no unique installed text; closed", line.text, line.object);
            self.close();
            return None;
        };
        if self.layout.is_none() {
            self.layout = Some(SpeechLayout::load(u.assets).map_err(|e| eprintln!("object scroll: speech layout not read ({e})")).ok());
        }
        let Some(layout) = self.layout.as_ref().and_then(|l| l.as_ref()) else {
            self.close();
            return None;
        };
        let drawn = panel::draw_speech(u, layout, WIDGET, text, fresh);
        self.start_voice(line);
        if u.input.pressed && drawn.rect.contains(u.input.cursor) {
            u.consumed = true;
            if !drawn.over_bar {
                self.close();
            }
        }
        Some(drawn.rect)
    }

    /// Esc, Clear Screen or a free world click: the shown scroll closes.
    pub fn close(&mut self) {
        if let Some(a) = self.state.close() {
            self.requests.push(a);
        }
        self.stop_voice();
    }

    pub fn take_requests(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.requests)
    }

    fn start_voice(&mut self, line: ObjectScrollLine) {
        if self.voiced.is_some_and(|v| v.same_scroll(&line)) {
            self.voiced = Some(line);
            return;
        }
        self.voiced = Some(line);
        if !crate::item_sounds::npc_talk::npc_speech_audio() {
            return;
        }
        use crate::item_sounds::quest_voice::{request, QuestVoice};
        match crate::npc_menu_view::talk::installed().and_then(|t| t.line_by_id(line.text)).and_then(|l| l.voice.clone()) {
            Some(stem) => request(QuestVoice::Start { key: format!("object scroll {}", line.text), stem }),
            None => eprintln!("object scroll {}: no unique installed voice, silent", line.text),
        }
    }

    fn stop_voice(&mut self) {
        if self.voiced.take().is_some() {
            crate::item_sounds::quest_voice::request(crate::item_sounds::quest_voice::QuestVoice::Stop);
        }
    }
}

/// The game state owner's check of a close request against the current offer, once per offer.
#[derive(Debug, Default)]
pub struct ObjectScrollOwner {
    sent: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectScrollRefused {
    NoOffer,
    NotObject,
    OtherObject,
    StaleOffer,
    NotOffered,
    AlreadySent,
}

impl ObjectScrollOwner {
    pub fn confirm(&mut self, current: Option<&QuestTextOffer>, object: u32, offer: u32, message: u16) -> Result<QuestMessage, ObjectScrollRefused> {
        let current = current.ok_or(ObjectScrollRefused::NoOffer)?;
        if current.unit_type != UNIT_OBJECT {
            return Err(ObjectScrollRefused::NotObject);
        }
        if current.unit != object {
            return Err(ObjectScrollRefused::OtherObject);
        }
        if current.offer != offer {
            return Err(ObjectScrollRefused::StaleOffer);
        }
        if !current.texts.first().is_some_and(|t| t.string_id == message) {
            return Err(ObjectScrollRefused::NotOffered);
        }
        if self.sent == Some(offer) {
            return Err(ObjectScrollRefused::AlreadySent);
        }
        self.sent = Some(offer);
        Ok(QuestMessage { npc: SENTINEL_GUID, message })
    }
}

/// The Altar of the Heavens invocation (`vo.json` `AncientsAct5IntroGossip1`).
pub const ALTAR_TEXT: u16 = 0x4E22;
/// objects.txt classes of the three Ancient statues (server `STATUE_1..3`, 0x1DA..0x1DC).
pub const ANCIENT_STATUES: [u16; 3] = [474, 475, 476];
/// monstats rows of the Ancients (server `ANCIENT_FIRST` 0x21C and the next two).
pub const ANCIENT_MONSTERS: [u16; 3] = [540, 541, 542];
/// Statue modes of the awakening: 3 (`prepare_ancients`) and 4 (`spawn_ancient_timer`).
pub const STATUE_AWAKENING_MODES: [u32; 2] = [3, 4];
/// objects.txt class of the Altar of the Heavens (`AncientsAltar`, `OperateFn` 65).
pub const ALTAR_CLASS: u16 = 546;

fn party_close_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("D2R_ALTAR_PARTY_CLOSE").is_none_or(|v| v != "0"))
}

/// `D2R_ALTAR_PARTY_DISPLAY=1`: the display-only text of the other players is on (default off, module note).
pub fn party_display_switch() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("D2R_ALTAR_PARTY_DISPLAY").is_some_and(|v| v == "1"))
}

/// The summit objects this client knows (GUID -> last confirmed mode) and the awakening signals of the Ancients
/// (module note, party play).
#[derive(Debug, Default)]
pub struct AltarAwakening {
    statues: HashMap<u32, u32>,
    altars: HashMap<u32, u32>,
}

/// What one confirmed summit message showed (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SummitSignal {
    /// The Ancients' awakening started.
    Awakening(AwakeningSignal),
    /// 0x0E: a known altar (GUID) changed from mode 0 to mode 1: someone operated it.
    AltarOperated { altar: u32 },
}

/// Which confirmed message showed the awakening.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AwakeningSignal {
    /// 0x51 or 0x0E: a statue (GUID) in mode 3 or 4.
    StatueMode { statue: u32, mode: u32 },
    /// 0xAC: an Ancient (GUID, monstats row) assigned.
    Ancient { unit: u32, class: u16 },
}

impl AltarAwakening {
    /// Follows the statues' and altars' GUIDs and modes and returns the summit signal this event carries.
    pub fn observe(&mut self, event: &WorldEvent) -> Option<SummitSignal> {
        let awake = |statue: u32, mode: u32| {
            STATUE_AWAKENING_MODES.contains(&mode).then_some(SummitSignal::Awakening(AwakeningSignal::StatueMode { statue, mode }))
        };
        match event {
            WorldEvent::UnloadComplete | WorldEvent::ActLoaded { .. } => {
                self.statues.clear();
                self.altars.clear();
                None
            }
            WorldEvent::Object(a) if ANCIENT_STATUES.contains(&a.class) => {
                self.statues.insert(a.guid, u32::from(a.mode));
                awake(a.guid, u32::from(a.mode))
            }
            WorldEvent::Object(a) if a.class == ALTAR_CLASS => {
                self.altars.insert(a.guid, u32::from(a.mode));
                None
            }
            WorldEvent::Cast(CastPacket::ObjectState { unit_type: UNIT_OBJECT, unit_id, anim_mode, .. }) => {
                if let Some(mode) = self.statues.get_mut(unit_id) {
                    *mode = *anim_mode;
                    return awake(*unit_id, *anim_mode);
                }
                let before = self.altars.get_mut(unit_id).map(|m| std::mem::replace(m, *anim_mode))?;
                (before == 0 && *anim_mode == 1).then_some(SummitSignal::AltarOperated { altar: *unit_id })
            }
            WorldEvent::Monster(MonsterPacket::Assign(a)) if ANCIENT_MONSTERS.contains(&a.class.0) => {
                Some(SummitSignal::Awakening(AwakeningSignal::Ancient { unit: a.id.0, class: a.class.0 }))
            }
            WorldEvent::Monster(MonsterPacket::Removed { unit }) if unit.unit_type == UNIT_OBJECT => {
                self.statues.remove(&unit.id.0);
                self.altars.remove(&unit.id.0);
                None
            }
            _ => None,
        }
    }

    /// No known statue is awake (mode 3/4) or defeated (mode 1): the server's own condition for the 0x4E22 message.
    pub fn statues_asleep(&self) -> bool {
        self.statues.values().all(|&m| m == 0)
    }
}

/// The display-only altar text of another player's operation (module note). `Default` is switched off.
#[derive(Debug, Default)]
pub struct AltarPartyDisplay {
    on: bool,
    shown: Option<ObjectScrollLine>,
    serial: u32,
}

impl AltarPartyDisplay {
    /// Switched as `D2R_ALTAR_PARTY_DISPLAY` says (default off).
    pub fn from_env() -> Self {
        Self::switched(party_display_switch())
    }

    pub fn switched(on: bool) -> Self {
        Self { on, ..Self::default() }
    }

    /// The line the window shows when there is no server offer (`Snapshot::altar_display`).
    pub fn line(&self) -> Option<ObjectScrollLine> {
        self.shown
    }

    fn end(&mut self, why: &str) {
        if let Some(line) = self.shown.take() {
            eprintln!("object scroll: display-only altar text {} of altar {} ended ({why}); no 0x31", line.offer, line.object);
        }
    }
}

/// The game state owner's summit hook (module note): ends the altar offer and the display-only text on the confirmed
/// awakening and opens the display-only text on another player's altar operation. Returns the ended server offer.
pub fn follow_altar_party(
    awakening: &mut AltarAwakening,
    display: &mut AltarPartyDisplay,
    event: &WorldEvent,
    texts: &mut QuestTextState,
) -> Option<u32> {
    let signal = awakening.observe(event);
    match event {
        // The altar's own 0x27 (this client operated it): the server's offer replaces the display-only line.
        WorldEvent::NpcInfo(info) if info.unit_type == UNIT_OBJECT && info.count > 0 && display.shown.is_some_and(|l| l.object == info.guid) => {
            display.end("the server's own offer");
        }
        WorldEvent::UnloadComplete | WorldEvent::ActLoaded { .. } => display.end("level change"),
        WorldEvent::Monster(MonsterPacket::Removed { unit }) if unit.unit_type == UNIT_OBJECT && display.shown.is_some_and(|l| l.object == unit.id.0) => {
            display.end("the altar left the view");
        }
        _ => {}
    }
    match signal? {
        SummitSignal::Awakening(signal) => {
            display.end("the confirmed awakening");
            end_altar_offer(signal, texts)
        }
        SummitSignal::AltarOperated { altar } => {
            let ours = texts.offer().is_some_and(|o| o.unit_type == UNIT_OBJECT && o.unit == altar && o.texts.first().is_some_and(|t| t.string_id == ALTAR_TEXT));
            if !display.on || ours || !awakening.statues_asleep() || !enabled() {
                if !ours {
                    eprintln!("object scroll: altar {altar} mode 0 -> 1 without our offer; no display-only text (switch {}, statues asleep {})", display.on, awakening.statues_asleep());
                }
                return None;
            }
            display.serial += 1;
            display.shown = Some(ObjectScrollLine { object: altar, offer: display.serial, text: ALTAR_TEXT, display_only: true });
            eprintln!("object scroll: altar {altar} operated by another player (mode 0 -> 1); display-only text {} shown, no 0x31", display.serial);
            None
        }
    }
}

/// Ends the shown altar offer once the awakening has started (module note, party play). Returns the ended offer.
fn end_altar_offer(signal: AwakeningSignal, texts: &mut QuestTextState) -> Option<u32> {
    if !party_close_enabled() {
        return None;
    }
    let offer = texts.offer().filter(|o| o.unit_type == UNIT_OBJECT && o.texts.first().is_some_and(|t| t.string_id == ALTAR_TEXT))?;
    let (object, serial) = (offer.unit, offer.offer);
    // The end the server would send: a 0x27 for the altar without rows.
    texts.on_npc_info(&NpcInfo { unit_type: UNIT_OBJECT, guid: object, count: 0, messages: [(0, 0); NPC_INFO_MESSAGES] });
    eprintln!("object scroll: altar {object} offer {serial} ended by the confirmed awakening ({signal:?}); no 0x31");
    Some(serial)
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::quest_status::QuestText;

    const ALTAR: u32 = 0x55;

    fn offer(unit_type: u8, unit: u32, serial: u32, rows: &[(u8, u16)]) -> QuestTextOffer {
        QuestTextOffer {
            unit_type,
            unit,
            offer: serial,
            texts: rows.iter().map(|&(menu, string_id)| QuestText { menu, string_id }).collect(),
            answered: Vec::new(),
        }
    }

    #[test]
    fn the_altar_offer_shows_its_scroll_and_its_close_writes_the_sentinel_0x31_once() {
        let altar = offer(UNIT_OBJECT, ALTAR, 4, &[(0, 0x4E22)]);
        let line = ObjectScrollLine::from_offer(&altar).expect("type 2, row 0, show 0");
        assert_eq!(line, ObjectScrollLine { object: ALTAR, offer: 4, text: 0x4E22, display_only: false });

        let mut state = ObjectScrollState::default();
        assert_eq!(state.follow(Some(line)), Some((line, true)));
        assert_eq!(state.follow(Some(line)), Some((line, false)), "the same line is not fresh");
        let Some(Action::ObjectScrollClosed { object, offer: serial, message }) = state.close() else { panic!("close request") };
        assert_eq!((object, serial, message), (ALTAR, 4, 0x4E22));
        assert!(state.close().is_none(), "one request per close");
        assert_eq!(state.follow(Some(line)), None, "a closed offer is not shown again");

        let mut owner = ObjectScrollOwner::default();
        let sent = owner.confirm(Some(&altar), object, serial, message).expect("current offer");
        assert_eq!(sent.encode(), [0x31, 0xFF, 0xFF, 0xFF, 0xFF, 0x22, 0x4E, 0, 0]);
        assert_eq!(owner.confirm(Some(&altar), object, serial, message), Err(ObjectScrollRefused::AlreadySent));

        // A new 0x27 for the object (a new serial) shows again.
        let again = offer(UNIT_OBJECT, ALTAR, 5, &[(0, 0x4E22)]);
        let line2 = ObjectScrollLine::from_offer(&again).unwrap();
        assert_eq!(state.follow(Some(line2)), Some((line2, true)));
        assert!(owner.confirm(Some(&again), ALTAR, 5, 0x4E22).is_ok());
    }

    #[test]
    fn monster_offers_static_rows_and_stale_requests_are_left_alone() {
        assert_eq!(ObjectScrollLine::from_offer(&offer(1, 31, 1, &[(0, 64)])), None, "an NPC offer is the NPC menu's");
        assert_eq!(ObjectScrollLine::from_offer(&offer(UNIT_OBJECT, ALTAR, 1, &[(SHOW_STATIC, 0x4E22)])), None);
        assert_eq!(ObjectScrollLine::from_offer(&offer(UNIT_OBJECT, ALTAR, 1, &[])), None);

        let mut owner = ObjectScrollOwner::default();
        let altar = offer(UNIT_OBJECT, ALTAR, 7, &[(0, 0x4E22)]);
        assert_eq!(owner.confirm(None, ALTAR, 7, 0x4E22), Err(ObjectScrollRefused::NoOffer));
        assert_eq!(owner.confirm(Some(&offer(1, ALTAR, 7, &[(0, 0x4E22)])), ALTAR, 7, 0x4E22), Err(ObjectScrollRefused::NotObject));
        assert_eq!(owner.confirm(Some(&altar), 0x56, 7, 0x4E22), Err(ObjectScrollRefused::OtherObject));
        assert_eq!(owner.confirm(Some(&altar), ALTAR, 6, 0x4E22), Err(ObjectScrollRefused::StaleOffer));
        assert_eq!(owner.confirm(Some(&altar), ALTAR, 7, 0x4EC9), Err(ObjectScrollRefused::NotOffered));

        // The offer went away (count-zero 0x27 or the altar left the view): the scroll hides without a request.
        let mut state = ObjectScrollState::default();
        let line = ObjectScrollLine::from_offer(&altar).unwrap();
        state.follow(Some(line));
        assert_eq!(state.follow(None), None);
        assert!(state.close().is_none());
    }

    // ancients-party 1211: raw 1.14d frames through the client's world decoder.
    const STATUES: [(u32, u16); 3] = [(0x60, 474), (0x61, 475), (0x62, 476)];

    fn decode(frame: &[u8]) -> WorldEvent {
        let (event, len) = d2_gs::d2gs::decode_world(frame).expect("decodes").expect("whole frame");
        assert_eq!(len, frame.len(), "frame {:#04x} consumed whole", frame[0]);
        event
    }

    /// 0x51 (14 bytes): unit type 2, GUID, class, x, y, mode, interact type.
    fn object_assign(guid: u32, class: u16, mode: u8) -> WorldEvent {
        let mut f = vec![0x51, UNIT_OBJECT];
        f.extend_from_slice(&guid.to_le_bytes());
        f.extend_from_slice(&class.to_le_bytes());
        f.extend_from_slice(&15_000u16.to_le_bytes());
        f.extend_from_slice(&5_000u16.to_le_bytes());
        f.extend_from_slice(&[mode, 0]);
        let event = decode(&f);
        assert!(matches!(event, WorldEvent::Object(a) if a.guid == guid && a.class == class && a.mode == mode), "{event:?}");
        event
    }

    /// 0x0E: the server's object mode update.
    fn object_mode(guid: u32, mode: u32) -> WorldEvent {
        let packet = CastPacket::ObjectState { unit_type: UNIT_OBJECT, unit_id: guid, message: 0, targetable: false, anim_mode: mode };
        let event = decode(&packet.encode());
        assert_eq!(event, WorldEvent::Cast(packet));
        event
    }

    /// 0x27 (40 bytes): unit type, GUID, count, then 8 rows of (show kind, 0, string id).
    fn npc_info(unit_type: u8, guid: u32, rows: &[(u8, u16)]) -> WorldEvent {
        let mut f = vec![0x27, unit_type];
        f.extend_from_slice(&guid.to_le_bytes());
        f.extend_from_slice(&[rows.len() as u8, 0]);
        for i in 0..NPC_INFO_MESSAGES {
            let (menu, id) = rows.get(i).copied().unwrap_or((0, 0));
            f.extend_from_slice(&[menu, 0]);
            f.extend_from_slice(&id.to_le_bytes());
        }
        decode(&f)
    }

    /// 0xAC with one bitstream byte: an Ancient's assignment.
    fn monster_assign(guid: u32, class: u16) -> WorldEvent {
        let mut f = vec![0xAC];
        f.extend_from_slice(&guid.to_le_bytes());
        f.extend_from_slice(&class.to_le_bytes());
        f.extend_from_slice(&15_002u16.to_le_bytes());
        f.extend_from_slice(&5_002u16.to_le_bytes());
        f.extend_from_slice(&[128, 14, 0]);
        let event = decode(&f);
        assert!(matches!(&event, WorldEvent::Monster(MonsterPacket::Assign(a)) if a.class.0 == class && a.id.0 == guid), "{event:?}");
        event
    }

    /// The game state owner's part: the event loop's hook and its 0x27 apply (the display switch on, see `Client::new`).
    #[derive(Default)]
    struct Client {
        texts: QuestTextState,
        awakening: AltarAwakening,
        display: AltarPartyDisplay,
        owner: ObjectScrollOwner,
        presenter: ObjectScrollState,
        sent: Vec<QuestMessage>,
        ended: Vec<u32>,
    }

    impl Client {
        /// The display-only text switched on (`D2R_ALTAR_PARTY_DISPLAY=1`).
        fn new() -> Self {
            Self { display: AltarPartyDisplay::switched(true), ..Self::default() }
        }

        fn feed(&mut self, event: WorldEvent) {
            if let Some(serial) = follow_altar_party(&mut self.awakening, &mut self.display, &event, &mut self.texts) {
                self.ended.push(serial);
            }
            if let WorldEvent::NpcInfo(info) = &event {
                self.texts.on_npc_info(info);
            }
        }

        /// One window frame: the line it draws (None hides it and stops its voice).
        fn frame(&mut self) -> Option<ObjectScrollLine> {
            self.frame_fresh().map(|(l, _)| l)
        }

        /// One window frame with its `fresh` flag (a new scroll: it restarts at the top).
        fn frame_fresh(&mut self) -> Option<(ObjectScrollLine, bool)> {
            // The window's choice (`ObjectScrollLine::from_snapshot`): the server's offer, else the display-only line.
            let line = self.texts.offer().and_then(ObjectScrollLine::from_offer).or(self.display.line());
            self.presenter.follow(line)
        }

        /// Esc / a click: the window's close and the owner's check.
        fn close(&mut self) {
            if let Some(Action::ObjectScrollClosed { object, offer, message }) = self.presenter.close()
                && let Ok(m) = self.owner.confirm(self.texts.offer(), object, offer, message)
            {
                self.sent.push(m);
            }
        }

        fn enter_summit(&mut self) {
            for (guid, class) in STATUES {
                self.feed(object_assign(guid, class, 0));
            }
            self.feed(object_assign(ALTAR, ALTAR_CLASS, 0));
        }
    }

    #[test]
    fn another_players_close_of_the_altar_text_ends_ours_without_a_0x31_ancients_party() {
        let mut us = Client::default();
        us.enter_summit();
        us.feed(object_mode(ALTAR, 1)); // our operation: the altar goes to mode 1 at once
        us.feed(npc_info(UNIT_OBJECT, ALTAR, &[(0, ALTAR_TEXT)]));
        let shown = us.frame().expect("the altar scroll shows");
        assert_eq!(shown.text, ALTAR_TEXT);
        assert!(us.frame().is_some(), "it stays until something ends it");

        // Another party member's 0x31 0x4E22: `prepare_ancients` moves the three statues to mode 3 in one frame.
        us.feed(object_mode(STATUES[0].0, 3));
        assert_eq!(us.ended, vec![shown.offer], "the first statue's mode 3 ends the offer");
        assert_eq!(us.frame(), None, "the scroll hides (the presenter stops its voice with it)");
        us.close(); // a late Esc
        assert!(us.sent.is_empty(), "no 0x31 after the confirmed start");
        assert_eq!(us.owner.confirm(us.texts.offer(), ALTAR, shown.offer, ALTAR_TEXT), Err(ObjectScrollRefused::NoOffer));

        // The rest of the awakening changes nothing more.
        us.feed(object_mode(STATUES[1].0, 3));
        us.feed(object_mode(STATUES[2].0, 3));
        for (i, class) in ANCIENT_MONSTERS.into_iter().enumerate() {
            us.feed(monster_assign(0x200 + i as u32, class));
            us.feed(object_mode(STATUES[i].0, 4));
        }
        assert_eq!(us.ended.len(), 1);
        assert_eq!(us.frame(), None);
        assert!(us.sent.is_empty());
    }

    #[test]
    fn our_own_close_sends_once_and_the_ancients_spawn_alone_also_ends_the_offer_ancients_party() {
        // Our close first: one 0x31; the following statue mode ends the (already closed) offer without another.
        let mut us = Client::default();
        us.enter_summit();
        us.feed(npc_info(UNIT_OBJECT, ALTAR, &[(0, ALTAR_TEXT)]));
        us.frame().expect("shown");
        us.close();
        assert_eq!(us.sent.iter().map(|m| m.encode()).collect::<Vec<_>>(), vec![[0x31, 0xFF, 0xFF, 0xFF, 0xFF, 0x22, 0x4E, 0, 0]]);
        us.feed(object_mode(STATUES[2].0, 3));
        us.close();
        assert_eq!(us.sent.len(), 1, "one 0x31 per offer");
        assert_eq!(us.frame(), None);

        // Statues out of our view (no 0x51): the Ancient's 0xAC alone ends the shown offer.
        let mut far = Client::default();
        far.feed(npc_info(UNIT_OBJECT, ALTAR, &[(0, ALTAR_TEXT)]));
        let shown = far.frame().expect("shown");
        far.feed(object_mode(STATUES[0].0, 3));
        assert!(far.frame().is_some(), "an unknown GUID's mode is no statue");
        far.feed(monster_assign(0x300, ANCIENT_MONSTERS[1]));
        assert_eq!(far.ended, vec![shown.offer]);
        assert_eq!(far.frame(), None);
        far.close();
        assert!(far.sent.is_empty());
    }

    #[test]
    fn other_objects_modes_and_other_offers_are_left_alone_ancients_party() {
        let mut us = Client::default();
        us.enter_summit();
        // An NPC's 0x27 stays through an awakening.
        us.feed(npc_info(1, 0x40, &[(0, 0x4EB9)]));
        us.feed(object_mode(STATUES[0].0, 3));
        assert!(us.texts.offer().is_some() && us.ended.is_empty());
        // Another object's text (Tower Tome 0x007F) stays as well.
        us.feed(npc_info(UNIT_OBJECT, 0x70, &[(0, 0x007F)]));
        us.feed(object_mode(STATUES[1].0, 4));
        assert!(us.frame().is_some() && us.ended.is_empty());
        us.feed(npc_info(UNIT_OBJECT, 0x70, &[]));
        // The altar text with modes that are no awakening: the statues' reset (0, 1, 2) and the altar's own mode.
        us.feed(npc_info(UNIT_OBJECT, ALTAR, &[(0, ALTAR_TEXT)]));
        for mode in [0, 1, 2] {
            us.feed(object_mode(STATUES[0].0, mode));
        }
        us.feed(object_mode(ALTAR, 2));
        // A removed statue is forgotten: a GUID reused by another object later is no statue.
        us.feed(decode(&{
            let mut f = vec![0x0A, UNIT_OBJECT];
            f.extend_from_slice(&STATUES[2].0.to_le_bytes());
            f
        }));
        us.feed(object_mode(STATUES[2].0, 3));
        assert!(us.frame().is_some() && us.ended.is_empty(), "no awakening signal so far");
        us.close();
        assert_eq!(us.sent.len(), 1, "our own close still sends");
    }

    // altar-display 1211: another player's operation shows the same text here, display only (switch on).

    #[test]
    fn by_default_another_players_altar_operation_shows_nothing_altar_display() {
        // Default client (`D2R_ALTAR_PARTY_DISPLAY` unset): exactly what the 1.14d server sends, no altar text.
        let mut b = Client::default();
        b.enter_summit();
        b.feed(object_mode(ALTAR, 1));
        assert_eq!(b.display.line(), None);
        assert_eq!(b.frame(), None);
        b.feed(object_mode(STATUES[0].0, 3));
        assert!(b.sent.is_empty() && b.ended.is_empty());
    }

    #[test]
    fn another_players_altar_operation_opens_the_display_only_text_and_esc_sends_nothing_altar_display() {
        let mut b = Client::new();
        b.enter_summit();
        // A (the operator) gets the 0x27; B only sees the altar's 0x0E, mode 0 -> 1.
        b.feed(object_mode(ALTAR, 1));
        assert!(b.texts.offer().is_none(), "no server offer on this client");
        let (line, fresh) = b.frame_fresh().expect("the display-only altar text shows");
        assert!(fresh);
        assert_eq!((line.object, line.text, line.display_only), (ALTAR, ALTAR_TEXT, true));
        assert!(b.frame().is_some(), "it stays until closed");

        // Esc / a click: closed locally, no request and no 0x31.
        assert_eq!(b.presenter.close(), None, "a display-only close asks the owner for nothing");
        assert_eq!(b.frame(), None, "a closed display-only line is not shown again");
        b.close();
        assert!(b.sent.is_empty(), "no 0x31 for a display-only text");

        // A's close wakes the Ancients: the display-only line ends here too.
        b.feed(object_mode(STATUES[0].0, 3));
        assert_eq!(b.display.line(), None);
        assert!(b.ended.is_empty(), "there was no server offer to end");
        assert!(b.sent.is_empty());
    }

    #[test]
    fn the_statue_awakening_closes_the_open_display_only_text_altar_display() {
        let mut b = Client::new();
        b.enter_summit();
        b.feed(object_mode(ALTAR, 1));
        assert!(b.frame().is_some_and(|l| l.display_only));
        // `prepare_ancients`: statues to mode 3 in one frame.
        b.feed(object_mode(STATUES[1].0, 3));
        assert_eq!(b.display.line(), None, "the statue's mode 3 ends the display-only text");
        assert_eq!(b.frame(), None, "the scroll hides (the presenter stops its voice with it)");
        b.close();
        assert!(b.sent.is_empty(), "no 0x31");
        // The rest of the awakening and the altar's later modes open nothing.
        b.feed(object_mode(STATUES[2].0, 3));
        b.feed(monster_assign(0x200, ANCIENT_MONSTERS[0]));
        b.feed(object_mode(STATUES[0].0, 4));
        b.feed(object_mode(ALTAR, 2));
        assert_eq!(b.frame(), None);

        // A late joiner whose statues are out of view: an Ancient's 0xAC alone ends it.
        let mut far = Client::new();
        far.feed(object_assign(ALTAR, ALTAR_CLASS, 0));
        far.feed(object_mode(ALTAR, 1));
        assert!(far.frame().is_some_and(|l| l.display_only), "no known statue is awake");
        far.feed(monster_assign(0x300, ANCIENT_MONSTERS[2]));
        assert_eq!(far.frame(), None);
        assert!(far.sent.is_empty());
    }

    #[test]
    fn the_operator_keeps_the_server_offer_and_its_single_0x31_altar_display() {
        // The 0x27 before the 0x0E (the server's order: `q.send` then the mode request): no display-only line.
        let mut a = Client::new();
        a.enter_summit();
        a.feed(npc_info(UNIT_OBJECT, ALTAR, &[(0, ALTAR_TEXT)]));
        a.feed(object_mode(ALTAR, 1));
        assert_eq!(a.display.line(), None, "our own offer: no display-only line");
        let shown = a.frame().expect("the server offer shows");
        assert!(!shown.display_only);
        a.close();
        assert_eq!(a.sent.iter().map(|m| m.encode()).collect::<Vec<_>>(), vec![[0x31, 0xFF, 0xFF, 0xFF, 0xFF, 0x22, 0x4E, 0, 0]]);

        // The 0x0E first: the display-only line shows for a moment, then the 0x27 replaces it with the same scroll
        // (not fresh, so the scroll and the voice go on) and the close writes the one 0x31.
        let mut a = Client::new();
        a.enter_summit();
        a.feed(object_mode(ALTAR, 1));
        let (first, fresh) = a.frame_fresh().expect("display-only for now");
        assert!(first.display_only && fresh);
        a.feed(npc_info(UNIT_OBJECT, ALTAR, &[(0, ALTAR_TEXT)]));
        assert_eq!(a.display.line(), None, "the server's own offer replaces it");
        let (real, fresh) = a.frame_fresh().expect("the server offer shows");
        assert!(!real.display_only && !fresh, "same scroll: not restarted");
        assert!(first.same_scroll(&real) && real.same_scroll(&first));
        a.close();
        assert_eq!(a.sent.len(), 1);
    }

    #[test]
    fn altar_modes_without_a_fresh_operation_open_nothing_altar_display() {
        // The altar already in mode 1 when it comes into view (0x51): we did not see the operation.
        let mut late = Client::new();
        late.feed(object_assign(ALTAR, ALTAR_CLASS, 1));
        late.feed(object_mode(ALTAR, 1));
        assert_eq!(late.frame(), None);

        // Awakened (mode 3/4) or defeated (mode 1) statues: the server would not wake them again.
        for mode in [1, 3, 4] {
            let mut b = Client::new();
            b.enter_summit();
            b.feed(object_mode(STATUES[2].0, mode));
            b.feed(object_mode(ALTAR, 1));
            assert_eq!(b.display.line(), None, "statue in mode {mode}");
        }

        // Another object's 0 -> 1 (a statue's, an unknown GUID's) is no altar operation; nor is the altar's 1 -> 2.
        let mut b = Client::new();
        b.enter_summit();
        b.feed(object_mode(0x99, 1));
        b.feed(object_mode(ALTAR, 2));
        b.feed(object_mode(ALTAR, 1));
        assert_eq!(b.display.line(), None, "2 -> 1 is no operation");

        // The altar leaving the view or a level change ends a shown display-only line.
        let mut b = Client::new();
        b.enter_summit();
        b.feed(object_mode(ALTAR, 1));
        assert!(b.display.line().is_some());
        b.feed(decode(&{
            let mut f = vec![0x0A, UNIT_OBJECT];
            f.extend_from_slice(&ALTAR.to_le_bytes());
            f
        }));
        assert_eq!(b.display.line(), None);
        assert!(b.sent.is_empty());
    }

    #[test]
    #[ignore = "requires the installed game files (D2R_GAME_FILES)"]
    fn installed_object_scroll_texts_resolve() {
        d2r_assets::gamefiles::require();
        // Tower Tome, Horazon's Journal, Frozen Anya, the altar invocation and the altar's later line.
        for id in [0x007F_u16, 0x018C, 0x4EA3, 0x4E22, 0x4EC9] {
            let text = crate::npc_menu_view::talk::quest_caption(id)
                .unwrap_or_else(|| panic!("string {id:#06x} has no unique installed vo.json text"));
            assert!(!text.trim().is_empty());
        }
        assert!(crate::npc_menu_view::talk::quest_caption(0x4E22).is_some_and(|t| t.contains("Nephalem")));
    }
}
