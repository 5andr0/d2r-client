//! The hero's line on entering an area, e.g. "This place is evil" in the Den of Evil, "The summit... the Barbarian
//! holy ground." on the Arreat Summit.
//!
//! Rule ([`AreaVoice::tick`]):
//! - The hero's room level must stay the same for [`SETTLE_TICKS`] sound ticks (25 Hz) after a change before it is
//!   probed. A level is probed once per change.
//! - The probe takes the first [`AREA_GROUPS`] row that lists the level, unless the level was already probed last time
//!   or is marked visited. It marks every level of the row visited first, so a failed check below still uses up the
//!   row for this game.
//! - The row's line plays only when the row's quest is available ([`QuestFacts::available`]), the hero is alive, the
//!   hero made no voice or get-hit sound in the last [`SETTLE_TICKS`] ticks, and no speech row plays.
//! - The line is the class row `base + (command - 0x21)` of `d2r_audio::music::HERO_VOICE_BASE`, the row
//!   order the quest hero events use (`crate::hero_events`).
//!
//! Quest availability of a row's selector (the quest log's quest index):
//! - the selector's byte of the server's 0x5E quest picks is not 0;
//! - the game's quest flags (0x29) do not mark the quest just completed (flag 13);
//! - the player's record (0x28) marks it neither completed (flag 0), nor reward pending (flag 1), nor closed in this
//!   game (flag 14);
//! - Den of Evil only: the quest log step of the Den is below 5 (`QuestLogClient::status(1)`, fed with the log
//!   closed).
//!
//! A missing input (no 0x5E yet, no record) reads as unavailable. Everything here is per game: the play session
//! owns one [`AreaVoice`] and drops it with the game. `D2R_CLIENT_AREA_VOICE=0` turns the lines off.
//!
//! Client limitations (HYPOTHESIS): the Den step ignores a 0x5D that only an open log would apply; another
//! player's voice also counts as a recent hero voice; the line shows no overhead text.

use std::collections::BTreeSet;

use d2_gs::d2gs_messages::ServerMessage;
use d2_gs::quest_record::QuestRecord;
use d2_gs::quest_status::{QuestEventKind, QuestStatusState};
use d2r_ui::quest_log_panel::progress::QuestLogClient;

/// Sound ticks the level must stay unchanged before it is probed, and the quiet time after the hero's last voice.
pub const SETTLE_TICKS: u64 = 62;
/// Sound ticks per second.
pub const TICK_HZ: u64 = 25;
/// [`SETTLE_TICKS`] in milliseconds.
pub const SETTLE_MS: u64 = SETTLE_TICKS * 1000 / TICK_HZ;
/// Bytes of the 0x5E quest picks after the id.
pub const PICKS: usize = 37;
/// The first hero line command (`<class>_act1_complete_andariel`, the class base row).
pub const FIRST_COMMAND: u16 = 0x21;

/// One area row: its levels, the quest selector that gates it, and the hero line command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AreaGroup {
    pub levels: &'static [u16],
    pub selector: u8,
    pub command: u16,
}

const fn g(levels: &'static [u16], selector: u8, command: u16) -> AreaGroup {
    AreaGroup { levels, selector, command }
}

/// The area rows in probe order.
pub const AREA_GROUPS: [AreaGroup; 14] = [
    g(&[17], 2, 0x26),                     // Burial Grounds: find_burial
    g(&[34, 35, 36, 37], 6, 0x28),         // Catacombs 1-4: find_catacombs
    g(&[8], 1, 0x29),                      // Den of Evil: find_den
    g(&[29, 30, 31], 6, 0x2A),             // Jail 1-3: find_jail
    g(&[26, 27], 3, 0x2B),                 // Monastery Gate, Outer Cloister: find_monastery
    g(&[20, 21, 22, 23, 24, 25], 5, 0x2C), // Forgotten Tower, Tower Cellar 1-5: find_tower
    g(&[38], 6, 0x2E),                     // Tristram: find_tristram
    g(&[2, 3, 4, 5, 6, 7], 1, 0x2F),       // Blood Moor .. Tamoe Highland: find_wilderness
    g(&[74], 12, 0x37),                    // Arcane Sanctuary: find_arcane
    g(&[58], 13, 0x38),                    // Claw Viper Temple 1: find_clawviper
    g(&[110], 31, 0x4C),                   // Bloody Foothills: act5 find_wilderness
    g(&[120], 35, 0x4E),                   // Arreat Summit: find_mountaintop
    g(&[121], 34, 0x4D),                   // Nihlathak's Temple: find_nihlathak
    g(&[132], 36, 0x4F),                   // Worldstone Chamber: find_worldstone
];

