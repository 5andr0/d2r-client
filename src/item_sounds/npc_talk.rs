//! NPC Talk lines (Introduction / Gossip) through the item sound player (sound, 2026-11-27): the installed voice
//! of each said line plays once, under the NPC Speech option, and the option decides whether its subtitle shows.
//!
//! FEED (stash-panel, `d2_gs::npc_menu::talk`, `crate::npc_menu_view::talk`):
//! - A said line is the session's `TalkState::Speaking(speech)`.
//! - Its identity is the server interaction (`NpcMenuSession::opens`) plus the Talk change that started it
//!   (`NpcMenuSession::talk_changes`, the presenter's `TalkView::changes`).
//! - The installed text and voice stem come from `TalkTexts::line(speech.line.key)` (`vo.json` key, then the
//!   `metadata-audio-vo.json` `AudioFileName` stem).
//!
//! VOICE (installed tables, read locally with CascLib on 3.3.93847, all 59 keys of the six staged records):
//! - Each stem names two sounds.txt rows whose `FileName` has that stem:
//!   - the classic row on `vo/eax/dialog_sd`, which redirects to the HD row
//!     (`akara_act1_intro_sor` -> `akara_act1_intro_sor_hd`);
//!   - the HD row itself on `vo/eax/dialog_hd`.
//! - Both rows have `Group Size` 0, `Stop Inst` 1, `IsLocal` 1 and `Stream` 1. The file is under
//!   `data/local/sfx/act1/<npc>/...` (the row's second path).
//! - The line plays that one HD row: all stem rows must resolve to a single row whose group is that row alone.
//!   Otherwise no voice plays (no row, two rows, or a group that could pick another take).
//! - No invented clip and no fallback row: a key without a unique installed text or voice is silent and logged once.
//! - It plays on the NPC unit like the 0x2C rows (`CueAt::Item`: centred, no listener model). UNRESOLVED and not
//!   applied:
//!   - the HD row's `Solo` 1;
//!   - `Tracking` 1 (follows the unit);
//!   - `Falloff` 4.
//!
//! Once per spoken line ([`ItemSounds::npc_talk`] on each network pass):
//! - A new said line starts its voice once. The same line seen again plays nothing, whether on the next pass, from a
//!   republished view or from a second call in one pass.
//! - The same Gossip line chosen again after its end is a new said line (a new Talk change) and plays again. Classic:
//!   Gossip repeats its line until the next game.
//! - A new line or speaker stops the previous voice. `Stop Inst` 1 also stops a prior instance of the same row.
//! - [`ItemSounds::npc_talk`] itself never stops a voice on a line's end; the host's end hook does (below).
//!
//! END OF A LINE ([`ItemSounds::npc_talk_end`], called by play.rs after the session entry point that ended it):
//! - Legacy behavior, with D2R parity unverified: dismissing or skipping a line, player death or ending
//!   an NPC interaction (0x30) stops speech. Cancellation, closing panels, a missing NPC or leaving town
//!   can end the interaction.
//! - The connected client stops the line on speech-box dismissal, a successful cancel write, or retirement
//!   of the confirmed NPC binding. Act load stops any Talk voice from the previous act.
//! - The world-event stops are connected client lifecycle policy. Retail removal and act-load playback remain
//!   unverified. The classic voice plays on the player unit.
//! - Stops use the mixer's existing interpretation of the row's `Fade Out`.
//! - The classic fade-out of every other speech-range sound on a new speech is not applied: the D2R range is
//!   UNRESOLVED. Only the earlier line's voice stops.
//! - A hook for another NPC, for no said line, or repeated for the same line does nothing more.
//!
//! NPC SPEECH OPTION (the viewer's `npc_speech` option, same states, same switch, same default):
//! - States in the installed panel order: 0 Audio Only, 1 Text Only, 2 Audio and Text. The settings file key is
//!   "NPC Speech".
//! - The shared options store loads the saved choice and the per-run `D2R_AUDIO_NPC_SPEECH` override.
//!   A line captures the effective choice when it starts and publishes it with its subtitle.
//! - Text Only: no voice. Audio Only: the voice plays and no subtitle shows ([`shown_subtitle`], for the presenter).
//!   HYPOTHESIS from the option's tooltip; not checked in the game.
//! - A line whose subtitle does not show has no box to click. Its end is the voice's end: [`ItemSounds::npc_talk`]
//!   returns the NPC once, when that line's voice is not playing any more (it ended, or it never started), and the
//!   host ends the line (`NpcMenuSession::speech_done`). How the game ends an Audio Only line is UNRESOLVED.

