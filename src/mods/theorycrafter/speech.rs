//! Voice input: turns a recording into words, shows them while they are spoken, puts misheard names right and
//! hands them to the assistant.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use super::ai::{Ask, Codex, assistant};
use super::hub::{Speaker, hub};
use super::names::{self, Names, Piece};
use super::settings::{Provider, Settings, Speech};
use super::voice::{Recording, Sound};
use super::whisper;

/// Without speech for this long the recognizer's processes end and free their memory.
const IDLE: Duration = Duration::from_secs(600);
/// Whisper reads at most 224 tokens of context, and names take about one token for three letters.
const WHISPER_NAMES: usize = 560;
const CODEX_NAMES: usize = 4_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Listening,
    /// The key is released; the last words are being written.
    Writing,
    /// The words wait for the player's Enter.
    Check,
}

/// What the window shows of the voice input.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub phase: Phase,
    pub words: Vec<Piece>,
    /// What the recognizer is busy with before it can write.
    pub note: String,
    /// The words as the player edits them before sending.
    pub edited: String,
    /// The last finished recording.
    pub last: Vec<Piece>,
}

struct Talk {
    sound: Arc<Sound>,
    /// Only shown, not sent.
    trial: bool,
}

enum Message {
    Talk(Talk),
    Renew,
}

pub struct Voice {
    talks: Mutex<Sender<Message>>,
    view: Mutex<View>,
    recording: Mutex<Option<Recording>>,
}

pub fn voice() -> &'static Voice {
    static VOICE: OnceLock<Voice> = OnceLock::new();
    VOICE.get_or_init(|| {
        let (tx, rx) = channel();
        if let Err(e) = std::thread::Builder::new().name("theorycrafter speech".into()).spawn(move || work(&rx)) {
            hub().line(Speaker::Problem, format!("Voice input cannot start: {e}"));
        }
        Voice { talks: Mutex::new(tx), view: Mutex::default(), recording: Mutex::new(None) }
    })
}

impl Voice {
    fn lock(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn view(&self) -> View {
        self.lock().clone()
    }

    pub fn phase(&self) -> Phase {
        self.lock().phase
    }

    /// The voice key went down. A `trial` only shows the words.
    pub fn begin(&self, recording: Result<Recording, String>, trial: bool) {
        {
            let mut v = self.lock();
            if matches!(v.phase, Phase::Listening | Phase::Writing) {
                return;
            }
            *v = View { phase: Phase::Listening, last: std::mem::take(&mut v.last), ..Default::default() };
        }
        match recording {
            Ok(r) => {
                let talk = Talk { sound: r.sound.clone(), trial };
                *self.recording.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                if self.talks.lock().unwrap_or_else(|e| e.into_inner()).send(Message::Talk(talk)).is_err() {
                    self.lock().phase = Phase::Idle;
                }
            }
            Err(e) => {
                self.lock().phase = Phase::Idle;
                hub().line(Speaker::Problem, e);
            }
        }
    }

    /// The voice key went up.
    pub fn end(&self) {
        drop(self.recording.lock().unwrap_or_else(|e| e.into_inner()).take());
        let mut v = self.lock();
        if v.phase == Phase::Listening {
            v.phase = Phase::Writing;
        }
    }

    /// The recording has ended by itself: a test file, or the longest time is over.
    pub fn run_out(&self) -> bool {
        self.recording.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|r| r.sound.ended())
    }

    /// Changed settings count from the next recording on.
    pub fn renew(&self) {
        let _ = self.talks.lock().unwrap_or_else(|e| e.into_inner()).send(Message::Renew);
    }

    pub fn typed(&self, text: &str) {
        let mut v = self.lock();
        v.edited.extend(text.chars().filter(|c| !c.is_control()));
    }

    pub fn backspace(&self, word: bool) {
        let mut v = self.lock();
        v.edited.pop();
        while word && v.edited.chars().last().is_some_and(|c| !c.is_whitespace()) {
            v.edited.pop();
        }
    }

    /// Ends the check: sends the words as they stand now, or drops them.
    pub fn decide(&self, send: bool) {
        if send && assistant().busy() {
            return;
        }
        let v = std::mem::take(&mut *self.lock());
        self.lock().last = v.last;
        if send && v.phase == Phase::Check && !v.edited.trim().is_empty() {
            assistant().ask(Ask::Spoken { text: v.edited.trim().into(), heard: heard(&v.words) });
        }
    }

    fn show(&self, words: Vec<Piece>) {
        let mut v = self.lock();
        v.note.clear();
        v.words = words;
    }

    fn note(&self, text: &str) {
        self.lock().note = text.into();
    }
}

/// The recognizer's own words, when the correction changed them.
pub fn heard(words: &[Piece]) -> Option<String> {
    words.iter().any(|p| p.heard.is_some()).then(|| words.iter().map(|p| p.heard.as_deref().unwrap_or(&p.text)).collect::<Vec<_>>().join(" "))
}

