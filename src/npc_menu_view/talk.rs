//! The Talk submenu and the said line, seen from the game state (`d2_gs::npc_menu::talk`): the submenu rows
//! for the presenter and, while the NPC speaks, the line's installed subtitle and voice file. Nothing here sends or
//! plays anything.
//!
//! DATA (installed tables, read through the active game files; the same join as sound's Bestiary captions,
//! `d2r_bestiary::npc_speech`):
//! - `data/local/lng/strings/vo.json`: `id`, `Key` and one text per language. A line is found by its `Key`, which is
//!   assumed to match the talk record's classic string key. Individual lines still need verification.
//! - `data/local/lng/strings/metadata/metadata-audio-vo.json`: `Id` (the `vo.json` id) and `AudioFileName`. The voice
//!   of a line is the file stem of its id's audio file (`act1\warriv\War_act1_gossip_pal.flac` ->
//!   `war_act1_gossip_pal`), which names the sounds.txt row whose `FileName` has that stem (sound's join). Each
//!   pairing is the installed table's own; whether the audio matches the text is a HYPOTHESIS until it is heard.
//! - Text: sound's caption rule. A leading ASCII control number (digits written straight onto the text) is cut
//!   when another language of the same line has one too; line breaks and runs of spaces become one space. Language
//!   `enUS` like the menu rows (no text language setting is read: UNRESOLVED).
//! - A key found twice with two texts, an id with two different audio files, or no entry: no text or no voice
//!   (never guessed).
//!
//! The presenter and audio layer decide whether to show text, play audio or do both.
//! How D2R's NPC Speech option affects individual lines is unverified here.

use std::collections::HashMap;
use std::sync::OnceLock;

use d2_gs::npc_menu::NpcMenuSession;
use d2_gs::npc_menu::talk::{SpeechKind, TalkRow, TalkState};

pub const VO_STRINGS: &str = "data/local/lng/strings/vo.json";
pub const VO_METADATA: &str = "data/local/lng/strings/metadata/metadata-audio-vo.json";
pub const TEXT_LANGUAGE: &str = "enUS";

/// One installed voice line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoLine {
    /// `vo.json` id.
    pub id: i64,
    /// Subtitle in [`TEXT_LANGUAGE`]; None: no unique text.
    pub text: Option<String>,
    /// File stem of the line's audio file (lower case); None: no unique file.
    pub voice: Option<String>,
}

/// The installed voice lines by `Key` and by numeric `vo.json` `id`.
#[derive(Clone, Debug, Default)]
pub struct TalkTexts {
    by_key: HashMap<String, VoLine>,
    by_id: HashMap<u16, VoLine>,
}

/// Byte length of a leading control number: ASCII digits followed directly by text or a line break (0 otherwise).
fn control_digits(raw: &str) -> usize {
    let n = raw.bytes().take_while(u8::is_ascii_digit).count();
    match raw[n..].chars().next() {
        Some(c) if n > 0 && (c == '\n' || c == '\r' || !c.is_whitespace()) => n,
        _ => 0,
    }
}

/// The subtitle of one `vo.json` entry in `lang` (module note); None: no text.
fn caption_of(entry: &serde_json::Value, lang: &str) -> Option<String> {
    let raw = entry.get(lang)?.as_str()?;
    let n = control_digits(raw);
    let other = n > 0
        && entry.as_object().is_some_and(|o| o.iter().any(|(k, v)| k != lang && k != "id" && k != "Key" && v.as_str().is_some_and(|s| control_digits(s) > 0)));
    let body = if other { &raw[n..] } else { raw };
    let s = body.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

/// File name without folder and extension, lower case.
fn file_stem(file: &str) -> String {
    let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_ascii_lowercase()
}

fn json_array(bytes: &[u8], what: &str) -> Result<Vec<serde_json::Value>, String> {
    let text = String::from_utf8_lossy(bytes);
    match serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) {
        Ok(serde_json::Value::Array(v)) => Ok(v),
        Ok(_) => Err(format!("{what}: not an array")),
        Err(e) => Err(format!("{what}: {e}")),
    }
}