use std::sync::{Arc, RwLock};

use d2r_ui::options::store::{self, audio, file::FileBackend};
pub use audio::NpcSpeech;
use d2_gs::npc_menu::NpcMenuSession;
use d2_gs::npc_menu::talk::TalkState;

use super::ItemSounds;
use crate::npc_menu_view::talk::TalkTexts;

/// Load the same options document the viewer uses, before the gameplay mixer and window start.
pub fn load_settings() {
    let _ = settings_store();
}

/// The process's one options store: the realm lobby, every attached game and the standalone game window edit and
/// read it. It is the installed store, or the user's document loaded and installed now.
///
/// The lobby used to keep its own store next to the one the first game installed, and
/// a later game kept that first store. Each saves its whole document, so a Show Item Level change made in a game was
/// written back to its old value by the next lobby Apply, and a lobby change never reached a later game.
pub fn settings_store() -> store::Shared {
    shared_settings(|| store::global().cloned(), store::install, || {
        store::Store::load(Box::new(FileBackend::user()), |key| std::env::var(key).ok())
    })
}

/// [`settings_store`] over its process slot: `load` runs only while nothing is installed.
pub(crate) fn shared_settings(
    installed: impl Fn() -> Option<store::Shared>,
    install: impl FnOnce(store::Shared) -> bool,
    load: impl FnOnce() -> store::Store,
) -> store::Shared {
    if let Some(shared) = installed() {
        return shared;
    }
    let loaded = load();
    if let Some(error) = &loaded.last_error {
        eprintln!("d2r-client settings: {error}");
    }
    let shared = Arc::new(RwLock::new(loaded));
    if install(shared.clone()) {
        shared
    } else {
        // Another thread installed first: use that one, never a second store.
        installed().unwrap_or(shared)
    }
}

fn npc_speech() -> NpcSpeech {
    store::global().and_then(|shared| shared.read().ok().map(|s| audio::npc_speech(&s)))
        .unwrap_or_default()
}

/// Whether the Options `NPC Speech` toggle allows NPC voices
/// (`AudioOnly` or `AudioAndText`; false under `TextOnly`). Used by greetings too.
pub fn npc_speech_audio() -> bool {
    npc_speech().audio()
}

/// Whether the Options `NPC Speech` toggle allows NPC subtitles/text
/// (`TextOnly` or `AudioAndText`; false under `AudioOnly`).
pub fn npc_speech_text() -> bool {
    npc_speech().text()
}

/// The subtitle the presenter draws for a said line's installed text (`SpeechView::text`) under `mode`: None under
/// Audio Only, or without an installed text. A line without a shown subtitle is ended by its voice (module note).
pub fn shown_subtitle(text: Option<&str>, mode: NpcSpeech) -> Option<&str> {
    text.filter(|_| mode.text())
}

/// One said line: the NPC, the server interaction (`NpcMenuSession::opens`) and the Talk change that started it
/// (`NpcMenuSession::talk_changes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaidLine {
    pub npc: u32,
    pub opened: u32,
    pub change: u32,
}

/// What the follower did with a said line (the log and the fixtures).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // the fields are read by the fixtures
pub enum TalkVoiceEvent {
    /// The line's voice started (the sounds.txt row).
    Started { line: SaidLine, row: String },
    /// Text Only: no voice.
    TextOnly { line: SaidLine },
    /// No voice for the line (no installed voice, no unique row, no player or output): why.
    NoVoice { line: SaidLine, why: String },
    /// A line's voice was stopped by a replacement or a confirmed end.
    Stopped { line: SaidLine },
    /// A line without a shown subtitle ended with its voice: the host ends it.
    Ended { line: SaidLine },
}

