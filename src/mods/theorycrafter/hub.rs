//! The state the game window, the local game worker, the assistant and the tool server share.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::damage::{Log, Message, UNIT_MONSTER, UNIT_PLAYER};
use super::data::Data;
use super::edits::{Edit, Outcome};
use super::settings::Settings;
use crate::presentation::Snapshot;

/// How long a tool waits for the game server.
const REPLY_TIME: Duration = Duration::from_secs(10);

/// The private local game this client hosts. Nothing else may be changed by the mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hosted {
    pub character: String,
    pub edition: u8,
}

pub type Reply = Result<Value, String>;

/// A debug operation for the local game server, without its request id.
pub struct Command {
    pub body: Value,
    pub reply: SyncSender<Reply>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    pub id: u64,
    pub character: String,
    pub edit: Edit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaker {
    Player,
    /// The recognizer's own words, where names in them were put right.
    Heard,
    Assistant,
    /// A tool the assistant used.
    Tool,
    Notice,
    Problem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub speaker: Speaker,
    pub text: String,
}

#[derive(Default)]
struct State {
    settings: Settings,
    hosted: Option<Hosted>,
    queue: Vec<Queued>,
    commands: VecDeque<Command>,
    say: VecDeque<String>,
    log: Log,
    snapshot: Option<(Instant, Arc<Snapshot>)>,
    lines: VecDeque<Line>,
    /// Lines the chat window has not shown yet.
    fresh: VecDeque<Line>,
}

pub struct Hub {
    enabled: AtomicBool,
    next: AtomicU64,
    state: Mutex<State>,
}

pub fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(Hub::new)
}

