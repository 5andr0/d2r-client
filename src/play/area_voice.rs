//! The play session's side of the hero's area entry line (`crate::area_voice`).

use crate::area_voice::{Decision, HeroFacts, QuestFacts};

use super::{Network, movement::LifeState};

impl Network {
    /// One update of the area entry line: feeds the quest messages, then probes the hero's level.
    pub(super) fn area_voice_tick(&mut self, now: u64) {
        if !crate::area_voice::enabled() {
            return;
        }
        self.area_voice.feed_quests(&self.world.quests, self.world.quest_record.as_ref());
        let hero = HeroFacts {
            now_ms: now,
            level: crate::casts::hero_level(&self.world),
            alive: self.movement.life == LifeState::Alive,
            quiet: self.sounds.hero_quiet(),
            speech: self.sounds.speech_busy(),
        };
        let picks = self.area_voice.picks().copied();
        let quests = QuestFacts {
            picks: picks.as_ref(),
            game: self.world.quests.game_flags(),
            player: self.world.quest_record.as_ref(),
            den_step: self.area_voice.den_step(),
        };
        match self.area_voice.tick(&hero, &quests) {
            Some(Decision::Play { level, command }) => {
                eprintln!("area voice: level {level}: command {command:#x}");
                self.sounds.area_line(self.world.hud.class, command);
            }
            Some(Decision::Skipped { level, command, why }) => {
                eprintln!("area voice: level {level}: command {command:#x} skipped: {why}");
            }
            None => {}
        }
    }
}