/// The Talk voice state of [`ItemSounds`].
#[derive(Default)]
pub struct TalkVoice {
    /// The last said line seen; it never plays again.
    said: Option<SaidLine>,
    /// The captured mode also goes to the presenter for this line.
    mode: NpcSpeech,
    /// Its subtitle shows (the presenter ends it); false: its voice ends it.
    text_shown: bool,
    /// Its end was reported or handled (once per line).
    ended: bool,
    /// The voice of the last said line, while it may play.
    pub(super) voice: Option<(SaidLine, u64)>,
    #[cfg(test)]
    pub(super) log: Vec<TalkVoiceEvent>,
}

/// File name without folder and extension, lower case (`act1\akara\Aka_act1_intro.flac` -> `aka_act1_intro`).
fn file_stem(file: &str) -> String {
    let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_ascii_lowercase()
}

/// The one sounds.txt row a voice stem plays (module note): every row whose `FileName` has the stem resolves to the
/// same row, whose group is that row alone.
pub fn talk_row(bank: &d2r_audio::tables::Bank, stem: &str) -> Result<String, String> {
    let mut bases: Vec<usize> = Vec::new();
    for row in bank.rows.iter().filter(|r| file_stem(&r.file_name) == stem) {
        let r = bank.resolve(&row.sound)?;
        if r.count != 1 {
            return Err(format!("{} plays a group of {} rows", row.sound, r.count));
        }
        if !bases.contains(&r.base) {
            bases.push(r.base);
        }
    }
    match bases.as_slice() {
        [base] => {
            let resolved = &bank.rows[*base];
            // Reject CASC placeholder rows (`none.flac` such as `alkor_act3_gossip_10_hd`, or Vol 0/0).
            if resolved.file_name.trim().is_empty()
                || resolved.file_name.trim().eq_ignore_ascii_case("none.flac")
                || (resolved.volume_min == 0 && resolved.volume_max == 0)
            {
                return Err(format!("{} resolves to silent placeholder {:?}", resolved.sound, resolved.file_name));
            }
            Ok(resolved.sound.clone())
        }
        [] => Err(format!("no sounds.txt row has the file stem {stem:?}")),
        _ => Err(format!("{} sounds.txt rows have the file stem {stem:?}", bases.len())),
    }
}

