//! The state the game window, the local game worker and the tools share.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::damage::{Log, Message, UNIT_MONSTER, UNIT_PLAYER};
use super::data::Data;
use super::edits::{Edit, Outcome};
use super::view;
use super::settings::Settings;
use crate::mods::clanker::chat::{Speaker, chat};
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
    /// The game it was asked for in. Unit ids mean nothing in another one.
    session: u64,
    pub edit: Edit,
}

#[derive(Default)]
struct State {
    settings: Settings,
    hosted: Option<Hosted>,
    /// Counts the hosted games.
    session: u64,
    queue: Vec<Queued>,
    commands: VecDeque<Command>,
    say: VecDeque<String>,
    log: Log,
    snapshot: Option<(Instant, Arc<Snapshot>)>,
}

pub struct Hub {
    enabled: AtomicBool,
    next: AtomicU64,
    state: Mutex<State>,
}

/// The hub for what belongs to one hosted game. What is asked for in one game never reaches the next, however long
/// the asking took.
#[derive(Clone, Copy)]
pub struct Game<'h> {
    hub: &'h Hub,
    session: u64,
}

impl std::ops::Deref for Game<'_> {
    type Target = Hub;

    fn deref(&self) -> &Hub {
        self.hub
    }
}

impl Game<'_> {
    /// The shared state while this game runs. Checks and changes belong under one lock: the worker ends the game at
    /// any moment.
    fn running(&self) -> Result<MutexGuard<'_, State>, String> {
        let s = self.hub.lock();
        if s.hosted.is_none() {
            return Err("this works only in a private local game that this client hosts".into());
        }
        if s.session != self.session {
            return Err("the game this was asked for has ended".into());
        }
        Ok(s)
    }

    /// Queues a change of the hero's save.
    pub fn queue(&self, edit: Edit) -> Result<u64, String> {
        let mut s = self.running()?;
        let character = s.hosted.as_ref().expect("the game runs").character.clone();
        let id = self.hub.next.fetch_add(1, Ordering::Relaxed);
        s.queue.push(Queued { id, character, session: self.session, edit });
        Ok(id)
    }

    /// Sends an operation without waiting. The receiver yields its reply.
    pub fn post(&self, body: Value) -> Result<Receiver<Reply>, String> {
        let (reply, receiver) = sync_channel(1);
        self.running()?.commands.push_back(Command { body, reply });
        Ok(receiver)
    }

    /// Sends an operation and waits. Not for the window thread.
    pub fn run(&self, body: Value) -> Reply {
        self.post(body)?.recv_timeout(REPLY_TIME).map_err(|_| "the game server did not answer".to_string())?
    }

    /// Queues a development chat command such as `/heal`; the window sends it like typed chat.
    pub fn say(&self, command: impl Into<String>) -> Result<(), String> {
        self.running()?.say.push_back(command.into());
        Ok(())
    }

    pub fn snapshot(&self) -> Result<Arc<Snapshot>, String> {
        self.running()?.snapshot.as_ref().map(|s| s.1.clone()).ok_or_else(|| "the game has not started yet".into())
    }

    /// The name of the hero who plays.
    pub fn character(&self) -> Result<String, String> {
        Ok(self.running()?.hosted.as_ref().expect("the game runs").character.clone())
    }
}

pub fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(Hub::new)
}