/// The NPC quest speech by the numeric string id a 0x27 offer names
/// (`QuestText::string_id`, the installed `vo.json` `id`). An id with two rows has no text.
fn quest_captions(strings: &[u8]) -> Result<HashMap<u16, Option<String>>, String> {
    let mut captions = HashMap::new();
    for entry in json_array(strings, VO_STRINGS)? {
        let Some(id) = entry.get("id").and_then(|id| id.as_u64()).and_then(|id| u16::try_from(id).ok()) else { continue };
        captions.entry(id).and_modify(|previous| *previous = None)
            .or_insert_with(|| entry.get("Key").and_then(|key| key.as_str()).filter(|key| !key.is_empty())
                .and_then(|_| caption_of(&entry, TEXT_LANGUAGE)));
    }
    Ok(captions)
}

/// The installed quest speech text of string id `id` in [`TEXT_LANGUAGE`] (read once); None without a unique row.
pub(crate) fn quest_caption(id: u16) -> Option<&'static str> {
    static CAPTIONS: OnceLock<HashMap<u16, Option<String>>> = OnceLock::new();
    let files = d2r_assets::gamefiles::active()?;
    CAPTIONS.get_or_init(|| {
        let captions = files.read(VO_STRINGS).map_err(|e| e.to_string()).and_then(|bytes| quest_captions(&bytes));
        captions.unwrap_or_else(|e| {
            eprintln!("d2r-client: quest speech text not read ({e})");
            HashMap::new()
        })
    }).get(&id).and_then(|text| text.as_deref())
}

impl TalkTexts {
    /// `vo.json` and `metadata-audio-vo.json` bytes -> lines by key (module note).
    pub fn parse(strings: &[u8], metadata: &[u8], lang: &str) -> Result<Self, String> {
        // id -> distinct audio stems
        let mut stems: HashMap<i64, Vec<String>> = HashMap::new();
        for e in json_array(metadata, VO_METADATA)? {
            let (Some(id), Some(file)) = (e.get("Id").and_then(|x| x.as_i64()), e.get("AudioFileName").and_then(|x| x.as_str())) else { continue };
            let stem = file_stem(file);
            let list = stems.entry(id).or_default();
            if !stem.is_empty() && !list.contains(&stem) {
                list.push(stem);
            }
        }
        let mut by_key: HashMap<String, VoLine> = HashMap::new();
        let mut by_id: HashMap<u16, VoLine> = HashMap::new();
        for e in json_array(strings, VO_STRINGS)? {
            let (Some(id), Some(key)) = (e.get("id").and_then(|x| x.as_i64()), e.get("Key").and_then(|x| x.as_str())) else { continue };
            let voice = stems.get(&id).filter(|v| v.len() == 1).map(|v| v[0].clone());
            let line = VoLine { id, text: caption_of(&e, lang), voice };
            if let Ok(id16) = u16::try_from(id) {
                by_id.entry(id16).or_insert_with(|| line.clone());
            }
            match by_key.get_mut(key) {
                Some(old) if *old != line => {
                    if old.text != line.text {
                        old.text = None;
                    }
                    if old.voice != line.voice {
                        old.voice = None;
                    }
                }
                Some(_) => {}
                None => {
                    by_key.insert(key.to_owned(), line);
                }
            }
        }
        Ok(TalkTexts { by_key, by_id })
    }

    pub fn line(&self, key: &str) -> Option<&VoLine> {
        self.by_key.get(key)
    }

    /// Look up a `vo.json` subtitle/voice line by numeric classic string id.
    pub fn line_by_id(&self, id: u16) -> Option<&VoLine> {
        self.by_id.get(&id)
    }

    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }
}

/// The installed voice lines, read once from the active game files; None (logged once) when they cannot be read.
/// Before the game files are active nothing is read or kept.
pub fn installed() -> Option<&'static TalkTexts> {
    static TEXTS: OnceLock<Option<TalkTexts>> = OnceLock::new();
    let files = d2r_assets::gamefiles::active()?;
    TEXTS
        .get_or_init(|| {
            let read = |rel: &str| files.read(rel).map_err(|e| format!("{rel}: {e}"));
            match read(VO_STRINGS).and_then(|s| read(VO_METADATA).map(|m| (s, m))).and_then(|(s, m)| TalkTexts::parse(&s, &m, TEXT_LANGUAGE)) {
                Ok(t) => Some(t),
                Err(e) => {
                    eprintln!("d2r-client: NPC talk lines not read ({e}); a said line shows no text and plays no voice");
                    None
                }
            }
        })
        .as_ref()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TalkRowView {
    pub row: TalkRow,
    /// Classic string id of the row text (a topic: the server's string id).
    pub string_id: u16,
    /// Introduction, Gossip and Back; quest topics are drawn unavailable.
    pub available: bool,
}