impl ItemSounds {
    /// Follow the Talk submenu on every network pass (play.rs `tick`, after the actions and packets). Starts the said
    /// line's installed voice once (module note). `texts` is asked only when a new line is said.
    ///
    /// Returns the NPC once when a line without a shown subtitle has no voice playing any more; the host ends it
    /// (`NpcMenuSession::speech_done`).
    pub fn npc_talk<'t>(&mut self, session: &NpcMenuSession, texts: impl FnOnce() -> Option<&'t TalkTexts>) -> Option<u32> {
        self.follow_npc_talk(session, texts, npc_speech)
    }

    /// The mode captured by the audio follower for the currently published Talk line.
    pub fn npc_talk_mode(&self, session: &NpcMenuSession) -> NpcSpeech {
        self.talk.said.filter(|line| {
            line.opened == session.opens() && line.change == session.talk_changes()
        }).map_or_else(NpcSpeech::default, |_| self.talk.mode)
    }

    /// [`Self::npc_talk`] under `mode`.
    #[cfg(test)]
    pub fn npc_talk_with<'t>(&mut self, session: &NpcMenuSession, texts: impl FnOnce() -> Option<&'t TalkTexts>, mode: NpcSpeech) -> Option<u32> {
        self.follow_npc_talk(session, texts, || mode)
    }

    fn follow_npc_talk<'t>(&mut self, session: &NpcMenuSession, texts: impl FnOnce() -> Option<&'t TalkTexts>, mode: impl FnOnce() -> NpcSpeech) -> Option<u32> {
        // A new confirmed menu replaces the old interaction even before it says a line.
        if let Some(open) = session.open()
            && self.talk.said.is_some_and(|line| (line.npc, line.opened) != (open.npc, session.opens()))
        {
            self.talk_stop_voice();
            self.talk.said = None;
        }
        let Some(TalkState::Speaking(speech)) = session.talk_open().map(|t| t.state) else { return None };
        let line = SaidLine { npc: speech.npc, opened: session.opens(), change: session.talk_changes() };
        if self.talk.said != Some(line) {
            let mode = mode();
            self.talk_stop_voice();
            self.quest_voice_stop();
            self.talk.said = Some(line);
            self.talk.mode = mode;
            self.talk.ended = false;
            let found = texts().and_then(|t| {
                if speech.line.key.is_empty() {
                    t.line_by_id(speech.line.string)
                } else {
                    t.line(speech.line.key)
                }
            });
            let text = found.and_then(|l| l.text.as_deref());
            self.talk.text_shown = shown_subtitle(text, mode).is_some();
            if !mode.audio() {
                self.talk_note(TalkVoiceEvent::TextOnly { line });
            } else {
                let label = if speech.line.key.is_empty() {
                    format!("topic#{}", speech.line.string)
                } else {
                    speech.line.key.to_owned()
                };
                match found.and_then(|l| l.voice.clone()) {
                    Some(stem) => self.talk_start(line, &label, &stem),
                    None => self.talk_silent(line, format!("{label}: no unique installed voice file (vo.json / metadata-audio-vo.json)")),
                }
            }
        }
        if self.talk.text_shown || self.talk.ended || self.talk_voice_playing() {
            return None;
        }
        self.talk.ended = true;
        self.talk_note(TalkVoiceEvent::Ended { line });
        Some(line.npc)
    }

    /// Stop the current line after its box, interaction, or confirmed NPC binding closes.
    pub fn npc_talk_end(&mut self, npc: u32) {
        if self.talk.said.is_some_and(|line| line.npc == npc) {
            self.talk.ended = true;
            self.talk_stop_voice();
        }
    }

    /// A confirmed act load retires any Talk voice, even when the old menu binding is already gone.
    pub fn npc_talk_reset_act(&mut self) {
        if let Some(line) = self.talk.said {
            self.npc_talk_end(line.npc);
        }
    }

    /// Stop any playing NPC Talk/Gossip voice (e.g. when a new NPC greeting starts).
    pub fn npc_talk_stop_any(&mut self) {
        if let Some(line) = self.talk.said {
            self.npc_talk_end(line.npc);
        } else {
            self.talk_stop_voice();
        }
    }

    fn talk_start(&mut self, line: SaidLine, key: &str, stem: &str) {
        use d2r_audio::items::play::Played;
        let Some(p) = &mut self.player else {
            return self.talk_silent(line, format!("{key}: no item sound player ({})", self.status));
        };
        let row = match talk_row(&p.bank, stem) {
            Ok(row) => row,
            Err(why) => return self.talk_silent(line, format!("{key}: {why}")),
        };
        let played = p.play(&row, d2r_audio::items::CueAt::Item);
        let outcome = match &played {
            Played::Started { voice, .. } => Ok(*voice),
            Played::Silent { why, .. } => Err(why.clone()),
            Played::Delayed { .. } => Err("delayed".to_owned()),
        };
        // `report` prints a silent reason once and applies the instance flags (`admit` may drop the voice: a voice
        // that does not play has ended)
        let admitted = self.report_inner(vec![played], false);
        match outcome {
            Ok(voice) => {
                self.talk.voice = Some((line, voice));
                if admitted {
                    self.talk_note(TalkVoiceEvent::Started { line, row });
                } else {
                    self.talk_note(TalkVoiceEvent::NoVoice { line, why: format!("{key}: {row}: deferred") });
                }
            }
            Err(why) => self.talk_note(TalkVoiceEvent::NoVoice { line, why: format!("{key}: {row}: {why}") }),
        }
    }

    fn talk_silent(&mut self, line: SaidLine, why: String) {
        self.say(format!("npc talk sounds: {why}: no voice"));
        self.talk_note(TalkVoiceEvent::NoVoice { line, why });
    }

    /// A new line or a confirmed end stops the line's voice if it still plays (module note).
    fn talk_stop_voice(&mut self) {
        let Some((line, voice)) = self.talk.voice.take() else { return };
        let Some(mixer) = self.mixer.clone() else { return };
        let Ok(mut m) = mixer.lock() else { return };
        if m.playing(voice) {
            m.stop(voice);
            drop(m);
            if super::sound_trace() {
                eprintln!("sound trace: stopped voice {voice}");
            }
            self.talk_note(TalkVoiceEvent::Stopped { line });
        }
    }

    fn talk_voice_playing(&self) -> bool {
        let Some((_, voice)) = self.talk.voice else { return false };
        self.mixer.as_ref().and_then(|m| m.lock().ok()).is_some_and(|m| m.playing(voice))
    }

    fn talk_note(&mut self, event: TalkVoiceEvent) {
        #[cfg(test)]
        self.talk.log.push(event);
        #[cfg(not(test))]
        let _ = event;
    }
}

