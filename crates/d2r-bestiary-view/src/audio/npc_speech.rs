//! The Audio page option "NPC Speech" (sound side; the panel row and its store belong to ui).
//!
//! Installed speech settings
//! - `data/global/ui/layouts/soundoptionspanelhd.json`: `Row NPCSpeech`, CarouselWidget `NPCSpeech` (label `@NPCSpeechHD`)
//!   with `onUpdateMessage` `OptionsPanelMessage:SetNPCSpeech` and three states in this order:
//!   `OptionsMenuNPCSpeechAudioOnly`, `OptionsMenuNPCSpeechTextOnly`, `OptionsMenuNPCSpeechAudioAndText`.
//! - `data/local/lng/strings/ui.json`: "Audio Only", "Text Only", "Audio and Text"; tooltip `OptionsMenuNPCSpeechTooltip`
//!   "Controls the voice audio and/or visual text for non-player character (NPC) conversation dialog."
//! - The game's settings file (`Settings.json`) keeps it as the key "NPC Speech", an integer in the panel order
//!   (0 = Audio Only, 1 = Text Only, 2 = Audio and Text; the test host has 2). The same file keeps the separate keys
//!   "Subtitles" (quest and cinematic subtitles), "GreetingsSubtitles" (the NPC greeting text in chat), "Text to
//!   Speech" and "VoiceLanguage"; none of them is this option.
//! - `data/global/excel/sounds.txt`: every NPC voice line plays on the channel `vo/eax/dialog_hd` / `_sd` (1150 rows
//!   each); hero lines use `vo/eax/player-dialog_*`, boss lines `vo/eax/boss-dialog_*`. On the NPC channel, rows named
//!   `<npc>_act<N>_...` are the conversation lines (intro, gossip, quest `q<N>` early / after / success, chat; 874
//!   rows), rows with `_greeting` are the greetings (223 rows), the rest are mercenary, guard and prisoner barks
//!   (`rogue_`, `ironwolf_`, `hire_`, `hireable_`, `guard_`, `wussie_`) and two extras (`nihlathak_hurryup`,
//!   `drognan_read_scroll`).
//!
//! Behavior here:
//! - Audio Only / Audio and Text: conversation lines start as before. Text Only: a conversation line (the class
//!   above) does not start. HYPOTHESIS from the tooltip and the channel / name classes; nobody has checked the game.
//! - Greetings, barks, hero, boss, monster (taunts), skill, impact and every other sound: never gated (HOST POLICY:
//!   whether Text Only also mutes the greeting voice is UNRESOLVED; the greeting text has its own option).
//! - Text: [`text_shown`] says whether the conversation text shows. The viewer has no NPC conversation panel yet,
//!   so nothing reads it. Text scroll timing and the end condition for Audio Only remain unknown.
//! - Start value: `D2R_AUDIO_NPC_SPEECH` (0 / 1 / 2 or the words), else Audio and Text (HOST POLICY: the test
//!   host's value; the game's default for a fresh settings file is UNRESOLVED). The panel glue calls
//!   [`set_npc_speech`] with the stored value.
//! - Today no viewer route starts an NPC conversation line, so the default and every current route are unchanged.
use std::sync::atomic::{AtomicU8, Ordering};

/// The three panel states in the installed order (the integer is the settings file value).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NpcSpeech {
    AudioOnly = 0,
    TextOnly = 1,
    AudioAndText = 2,
}

impl NpcSpeech {
    pub const ALL: [NpcSpeech; 3] = [NpcSpeech::AudioOnly, NpcSpeech::TextOnly, NpcSpeech::AudioAndText];

    /// The panel label (ui.json string).
    pub fn label(self) -> &'static str {
        match self {
            NpcSpeech::AudioOnly => "Audio Only",
            NpcSpeech::TextOnly => "Text Only",
            NpcSpeech::AudioAndText => "Audio and Text",
        }
    }

    /// The settings file integer (0..=2); other values: none.
    pub fn from_stored(v: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|m| *m as i64 == v)
    }

    /// The integer, the label (any case, spaces or `_`), or the layout state key (`OptionsMenuNPCSpeechAudioOnly`, ...).
    pub fn parse(s: &str) -> Option<Self> {
        let t = s.trim();
        if let Ok(v) = t.parse::<i64>() {
            return Self::from_stored(v);
        }
        let key: String = t.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        let key = key.strip_prefix("optionsmenunpcspeech").unwrap_or(&key);
        Self::ALL.into_iter().find(|m| m.label().replace(' ', "").to_ascii_lowercase() == key)
    }

    /// The conversation voice plays.
    pub fn audio(self) -> bool {
        self != NpcSpeech::TextOnly
    }

    /// The conversation text shows.
    pub fn text(self) -> bool {
        self != NpcSpeech::AudioOnly
    }
}

/// 255: not set (the start switch decides).
static LIVE: AtomicU8 = AtomicU8::new(255);

/// Set the option (any thread; the next voice start uses it). Called by ui's options glue.
#[allow(dead_code)] // called by ui's options glue
pub fn set_npc_speech(mode: NpcSpeech) {
    LIVE.store(mode as u8, Ordering::Relaxed);
}