/// The line the NPC says now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeechView {
    /// The mode captured at this line's start, shared with the audio follower.
    pub mode: crate::item_sounds::npc_talk::NpcSpeech,
    pub kind: SpeechKind,
    /// Classic string index and key of the line.
    pub string: u16,
    pub key: &'static str,
    /// Installed subtitle; None: not found (nothing is drawn).
    pub text: Option<String>,
    /// Installed audio file stem of the line (sound plays the sounds.txt row with that `FileName` stem); None:
    /// not found.
    pub voice: Option<String>,
}

/// The open Talk submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TalkView {
    /// Shown while no line is said; the rows do nothing during a line.
    pub rows: Vec<TalkRowView>,
    pub speech: Option<SpeechView>,
    /// `NpcMenuSession::talk_changes`: a change is a new Talk state within the same menu open (the presenter allows
    /// the next choice and ends each line once).
    pub changes: u32,
}

/// Expose server-offered `0x27` kind-2 quest topics as selectable Talk rows
/// and resolve their localized titles & voice captions from D2R string tables. `D2R_NPC_QUEST_TOPICS=0` off.
pub fn npc_quest_topics_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_NPC_QUEST_TOPICS").map_or(true, |v| v.trim() != "0"))
}

/// The Talk submenu of the session right now; None while it is closed.
pub fn build(session: &NpcMenuSession, texts: Option<&TalkTexts>, mode: crate::item_sounds::npc_talk::NpcSpeech) -> Option<TalkView> {
    let open = session.talk_open()?;
    let topics_on = npc_quest_topics_on();
    let mut seen_topics = std::collections::HashSet::new();
    let rows = session
        .talk_rows()?
        .into_iter()
        .filter(|row| match row {
            TalkRow::Topic(id) if topics_on => *id != 0 && seen_topics.insert(*id),
            _ => true,
        })
        .map(|row| TalkRowView {
            row,
            string_id: row.string_id(),
            available: row.available() || (topics_on && matches!(row, TalkRow::Topic(_))),
        })
        .collect();
    let speech = match open.state {
        TalkState::Rows => None,
        TalkState::Speaking(s) => {
            let found = texts.and_then(|t| {
                if s.line.key.is_empty() {
                    t.line_by_id(s.line.string)
                } else {
                    t.line(s.line.key)
                }
            });
            Some(SpeechView {
                mode,
                kind: s.kind,
                string: s.line.string,
                key: s.line.key,
                text: found.and_then(|l| l.text.clone()),
                voice: found.and_then(|l| l.voice.clone()),
            })
        }
    };
    Some(TalkView { rows, speech, changes: session.talk_changes() })
}

#[cfg(test)]
mod tests {
    //! Synthetic JSON and 0x27 fixtures use the installed column layout and placeholder GUIDs and seeds.
    use super::*;
    use d2_gs::npc_menu::NpcInfo;
    use d2_gs::npc_menu::talk::TalkFacts;