#[cfg(test)]
mod settings_tests {
    use super::shared_settings;
    use d2r_ui::options::Options;
    use d2r_ui::options::store::{self, Backend, Store, gameplay::ids::{CHAT_FONT_SIZE, SHOW_ITEM_LEVEL}};
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};

    /// The user's settings folder in memory: every store over it reads and writes the same documents.
    #[derive(Clone, Default)]
    struct Disk(Arc<Mutex<HashMap<String, String>>>);

    impl Backend for Disk {
        fn read(&self, name: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(name).cloned())
        }
        fn write(&mut self, name: &str, text: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(name.to_owned(), text.to_owned());
            Ok(())
        }
        fn describe(&self) -> String {
            "memory disk".into()
        }
    }

    /// The realm lobby and every game of one process edit one store. The Show Item
    /// Level switch turned off in a game survives the next lobby Apply of another option, and turning it back on in
    /// the lobby reaches the next game's window.
    #[test]
    fn lobby_and_games_share_one_settings_store() {
        let disk = Disk::default();
        let slot: OnceLock<store::Shared> = OnceLock::new();
        let loads = Cell::new(0);
        let settings = || {
            shared_settings(|| slot.get().cloned(), |shared| slot.set(shared).is_ok(), || {
                loads.set(loads.get() + 1);
                Store::load(Box::new(disk.clone()), |_| None)
            })
        };
        // realm_ui start, then `PlayNetwork::prepare` of two games in the same process.
        let (lobby_store, first_game, second_game) = (settings(), settings(), settings());
        assert_eq!(loads.get(), 1, "the document is loaded once per process");
        assert!(Arc::ptr_eq(&lobby_store, &first_game) && Arc::ptr_eq(&first_game, &second_game));

        let host = |shared| {
            let mut options = Options::new(shared);
            options.set_host(crate::ui::support::CLIENT);
            options
        };
        let mut lobby = host(lobby_store);
        let mut game = host(first_game);
        assert!(game.store.read().unwrap().get_bool(SHOW_ITEM_LEVEL), "default on");

        game.begin_edit();
        assert!(game.store.write().unwrap().set(SHOW_ITEM_LEVEL, false.into()));
        game.apply();
        assert!(game.last_error.is_none());

        lobby.begin_edit();
        assert!(!lobby.store.read().unwrap().get_bool(SHOW_ITEM_LEVEL), "the lobby shows the game's change");
        assert!(lobby.store.write().unwrap().set(CHAT_FONT_SIZE, 2.into()));
        lobby.apply();
        assert!(lobby.last_error.is_none());
        let saved = Store::load(Box::new(disk.clone()), |_| None);
        assert!(!saved.get_bool(SHOW_ITEM_LEVEL), "the lobby Apply keeps the game's Show Item Level");
        assert_eq!(saved.get_i64(CHAT_FONT_SIZE), 2);

        lobby.begin_edit();
        assert!(lobby.store.write().unwrap().set(SHOW_ITEM_LEVEL, true.into()));
        lobby.apply();
        let next = host(second_game);
        assert!(next.store.read().unwrap().get_bool(SHOW_ITEM_LEVEL), "the next game reads the lobby's change");
        assert!(Store::load(Box::new(disk), |_| None).get_bool(SHOW_ITEM_LEVEL));
    }

    /// The realm lobby's options window lives across games while each game opens its own. A Controls
    /// rebinding applied in a game survives the next lobby Apply of another option in the client's bindings
    /// document, and so do the game's audio, video and chat options. The lobby window shows the game's binding when
    /// it opens again, and its own rebinding reaches the next game's window.
    #[test]
    fn a_lobby_apply_keeps_the_bindings_a_game_applied() {
        use d2r_ui::bindings::{Input, COMMANDS};
        use d2r_ui::options::store::{ids::SOUND, video::ids::VSYNC};
        let disk = Disk::default();
        let slot: OnceLock<store::Shared> = OnceLock::new();
        let settings = || {
            shared_settings(|| slot.get().cloned(), |shared| slot.set(shared).is_ok(), || {
                Store::load(Box::new(disk.clone()), |_| None)
            })
        };
        let host = |shared| {
            let mut options = Options::new(shared);
            options.set_host(crate::ui::support::CLIENT);
            options
        };
        // the bindings document as the next start of the client reads it
        let on_disk = || host(Arc::new(std::sync::RwLock::new(Store::load(Box::new(disk.clone()), |_| None))));
        let row = |id: &str| COMMANDS.iter().position(|c| c.id == id).unwrap();
        let (open, show) = (row("loot_filter"), row("show_items_unfiltered"));
        let (f9, mouse4) = (Input::Key(0x78), Input::Mouse(4));

        let mut lobby = host(settings());
        let mut game = host(settings());
        game.begin_edit();
        game.start_capture(open, 1);
        game.capture_key(f9);
        let vsync = !game.store.read().unwrap().get_bool(VSYNC);
        {
            let mut s = game.store.write().unwrap();
            assert!(s.set(SOUND, 41.into()) && s.set(VSYNC, vsync.into()) && s.set(CHAT_FONT_SIZE, 0.into()));
        }
        game.apply();
        assert!(game.last_error.is_none(), "{:?}", game.last_error);
        assert_eq!(on_disk().bindings().get(open, 1), Some(f9));

        lobby.begin_edit();
        assert_eq!(lobby.edit.get(open, 1), Some(f9), "the lobby window shows the game's binding");
        assert!(!lobby.dirty());
        assert!(lobby.store.write().unwrap().set(SHOW_ITEM_LEVEL, false.into()));
        lobby.apply();
        assert!(lobby.last_error.is_none(), "{:?}", lobby.last_error);
        let reread = on_disk();
        assert_eq!(reread.bindings().get(open, 1), Some(f9), "the lobby Apply keeps the game's binding");
        let s = reread.store.read().unwrap();
        assert_eq!((s.get_i64(SOUND), s.get_bool(VSYNC), s.get_i64(CHAT_FONT_SIZE)), (41, vsync, 0));
        assert!(!s.get_bool(SHOW_ITEM_LEVEL));
        drop(s);

        lobby.begin_edit();
        lobby.start_capture(show, 1);
        lobby.capture_key(mouse4);
        lobby.apply();
        let next = host(settings());
        assert_eq!((next.bindings().get(open, 1), next.bindings().get(show, 1)), (Some(f9), Some(mouse4)));
        assert_eq!(on_disk().bindings().get(show, 1), Some(mouse4));
    }

    /// A store installed by another thread between the check and the install is the one returned.
    #[test]
    fn a_lost_install_race_returns_the_installed_store() {
        let winner: store::Shared = Arc::new(std::sync::RwLock::new(Store::memory()));
        let checked = Cell::new(false);
        let got = shared_settings(
            || checked.replace(true).then(|| winner.clone()),
            |_| false,
            Store::memory,
        );
        assert!(Arc::ptr_eq(&got, &winner));
    }
}