/// The first row that lists `level`.
pub fn group_of(level: u16) -> Option<&'static AreaGroup> {
    AREA_GROUPS.iter().find(|g| g.levels.contains(&level))
}

/// The quest record index of a quest log selector (selectors 1..=6, 8..=13, 15..=20, 22..=24, 30..=36).
pub fn selector_quest(selector: u8) -> Option<u8> {
    match selector {
        1..=6 => Some(selector),
        8..=13 => Some(selector + 1),
        15..=20 => Some(selector + 2),
        22..=24 => Some(selector + 3),
        30..=36 => Some(selector + 4),
        _ => None,
    }
}

/// Quest record flags read by the availability check.
const COMPLETED: u8 = 0;
const REWARD_PENDING: u8 = 1;
const JUST_COMPLETED: u8 = 13;
const CLOSED_IN_GAME: u8 = 14;
/// Den of Evil: its selector, record index and the log step from which its line is over.
const DEN_SELECTOR: u8 = 1;
const DEN_RECORD: u8 = 1;
const DEN_STEP_DONE: u8 = 5;

/// The quest inputs of one probe.
#[derive(Clone, Copy, Debug, Default)]
pub struct QuestFacts<'a> {
    /// The 0x5E quest picks after the id (None: not received).
    pub picks: Option<&'a [u8; PICKS]>,
    /// The game's quest flags (0x29).
    pub game: Option<&'a QuestRecord>,
    /// The player's record (0x28).
    pub player: Option<&'a QuestRecord>,
    /// The Den of Evil's quest log step.
    pub den_step: u8,
}

impl QuestFacts<'_> {
    /// Whether the quest of `selector` admits its area line (module note), or why not.
    pub fn available(&self, selector: u8) -> Result<(), &'static str> {
        let picks = self.picks.ok_or("no quest picks (0x5E) yet")?;
        if picks.get(usize::from(selector)).copied().unwrap_or(0) == 0 {
            return Err("quest not picked");
        }
        let quest = selector_quest(selector).ok_or("no quest for the selector")?;
        let game = self.game.ok_or("no game quest flags (0x29) yet")?;
        if game.flag(quest, JUST_COMPLETED) != Some(false) {
            return Err("quest just completed in this game");
        }
        let player = self.player.ok_or("no player quest record (0x28) yet")?;
        for (flag, why) in [(COMPLETED, "quest completed"), (REWARD_PENDING, "reward pending"), (CLOSED_IN_GAME, "quest closed in this game")] {
            if player.flag(quest, flag) != Some(false) {
                return Err(why);
            }
        }
        if selector == DEN_SELECTOR && self.den_step >= DEN_STEP_DONE {
            return Err("Den of Evil step 5 or later");
        }
        Ok(())
    }
}

/// The per-probe inputs besides the quests.
#[derive(Clone, Copy, Debug, Default)]
pub struct HeroFacts {
    pub now_ms: u64,
    /// The level of the room under the hero.
    pub level: Option<u16>,
    pub alive: bool,
    /// The hero made no voice or get-hit sound in the last [`SETTLE_MS`].
    pub quiet: bool,
    /// A speech row plays.
    pub speech: bool,
}

/// What a probe decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Play the hero line of `command`.
    Play { level: u16, command: u16 },
    /// The row was used up without a line.
    Skipped { level: u16, command: u16, why: &'static str },
}