impl Hub {
    pub(super) fn new() -> Self {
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
            chat().line(Speaker::Problem, format!("The settings were not saved: {e}"));
        }
    }

    pub fn hosted(&self) -> Option<Hosted> {
        self.lock().hosted.clone()
    }

    /// The game that runs now. Take it when the player or Clanker asks for something, not when the answer is ready.
    pub fn game(&self) -> Game<'_> {
        Game { hub: self, session: self.lock().session }
    }

    /// The worker reports each game it starts to host, and `None` when that ended.
    pub fn set_hosted(&self, hosted: Option<Hosted>) {
        let mut s = self.lock();
        if s.hosted.is_none() && hosted.is_none() {
            return;
        }
        s.session += 1;
        s.hosted = hosted;
        s.log.clear();
        s.snapshot = None;
        s.say.clear();
        for c in s.commands.drain(..) {
            let _ = c.reply.try_send(Err("the game ended".into()));
        }
    }

    /// The installed tables of the running game, else of the newest edition.
    pub fn data(&self) -> Result<Arc<Data>, String> {
        Data::for_edition(self.hosted().map_or(3, |h| h.edition))
    }

    // Queued save edits.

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
            chat().line(if o.ok { Speaker::Notice } else { Speaker::Problem }, o.text.clone());
        }
    }

    // Live operations.

    pub fn take_commands(&self) -> Vec<Command> {
        self.lock().commands.drain(..).collect()
    }

    /// The next chat command for the window in which `character` plays. Another game than the hosted one gets none.
    pub fn take_say(&self, character: &str) -> Option<String> {
        let mut s = self.lock();
        let plays = s.hosted.as_ref().is_some_and(|h| h.character.eq_ignore_ascii_case(character));
        if plays { s.say.pop_front() } else { None }
    }

    // What the game shows.

    /// The window publishes what it draws a few times a second.
    pub fn publish(&self, snapshot: &Snapshot, now: Instant) {
        let mut s = self.lock();
        let s = &mut *s;
        // The window can still show the last frames of another hero's game.
        if !s.hosted.as_ref().is_some_and(|h| h.character.eq_ignore_ascii_case(&snapshot.hud.character_name)) {
            return;
        }
        if s.snapshot.as_ref().is_some_and(|(at, _)| now.saturating_duration_since(*at) < Duration::from_millis(200)) {
            return;
        }
        s.snapshot = Some((now, Arc::new(snapshot.clone())));
        // The hero goes on playing with items that have a change waiting.
        let mut waiting: Vec<_> = s.queue.iter_mut().filter(|q| q.session == s.session).filter_map(|q| q.edit.target_mut()).collect();
        if !waiting.is_empty() {
            let items = view::items(snapshot);
            waiting.iter_mut().for_each(|t| t.follow(&items));
        }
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_runs_outside_a_hosted_game() {
        let hub = Hub::new();
        let game = hub.game();
        assert!(game.queue(Edit::Hero(json!({}))).is_err());
        assert!(game.run(json!({})).is_err());
        assert!(game.say("/heal").is_err());
        assert!(game.snapshot().is_err());
    }

    fn hosted(character: &str) -> Option<Hosted> {
        Some(Hosted { character: character.into(), edition: 3 })
    }

    /// A tool takes its game first and asks later. The game can end, and the same hero can enter the next one, between
    /// any two of its steps.
    #[test]
    fn nothing_asked_for_in_one_game_reaches_the_next() {
        let hub = Hub::new();
        hub.set_hosted(hosted("Mira"));
        let old = hub.game();
        old.say("/killall").unwrap();
        hub.set_hosted(None);
        hub.set_hosted(hosted("Mira"));
        assert_eq!(hub.take_say("Mira"), None, "what waited ends with its game");
        let ended = "the game this was asked for has ended";
        assert_eq!(old.say("/killall").unwrap_err(), ended);
        assert_eq!(old.post(json!({})).unwrap_err(), ended);
        assert_eq!(old.queue(Edit::Hero(json!({}))).unwrap_err(), ended);
        assert_eq!(old.snapshot().unwrap_err(), ended);
        assert!(hub.take_commands().is_empty() && hub.queued().is_empty());
        let new = hub.game();
        new.say("/heal").unwrap();
        assert_eq!(hub.take_say("Other"), None, "the window shows another hero's game");
        assert_eq!(hub.take_say("mira").as_deref(), Some("/heal"));
        // A game that follows without a report of the end is another one too.
        new.say("/heal").unwrap();
        hub.set_hosted(hosted("Mira"));
        assert!(new.say("/heal").is_err() && hub.take_say("Mira").is_none());
    }

    /// Many tools ask while the worker ends one game after the other: each request belongs to the game that runs, or
    /// is refused, or its caller hears that the game ended.
    #[test]
    fn requests_race_with_the_end_of_games() {
        let hub = Hub::new();
        let asking = std::sync::atomic::AtomicUsize::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..500 {
                        let game = hub.game();
                        let _ = game.say(game.session.to_string());
                        if let Ok(reply) = game.post(json!(game.session)) {
                            let answer = reply.recv_timeout(Duration::from_secs(20)).expect("everyone gets an answer");
                            assert!(answer == Ok(json!(game.session)) || answer == Err("the game ended".into()), "{answer:?}");
                        }
                    }
                    asking.fetch_sub(1, Ordering::Release);
                });
            }
            scope.spawn(|| {
                let until = Instant::now() + Duration::from_secs(60);
                let mut round = 0;
                while asking.load(Ordering::Acquire) > 0 && Instant::now() < until {
                    round += 1;
                    hub.set_hosted(hosted("Mira").filter(|_| round % 3 != 0));
                    let now = hub.game().session;
                    for c in hub.take_commands() {
                        assert_eq!(c.body, json!(now));
                        let _ = c.reply.try_send(Ok(json!(now)));
                    }
                    while let Some(said) = hub.take_say("Mira") {
                        assert_eq!(said, now.to_string());
                    }
                    std::thread::yield_now();
                }
                hub.set_hosted(None);
            });
        });
    }

    #[test]
    fn a_waiting_change_follows_its_item() {
        use super::super::edits::{PAGE_INVENTORY, Place};
        use crate::presentation::{HoverQuality, InventoryView, ItemHover, ItemView};
        use d2r_ui::inventory::Location;
        let hub = Hub::new();
        hub.set_hosted(hosted("Mira"));
        let mut now = Instant::now();
        // Rings by id, each at a column of the first row.
        let mut show = |rings: &[(u32, u8)]| {
            now += Duration::from_secs(1);
            let ring = |&(id, column): &(u32, u8)| ItemView {
                id, label: "Ring".into(), size: [1, 1], location: Location::Bag { column, row: 0 }, art: None, usable: false,
                hover: ItemHover { base_code: Some("rin".into()), quality: Some(HoverQuality::Rare), ..Default::default() },
            };
            let mut s = Snapshot { inventory: Some(Arc::new(InventoryView { size: [10, 4], items: rings.iter().map(ring).collect() })), ..Default::default() };
            s.hud.character_name = "Mira".into();
            hub.publish(&s, now);
        };
        show(&[(7, 0), (8, 1)]);
        let first = view::items(&hub.game().snapshot().unwrap()).remove(0);
        assert_eq!(first.id, 7);
        hub.game().queue(Edit::Delete { target: first.target() }).unwrap();
        let target = || match &hub.queued()[0].edit {
            Edit::Delete { target } => target.clone(),
            other => panic!("{other:?}"),
        };
        let at = |x| Place::At { page: PAGE_INVENTORY, x, y: 0 };
        show(&[(8, 0), (7, 1)]);
        assert_eq!((target().place, target().lost), (at(1), false), "two rings changed places");
        show(&[(8, 1)]);
        assert!(target().lost, "another ring lies where it was");
        show(&[(8, 1), (7, 4)]);
        assert_eq!((target().place, target().lost), (at(4), false), "it was only on the cursor");
        show(&[]);
        assert_eq!((target().place, target().lost), (at(4), false), "a closed stash tells nothing");
        // Ids of the next game are others.
        hub.set_hosted(None);
        hub.set_hosted(hosted("Mira"));
        show(&[(7, 9)]);
        assert_eq!(target().place, at(4));
    }

    #[test]
    fn edits_wait_for_their_character_and_open_commands_end_with_the_game() {
        let _one = crate::mods::hotkeys::INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
        chat().set_enabled(true);
        let hub = Hub::new();
        hub.set_hosted(hosted("Mira"));
        let first = hub.game().queue(Edit::Hero(json!({ "level": 5 }))).unwrap();
        hub.game().queue(Edit::Hero(json!({ "level": 6 }))).unwrap();
        assert!(hub.edits_for("Other").is_empty());
        assert_eq!(hub.cancel(None).unwrap().edit, Edit::Hero(json!({ "level": 6 })));
        let waiting = hub.edits_for("mira");
        assert_eq!(waiting.iter().map(|q| q.id).collect::<Vec<_>>(), [first]);
        let reply = hub.game().post(json!({ "op": "player" })).unwrap();
        hub.set_hosted(None);
        assert_eq!(reply.recv().unwrap(), Err("the game ended".into()));
        // The queue outlives the game: it is applied when the character is opened again.
        assert_eq!(hub.edits_for("Mira").len(), 1);
        hub.applied(&waiting, &[Outcome { ok: true, text: "the edit is done".into() }]);
        assert!(hub.queued().is_empty());
        let told = chat().lines().iter().any(|l| l.text == "the edit is done");
        chat().set_enabled(false);
        assert!(told);
    }
}