    const VO: &str = r#"[
        {"id": 1, "Key": "AkaraIntroSorGossip1", "enUS": "45Fixture intro\nline.", "deDE": "52Fixtur"},
        {"id": 2, "Key": "AkaraIntroGossip1", "enUS": "1 apple", "deDE": "ein Apfel"},
        {"id": 3, "Key": "Twice", "enUS": "a"},
        {"id": 4, "Key": "Twice", "enUS": "b"}
    ]"#;
    const META: &str = r#"[
        {"Id": 1, "AudioFileName": "act1\\akara\\Aka_act1_intro_sor.flac", "Speaker": "Akara"},
        {"Id": 2, "AudioFileName": "act1/akara/aka_act1_intro.flac"},
        {"Id": 2, "AudioFileName": "act1/akara/aka_act1_intro_alt.flac"}
    ]"#;

    #[test]
    fn clientitems_quest_captions_by_unique_numeric_id() {
        let vo = r#"[
            {"id": 11, "Key": "AkaraIntroGossip1", "enUS": "Akara line."},
            {"id": 24, "Key": "Dup", "enUS": "a"},
            {"id": 24, "Key": "Dup2", "enUS": "b"},
            {"id": 30, "Key": "", "enUS": "keyless"}
        ]"#;
        let captions = quest_captions(vo.as_bytes()).unwrap();
        assert_eq!(captions.get(&11).cloned().flatten().as_deref(), Some("Akara line."));
        assert_eq!(captions.get(&24), Some(&None), "an ambiguous id has no text");
        assert_eq!(captions.get(&30), Some(&None), "a row without a key has no text");
        assert!(!captions.contains_key(&99));
    }

    #[test]
    fn lines_by_key_with_caption_and_voice() {
        let t = TalkTexts::parse(VO.as_bytes(), META.as_bytes(), TEXT_LANGUAGE).unwrap();
        let sor = t.line("AkaraIntroSorGossip1").unwrap();
        assert_eq!((sor.id, sor.text.as_deref(), sor.voice.as_deref()), (1, Some("Fixture intro line."), Some("aka_act1_intro_sor")));
        let general = t.line("AkaraIntroGossip1").unwrap();
        assert_eq!((general.text.as_deref(), general.voice.as_deref()), (Some("1 apple"), None), "a digit before a space stays; two files: no voice");
        assert_eq!(t.line("Twice").and_then(|l| l.text.as_deref()), None);
        assert!(t.line("Missing").is_none());
        assert!(TalkTexts::parse(b"{}", META.as_bytes(), TEXT_LANGUAGE).is_err());
    }

    #[test]
    fn the_talk_view_follows_the_session() {
        let texts = TalkTexts::parse(VO.as_bytes(), META.as_bytes(), TEXT_LANGUAGE).unwrap();
        let mut s = NpcMenuSession::new();
        s.enable_talk(true);
        let info = NpcInfo { unit_type: 1, guid: 40, count: 1, messages: [(2, 0x3001), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0)] };
        s.on_npc_info(&info, |_| Some(148)).unwrap();
        assert!(build(&s, Some(&texts), Default::default()).is_none());
        s.talk(40).unwrap();
        let v = build(&s, Some(&texts), Default::default()).unwrap();
        let rows: Vec<(TalkRow, u16, bool)> = v.rows.iter().map(|r| (r.row, r.string_id, r.available)).collect();
        let topic_avail = npc_quest_topics_on();
        assert_eq!(rows, [(TalkRow::Introduction, 0x0D47, true), (TalkRow::Gossip, 0x0D43, true), (TalkRow::Topic(0x3001), 0x3001, topic_avail), (TalkRow::Back, 0x0D48, true)]);
        assert!(v.speech.is_none());
        let opened_at = v.changes;
        let none = |_: u8| -> Option<bool> { None };
        s.talk_choose(40, TalkRow::Introduction, 1, &TalkFacts { player_class: 1, quest_done: &none }).unwrap();
        let mode = crate::item_sounds::npc_talk::NpcSpeech::AudioOnly;
        let sp = build(&s, Some(&texts), mode).unwrap().speech.unwrap();
        assert_eq!(sp.mode, mode);
        assert_eq!((sp.kind, sp.string, sp.key), (SpeechKind::Introduction, 12, "AkaraIntroSorGossip1"));
        assert_eq!((sp.text.as_deref(), sp.voice.as_deref()), (Some("Fixture intro line."), Some("aka_act1_intro_sor")));
        assert_eq!(build(&s, None, Default::default()).unwrap().speech.unwrap().text, None, "no installed lines: no text");
        assert!(build(&s, None, Default::default()).unwrap().changes != opened_at, "the line is a new Talk state");
        s.speech_done(40);
        assert!(build(&s, Some(&texts), Default::default()).unwrap().speech.is_none());
        // Selecting a server-offered 0x27 topic resolves subtitle+voice by id.
        let info_topic = NpcInfo { unit_type: 1, guid: 41, count: 1, messages: [(2, 1), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0)] };
        s.on_npc_info(&info_topic, |_| Some(148)).unwrap();
        s.talk(41).unwrap();
        s.talk_choose_with_topics(41, TalkRow::Topic(1), 1, &TalkFacts { player_class: 1, quest_done: &none }).unwrap();
        let sp_topic = build(&s, Some(&texts), mode).unwrap().speech.unwrap();
        assert_eq!((sp_topic.string, sp_topic.text.as_deref(), sp_topic.voice.as_deref()), (1, Some("Fixture intro line."), Some("aka_act1_intro_sor")));
    }
}
