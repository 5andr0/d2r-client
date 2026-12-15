//! One camera request per confirmed terror-zone visit, independent of the title timer.

use super::{level_banner::Inputs, terror_entry::TerrorEntry};
use crate::server_caps::TerrorGame;
use d2r_render::camera::shake::{Shake, viewer::SessionShake};

const ENTRY: Shake = Shake::new(3, 1_000, 2_000, 1_000);

#[derive(Default)]
pub struct TerrorShake {
    game: Option<(String, u32)>,
    last_room: Option<u16>,
    visit: TerrorEntry,
    camera: Option<SessionShake>,
}

impl TerrorShake {
    pub fn frame(&mut self, i: Inputs<'_>, game: Option<&TerrorGame>) {
        if let Some(camera) = self.start(i, game) {
            camera.arm(ENTRY);
        }
    }

    fn start(&mut self, i: Inputs<'_>, game: Option<&TerrorGame>) -> Option<&mut SessionShake> {
        let Some(seed) = i.game.filter(|_| !i.character.is_empty()) else {
            *self = Self::default();
            return None;
        };
        if self.game.as_ref().is_none_or(|(name, s)| *s != seed || name != i.character) {
            *self = Self { game: Some((i.character.to_owned(), seed)), ..Self::default() };
        }
        // Like ambience, a previous room can sustain a visit but cannot begin one.
        // A covered transition with no confirmed room ends any running shake cleanly.
        if i.covered && i.level.is_none() {
            self.last_room = None;
            self.visit.reset();
            self.camera = None;
            return None;
        }
        self.last_room = i.level.or(self.last_room);
        if !self.visit.step(self.last_room, i.level, game) {
            // Drop cancels only this visit's pending or running shake.
            self.camera = None;
            return None;
        }
        if i.covered || i.level.is_none() || self.camera.is_some() {
            return None;
        }
        // Consume the edge even when Gameplay has disabled shake at arm time.
        Some(self.camera.insert(SessionShake::terror_entry()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn input(level: u16) -> Inputs<'static> {
        Inputs { character: "Hero", game: Some(1), level: Some(level), covered: false, now: Instant::now() }
    }

    #[test]
    fn stationary_rotation_starts_once_and_adjacent_active_rooms_keep_the_visit() {
        let mut shake = TerrorShake::default();
        let game = TerrorGame { active: vec![(2, 86), (3, 86)] };
        let i = input(2);
        assert!(shake.start(i, None).is_none());
        assert!(shake.start(i, Some(&game)).is_some());
        assert!(shake.start(i, Some(&game)).is_none());
        assert!(shake.start(Inputs { level: None, ..i }, Some(&game)).is_none());
        assert!(shake.start(input(3), Some(&game)).is_none());
        assert!(shake.start(input(3), None).is_none());
        assert!(shake.camera.is_none());
        assert!(shake.start(Inputs { level: None, ..i }, Some(&game)).is_none());
        assert!(shake.start(input(3), Some(&game)).is_some());
        assert!(shake.start(input(1), Some(&game)).is_none());
        assert!(shake.camera.is_none());
        assert!(shake.start(i, Some(&game)).is_some());
    }

    #[test]
    fn waiting_for_uncover_does_not_leak_across_games() {
        let mut shake = TerrorShake::default();
        let game = TerrorGame { active: vec![(2, 86)] };
        let i = input(2);
        assert!(shake.start(Inputs { covered: true, ..i }, Some(&game)).is_none());
        assert!(shake.start(i, Some(&game)).is_some());
        assert!(shake.start(Inputs { game: Some(2), ..i }, Some(&game)).is_some());
        assert!(shake.start(Inputs { game: None, ..i }, Some(&game)).is_none());
        assert!(shake.camera.is_none());
        assert!(shake.start(i, Some(&game)).is_some());
    }

    #[test]
    fn covered_room_teardown_cancels_shake_and_reentry_rearms() {
        let mut shake = TerrorShake::default();
        let game = TerrorGame { active: vec![(2, 86), (8, 86)] };
        let i = input(2);
        assert!(shake.start(i, Some(&game)).is_some());
        // Sub-level transition keeps the same visit without re-arming.
        assert!(shake.start(input(8), Some(&game)).is_none());
        assert!(shake.camera.is_some());
        // Covered act/travel transition without a room cancels the running shake cleanly.
        assert!(shake.start(Inputs { level: None, covered: true, ..i }, Some(&game)).is_none());
        assert!(shake.camera.is_none());
        // Arriving back in a terrorized area once uncovered arms a fresh shake.
        assert!(shake.start(Inputs { covered: true, ..i }, Some(&game)).is_none());
        assert!(shake.start(i, Some(&game)).is_some());
    }

    #[test]
    fn entry_amplitude_uses_integer_ramps_and_a_two_second_plateau() {
        assert_eq!(
            [0, 333, 334, 999, 1000, 2999, 3000, 3001, 3667, 4000].map(|t| ENTRY.amplitude(t).unwrap()),
            [0, 0, 1, 2, 3, 3, 3, 2, 0, 0],
        );
        assert_eq!(ENTRY.amplitude(4001), None);
    }
}
