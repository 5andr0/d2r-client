//! The state the window, Clanker's programs and other mods share: settings and the conversation.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaker {
    Player,
    /// The recognizer's own words, where names in them were put right.
    Heard,
    Clanker,
    /// A tool Clanker used.
    Tool,
    Notice,
    Problem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub speaker: Speaker,
    pub text: String,
}

/// What the present conversation is about, when a prompt started it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Topic {
    pub title: String,
    pub instructions: String,
}

#[derive(Default)]
struct State {
    settings: Settings,
    lines: VecDeque<Line>,
    /// Lines the game's chat has not shown yet.
    fresh: VecDeque<Line>,
    topic: Option<Topic>,
    /// A message for the input field. The window opens for it.
    draft: Option<String>,
    open: bool,
}

pub struct Chat {
    enabled: AtomicBool,
    state: Mutex<State>,
}

pub fn chat() -> &'static Chat {
    static CHAT: OnceLock<Chat> = OnceLock::new();
    CHAT.get_or_init(Chat::new)
}

impl Chat {
    fn new() -> Self {
        Self { enabled: AtomicBool::new(false), state: Mutex::default() }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&self, on: bool) {
        if on {
            self.lock().settings = Settings::load();
        }
        self.enabled.store(on, Ordering::Relaxed);
    }

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) {
        let settings = {
            let mut s = self.lock();
            change(&mut s.settings);
            s.settings.clone()
        };
        if let Err(e) = settings.save() {
            self.line(Speaker::Problem, format!("The settings were not saved: {e}"));
        }
    }

    pub fn line(&self, speaker: Speaker, text: impl Into<String>) {
        let line = Line { speaker, text: drawable(&text.into()) };
        if line.text.trim().is_empty() {
            return;
        }
        let s = &mut *self.lock();
        for lines in [&mut s.lines, &mut s.fresh] {
            if lines.len() >= 400 {
                lines.pop_front();
            }
        }
        s.fresh.push_back(line.clone());
        s.lines.push_back(line);
    }

    pub fn lines(&self) -> Vec<Line> {
        self.lock().lines.iter().cloned().collect()
    }

    pub fn take_fresh(&self) -> Vec<Line> {
        self.lock().fresh.drain(..).collect()
    }

    /// Empties the conversation for the next one.
    pub fn begin(&self, topic: Option<Topic>) {
        let mut s = self.lock();
        s.lines.clear();
        s.topic = topic;
    }

    pub fn topic(&self) -> Option<Topic> {
        self.lock().topic.clone()
    }

    /// Opens the window on the conversation, with a message to finish if there is one.
    pub fn show(&self, draft: Option<String>) {
        let mut s = self.lock();
        s.open = true;
        s.draft = draft;
    }

    pub fn take_open(&self) -> bool {
        std::mem::take(&mut self.lock().open)
    }

    pub fn take_draft(&self) -> Option<String> {
        self.lock().draft.take()
    }
}

/// Writes signs the game's fonts do not have with those they have.
fn drawable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{2192}' | '\u{21D2}' => out += "->",
            '\u{2190}' | '\u{21D0}' => out += "<-",
            '\u{2265}' => out += ">=",
            '\u{2264}' => out += "<=",
            '\u{2248}' => out.push('~'),
            '\u{2212}' | '\u{2011}' => out.push('-'),
            '\u{00A0}' | '\u{202F}' | '\u{2009}' => out.push(' '),
            c => out.push(c),
        }
    }
    // Models mark bold words although they are told not to.
    out.replace("**", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_without_a_glyph_are_written_out() {
        assert_eq!(drawable("15\u{2192}9, \u{2265}\u{00A0}3 \u{2014} ok"), "15->9, >= 3 \u{2014} ok");
        assert_eq!(drawable("Wear **Shako** for 2 * 3"), "Wear Shako for 2 * 3");
    }

    #[test]
    fn a_new_conversation_starts_empty_with_its_topic() {
        let chat = Chat::new();
        chat.line(Speaker::Player, "hello");
        chat.line(Speaker::Clanker, "  ");
        assert_eq!(chat.lines().len(), 1);
        chat.begin(Some(Topic { title: "Farming".into(), instructions: String::new() }));
        assert!(chat.lines().is_empty());
        assert_eq!(chat.topic().unwrap().title, "Farming");
        assert_eq!(chat.take_fresh().len(), 1, "the game's chat still shows what was said");
        chat.show(Some("I farm".into()));
        assert!(chat.take_open() && !chat.take_open());
        assert_eq!(chat.take_draft().as_deref(), Some("I farm"));
    }
}