/// The area line state of one game.
#[derive(Debug, Default)]
pub struct AreaVoice {
    /// The level the settle time runs for, and since when.
    level: Option<(u16, u64)>,
    /// The level probed last (the settle side).
    settled: Option<u16>,
    /// The level the probe processed last.
    processed: Option<u16>,
    visited: BTreeSet<u16>,
    picks: Option<[u8; PICKS]>,
    den: QuestLogClient,
    den_word: Option<u16>,
    applied: u64,
}

pub fn enabled() -> bool {
    std::env::var("D2R_CLIENT_AREA_VOICE").map_or(true, |v| v.trim() != "0")
}

impl AreaVoice {
    /// A raw server frame: keeps the 0x5E quest picks.
    pub fn on_frame(&mut self, raw: &[u8]) {
        if raw.first() == Some(&0x5E)
            && let Ok(ServerMessage::QuestIntroFlags(m)) = ServerMessage::decode(raw)
        {
            self.picks = m.flags.as_slice().try_into().ok();
        }
    }

    pub fn picks(&self) -> Option<&[u8; PICKS]> {
        self.picks.as_ref()
    }

    /// Applies the quest messages received since the last call to the Den step.
    pub fn feed_quests(&mut self, quests: &QuestStatusState, record: Option<&QuestRecord>) {
        if quests.first_seq().is_some_and(|first| first > self.applied + 1) {
            // Missed events: restart from the stored state.
            self.den = QuestLogClient::default();
            self.den_word = record.and_then(|r| r.word(DEN_RECORD));
            if let Some(status) = quests.log_status() {
                self.den.apply_52(&status.status);
            }
            self.applied = quests.last_seq();
            return;
        }
        for e in quests.events_after(self.applied) {
            match &e.kind {
                QuestEventKind::Status52(s) => self.den.apply_52(&s.status),
                QuestEventKind::Status5D(m) => {
                    let _ = self.den.apply_5d_status(m.quest_id, m.flags, m.state, m.count, self.den_word, true);
                }
                QuestEventKind::Values50(v) => {
                    let w = |i| v.word(i).unwrap_or(0);
                    self.den.apply_50(v.quest_id, [w(0), w(1), w(2), w(3), w(4), w(5)]);
                }
                QuestEventKind::Record28(r) => self.den_word = r.word(DEN_RECORD),
                QuestEventKind::GameFlags29(_) => {}
            }
        }
        self.applied = quests.last_seq();
    }

    /// The Den of Evil's quest log step.
    pub fn den_step(&self) -> u8 {
        self.den.status(DEN_RECORD)
    }

    /// One update: probes the level once it settled (module rule).
    pub fn tick(&mut self, hero: &HeroFacts, quests: &QuestFacts) -> Option<Decision> {
        let level = hero.level?;
        if self.level.is_none_or(|(l, _)| l != level) {
            self.level = Some((level, hero.now_ms));
        }
        let (_, since) = self.level?;
        if self.settled == Some(level) || hero.now_ms.saturating_sub(since) < SETTLE_MS {
            return None;
        }
        self.settled = Some(level);
        self.probe(level, hero, quests)
    }

    fn probe(&mut self, level: u16, hero: &HeroFacts, quests: &QuestFacts) -> Option<Decision> {
        if self.processed == Some(level) {
            return None;
        }
        self.processed = Some(level);
        if self.visited.contains(&level) {
            return None;
        }
        let group = group_of(level)?;
        self.visited.extend(group.levels.iter().copied());
        let skipped = |why| Some(Decision::Skipped { level, command: group.command, why });
        if let Err(why) = quests.available(group.selector) {
            return skipped(why);
        }
        if !hero.alive {
            return skipped("hero dead");
        }
        if !hero.quiet {
            return skipped("hero voice in the last 62 ticks");
        }
        if hero.speech {
            return skipped("speech playing");
        }
        Some(Decision::Play { level, command: group.command })
    }
}

#[cfg(test)]
#[path = "area_voice_tests.rs"]
mod tests;