#[derive(Default)]
struct Recognizers {
    whisper: Option<whisper::Server>,
    codex: Option<Codex>,
}

fn work(messages: &Receiver<Message>) {
    let mut tools = Recognizers::default();
    loop {
        match messages.recv_timeout(IDLE) {
            Ok(Message::Talk(talk)) => {
                let done = recognize(&mut tools, &talk);
                let me = voice();
                // A recognizer that failed early leaves the key held down.
                while done.is_err() && !talk.sound.ended() {
                    std::thread::sleep(Duration::from_millis(30));
                }
                if let Err(e) = done {
                    hub().line(Speaker::Problem, e);
                }
                let mut v = me.lock();
                if v.phase != Phase::Check {
                    (v.phase, v.note) = (Phase::Idle, String::new());
                    v.words.clear();
                }
            }
            Ok(Message::Renew) | Err(RecvTimeoutError::Timeout) => tools = Recognizers::default(),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn recognize(tools: &mut Recognizers, talk: &Talk) -> Result<(), String> {
    let settings = hub().settings();
    let data = hub().data()?;
    let snapshot = hub().snapshot().ok();
    let likely = names::likely(&data, snapshot.as_deref());
    let known = settings.fix_names.then(|| Names::current(&data));
    let pieces = |text: &str| match &known {
        Some(k) => k.correct(text),
        None => vec![Piece { text: text.to_string(), heard: None }],
    };
    let mut live = |text: &str| voice().show(pieces(text));
    let text = match settings.speech {
        Speech::Whisper => {
            voice().note("Loading the speech model. The first time takes up to a minute.");
            whisper::listen(&mut tools.whisper, &settings, &talk.sound, &format!("Diablo II. Spawn monsters, create items. {}.", names::within(&likely, WHISPER_NAMES)), &mut live)?
        }
        Speech::CodexLive => {
            voice().note("Connecting...");
            match codex_live(&mut tools.codex, &settings, &names::within(&likely, CODEX_NAMES), &talk.sound, &mut live) {
                Ok(text) => text,
                Err(e) => {
                    tools.codex = None;
                    hub().line(Speaker::Problem, format!("Live words failed: {e} The recording is sent instead."));
                    return after_release(tools, &settings, &likely, talk, &pieces);
                }
            }
        }
        Speech::Codex => return after_release(tools, &settings, &likely, talk, &pieces),
    };
    finish(&settings, pieces(&text), talk.trial)
}

#[cfg(windows)]
fn codex_live(slot: &mut Option<Codex>, s: &Settings, names: &str, sound: &Sound, live: &mut dyn FnMut(&str)) -> Result<String, String> {
    if slot.is_none() {
        *slot = Some(Codex::start(s)?);
    }
    super::realtime::listen(slot.as_mut().expect("started above"), s, names, sound, live)
}

#[cfg(not(windows))]
fn codex_live(_: &mut Option<Codex>, _: &Settings, _: &str, _: &Sound, _: &mut dyn FnMut(&str)) -> Result<String, String> {
    Err("They are available only on Windows.".into())
}

/// Codex gets the whole recording. Unless the words have to be seen first, its chat model hears it directly.
fn after_release(tools: &mut Recognizers, s: &Settings, likely: &[String], talk: &Talk, pieces: &dyn Fn(&str) -> Vec<Piece>) -> Result<(), String> {
    voice().note("The words follow when you release the key.");
    while !talk.sound.ended() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let wav = talk.sound.wav()?;
    if s.provider == Provider::Codex && !s.check_words && !talk.trial && !assistant().busy() {
        assistant().ask(Ask::Voice(wav));
        return Ok(());
    }
    voice().note("Codex writes down the words...");
    if tools.codex.is_none() {
        tools.codex = Some(Codex::start(s)?);
    }
    let text = tools.codex.as_mut().expect("started above").transcribe(s, &wav, &names::within(likely, CODEX_NAMES));
    if text.is_err() {
        tools.codex = None;
    }
    finish(s, pieces(&text?), talk.trial)
}

fn finish(s: &Settings, words: Vec<Piece>, trial: bool) -> Result<(), String> {
    let text = names::joined(&words);
    if !text.chars().any(char::is_alphanumeric) {
        return Err("No words were heard.".into());
    }
    let mut v = voice().lock();
    v.last = words.clone();
    if trial {
        return Ok(());
    }
    // Words also wait while the assistant still answers.
    if s.check_words || assistant().busy() {
        (v.phase, v.edited, v.words) = (Phase::Check, text, words);
        v.note.clear();
        return Ok(());
    }
    drop(v);
    assistant().ask(Ask::Spoken { text, heard: heard(&words) });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_before_the_correction_are_kept() {
        let plain = Piece { text: "give me a".into(), heard: None };
        assert_eq!(heard(std::slice::from_ref(&plain)), None);
        let fixed = Piece { text: "Tal Rasha".into(), heard: Some("tall russia".into()) };
        assert_eq!(heard(&[plain, fixed]).as_deref(), Some("give me a tall russia"));
    }
}