/// The option now: the set value, else `D2R_AUDIO_NPC_SPEECH`, else Audio and Text.
pub fn npc_speech() -> NpcSpeech {
    match LIVE.load(Ordering::Relaxed) {
        255 => std::env::var("D2R_AUDIO_NPC_SPEECH").ok().and_then(|v| NpcSpeech::parse(&v)).unwrap_or(NpcSpeech::AudioAndText),
        v => NpcSpeech::from_stored(v as i64).unwrap_or(NpcSpeech::AudioAndText),
    }
}

/// What a sounds.txt row is for this option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogLine {
    /// NPC channel, `<npc>_act<N>_...`, not a greeting: the option gates it.
    Conversation,
    /// NPC channel, `_greeting`: not gated (HOST POLICY, see the module notes).
    Greeting,
    /// NPC channel, anything else (mercenary / guard / prisoner barks): not gated.
    Bark,
    /// Any other channel: not this option.
    Other,
}

/// Class of a row by its channel and its sounds.txt name.
pub fn dialog_line(sound: &str, channel: &str) -> DialogLine {
    if !channel.eq_ignore_ascii_case("vo/eax/dialog_hd") && !channel.eq_ignore_ascii_case("vo/eax/dialog_sd") {
        return DialogLine::Other;
    }
    let s = sound.to_ascii_lowercase();
    if s.contains("_greeting") {
        return DialogLine::Greeting;
    }
    let act = s.match_indices("_act").any(|(i, _)| {
        let rest = &s.as_bytes()[i + 4..];
        rest.len() >= 2 && rest[0].is_ascii_digit() && rest[1] == b'_'
    });
    if act { DialogLine::Conversation } else { DialogLine::Bark }
}

/// The voice of this row may start under `mode` (false only for a conversation line under Text Only).
pub fn voice_allowed(mode: NpcSpeech, sound: &str, channel: &str) -> bool {
    mode.audio() || dialog_line(sound, channel) != DialogLine::Conversation
}

/// The NPC conversation text shows now (for a future conversation panel; no reader yet).
#[allow(dead_code)] // no NPC conversation panel in the viewer yet
pub fn text_shown() -> bool {
    npc_speech().text()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn npc_states_follow_the_installed_order() {
        assert_eq!(NpcSpeech::from_stored(0), Some(NpcSpeech::AudioOnly));
        assert_eq!(NpcSpeech::from_stored(1), Some(NpcSpeech::TextOnly));
        assert_eq!(NpcSpeech::from_stored(2), Some(NpcSpeech::AudioAndText));
        assert_eq!(NpcSpeech::from_stored(3), None);
        assert_eq!(NpcSpeech::parse("Audio and Text"), Some(NpcSpeech::AudioAndText));
        assert_eq!(NpcSpeech::parse("text_only"), Some(NpcSpeech::TextOnly));
        assert_eq!(NpcSpeech::parse("AudioOnly"), Some(NpcSpeech::AudioOnly));
        assert_eq!(NpcSpeech::parse("OptionsMenuNPCSpeechTextOnly"), Some(NpcSpeech::TextOnly));
        assert!(NpcSpeech::AudioOnly.audio() && !NpcSpeech::AudioOnly.text());
        assert!(!NpcSpeech::TextOnly.audio() && NpcSpeech::TextOnly.text());
        assert!(NpcSpeech::AudioAndText.audio() && NpcSpeech::AudioAndText.text());
    }

    #[test]
    fn npc_only_conversation_lines_are_gated() {
        let d = "vo/eax/dialog_hd";
        assert_eq!(dialog_line("warriv_act1_gossip_1", d), DialogLine::Conversation);
        assert_eq!(dialog_line("cain_act1_q3_success", "vo/eax/dialog_sd"), DialogLine::Conversation);
        assert_eq!(dialog_line("narrator_act1_q5_tome", d), DialogLine::Conversation);
        assert_eq!(dialog_line("cain_act4_greeting", d), DialogLine::Greeting);
        assert_eq!(dialog_line("akara_greeting_1", d), DialogLine::Greeting);
        assert_eq!(dialog_line("rogue_confirm_a_1", d), DialogLine::Bark);
        assert_eq!(dialog_line("nihlathak_hurryup", d), DialogLine::Bark);
        assert_eq!(dialog_line("sorceress_act1_complete_den", "vo/eax/player-dialog_hd"), DialogLine::Other);
        assert_eq!(dialog_line("andariel_taunt", "vo/eax/boss-dialog_hd"), DialogLine::Other);
        let t = NpcSpeech::TextOnly;
        assert!(!voice_allowed(t, "warriv_act1_gossip_1", d));
        assert!(voice_allowed(t, "akara_greeting_1", d));
        assert!(voice_allowed(t, "sorceress_act1_complete_den", "vo/eax/player-dialog_hd"));
        assert!(voice_allowed(NpcSpeech::AudioOnly, "warriv_act1_gossip_1", d));
        assert!(voice_allowed(NpcSpeech::AudioAndText, "warriv_act1_gossip_1", d));
    }
}