impl Hub {
    fn new() -> Self {
        Self { enabled: AtomicBool::new(false), next: AtomicU64::new(1), state: Mutex::default() }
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

    pub fn hosted(&self) -> Option<Hosted> {
        self.lock().hosted.clone()
    }

    /// The worker reports the game it hosts, or `None` when that ended.
    pub fn set_hosted(&self, hosted: Option<Hosted>) {
        let mut s = self.lock();
        if s.hosted == hosted {
            return;
        }
        s.hosted = hosted;
        s.log.clear();
        s.snapshot = None;
        s.say.clear();
        for c in s.commands.drain(..) {
            let _ = c.reply.try_send(Err("the game ended".into()));
        }
    }

    fn need_hosted(&self) -> Result<Hosted, String> {
        self.hosted().ok_or_else(|| "this works only in a private local game that this client hosts".into())
    }

    /// The installed tables of the running game, else of the newest edition.
    pub fn data(&self) -> Result<Arc<Data>, String> {
        Data::for_edition(self.hosted().map_or(3, |h| h.edition))
    }

    // Queued save edits.

    pub fn queue(&self, edit: Edit) -> Result<u64, String> {
        let hosted = self.need_hosted()?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.lock().queue.push(Queued { id, character: hosted.character, edit });
        Ok(id)
    }

    pub fn queued(&self) -> Vec<Queued> {
        self.lock().queue.clone()
    }

    /// Takes back one queued edit, or the latest one.
    pub fn cancel(&self, id: Option<u64>) -> Option<Queued> {
        let queue = &mut self.lock().queue;
        let i = match id {
            Some(id) => queue.iter().position(|q| q.id == id)?,
            None => queue.len().checked_sub(1)?,
        };
        Some(queue.remove(i))
    }

    pub fn cancel_all(&self) -> usize {
        std::mem::take(&mut self.lock().queue).len()
    }

    /// The edits waiting for `character`. They leave the queue with [`Self::applied`].
    pub fn edits_for(&self, character: &str) -> Vec<Queued> {
        self.lock().queue.iter().filter(|q| q.character.eq_ignore_ascii_case(character)).cloned().collect()
    }

    pub fn applied(&self, done: &[Queued], outcomes: &[Outcome]) {
        self.lock().queue.retain(|q| !done.iter().any(|d| d.id == q.id));
        for o in outcomes {
            self.line(if o.ok { Speaker::Notice } else { Speaker::Problem }, o.text.clone());
        }
    }

    // Live operations.

    /// Sends an operation without waiting. The receiver yields its reply.
    pub fn post(&self, body: Value) -> Result<Receiver<Reply>, String> {
        self.need_hosted()?;
        let (reply, receiver) = sync_channel(1);
        self.lock().commands.push_back(Command { body, reply });
        Ok(receiver)
    }

    /// Sends an operation and waits. Not for the window thread.
    pub fn run(&self, body: Value) -> Reply {
        self.post(body)?.recv_timeout(REPLY_TIME).map_err(|_| "the game server did not answer".to_string())?
    }

    pub fn take_commands(&self) -> Vec<Command> {
        self.lock().commands.drain(..).collect()
    }

    /// Queues a development chat command such as `/heal`; the window sends it like typed chat.
    pub fn say(&self, command: impl Into<String>) -> Result<(), String> {
        self.need_hosted()?;
        self.lock().say.push_back(command.into());
        Ok(())
    }

    pub fn take_say(&self) -> Option<String> {
        self.lock().say.pop_front()
    }

    // What the game shows.

    /// The window publishes what it draws a few times a second.
    pub fn publish(&self, snapshot: &Snapshot, now: Instant) {
        let mut s = self.lock();
        if s.hosted.is_some() && s.snapshot.as_ref().is_none_or(|(at, _)| now.saturating_duration_since(*at) >= Duration::from_millis(200)) {
            s.snapshot = Some((now, Arc::new(snapshot.clone())));
        }
    }

    pub fn snapshot(&self) -> Result<Arc<Snapshot>, String> {
        self.need_hosted()?;
        self.lock().snapshot.as_ref().map(|s| s.1.clone()).ok_or_else(|| "the game has not started yet".into())
    }

    // Damage.

    pub fn damage(&self, message: Message, now: Instant) {
        let mut s = self.lock();
        if s.hosted.is_none() {
            return;
        }
        let pets = s.snapshot.as_ref().and_then(|s| s.1.world_pointer.clone());
        s.log.push(message, now, |kind, id| match kind {
            // The game has one seat: every player in it is this one.
            UNIT_PLAYER => true,
            UNIT_MONSTER => pets.as_ref().is_some_and(|p| p.units.iter().any(|u| u.key.id.0 == id && (u.allied_pet || u.pet))),
            _ => false,
        });
    }

    pub fn log<T>(&self, read: impl FnOnce(&mut Log) -> T) -> T {
        read(&mut self.lock().log)
    }

    // The conversation with the assistant.

    pub fn line(&self, speaker: Speaker, text: impl Into<String>) {
        let line = Line { speaker, text: text.into() };
        if line.text.trim().is_empty() {
            return;
        }
        let mut s = self.lock();
        if s.lines.len() >= 400 {
            s.lines.pop_front();
        }
        s.fresh.push_back(line.clone());
        s.lines.push_back(line);
    }

    pub fn lines(&self) -> Vec<Line> {
        self.lock().lines.iter().cloned().collect()
    }

    pub fn clear_lines(&self) {
        self.lock().lines.clear();
    }

    pub fn take_fresh(&self) -> Vec<Line> {
        self.lock().fresh.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_runs_outside_a_hosted_game() {
        let hub = Hub::new();
        assert!(hub.queue(Edit::Hero(json!({}))).is_err());
        assert!(hub.run(json!({})).is_err());
        assert!(hub.say("/heal").is_err());
        assert!(hub.snapshot().is_err());
    }

    #[test]
    fn edits_wait_for_their_character_and_open_commands_end_with_the_game() {
        let hub = Hub::new();
        hub.set_hosted(Some(Hosted { character: "Mira".into(), edition: 3 }));
        let first = hub.queue(Edit::Hero(json!({ "level": 5 }))).unwrap();
        hub.queue(Edit::Hero(json!({ "level": 6 }))).unwrap();
        assert!(hub.edits_for("Other").is_empty());
        assert_eq!(hub.cancel(None).unwrap().edit, Edit::Hero(json!({ "level": 6 })));
        let waiting = hub.edits_for("mira");
        assert_eq!(waiting.iter().map(|q| q.id).collect::<Vec<_>>(), [first]);
        let reply = hub.post(json!({ "op": "player" })).unwrap();
        hub.set_hosted(None);
        assert_eq!(reply.recv().unwrap(), Err("the game ended".into()));
        // The queue outlives the game: it is applied when the character is opened again.
        assert_eq!(hub.edits_for("Mira").len(), 1);
        hub.applied(&waiting, &[Outcome { ok: true, text: "done".into() }]);
        assert!(hub.queued().is_empty());
        assert_eq!(hub.take_fresh().len(), 1);
        assert!(hub.take_fresh().is_empty());
    }
}
