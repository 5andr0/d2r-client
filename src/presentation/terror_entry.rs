//! Feed confirmed membership to the hosted music director. Its TerrorZone
//! owns the entry edge and plays TERROR_ENTER_SOUND once on that edge.

use crate::server_caps::TerrorGame;

/// Installed `levels.txt` Act index (0..=4) for a level ID.
pub(crate) fn level_act(level: u16) -> Option<u8> {
    match level {
        1..=39 => Some(0),
        40..=74 => Some(1),
        75..=102 => Some(2),
        103..=108 => Some(3),
        109..=137 => Some(4),
        _ => None,
    }
}

#[derive(Default, Debug)]
pub struct TerrorEntry {
    active_level: Option<u16>,
}

impl TerrorEntry {
    pub fn reset(&mut self) {
        self.active_level = None;
    }

    /// An ambience fallback can keep an existing visit alive within the same act, never start one
    /// or carry a visit across an act transition.
    /// Forget the visit on teardown, act change, expiry, or removal of the confirmed area.
    pub fn step(
        &mut self,
        ambience: Option<u16>,
        confirmed: Option<u16>,
        game: Option<&TerrorGame>,
    ) -> bool {
        self.active_level = ambience
            .and_then(|area| {
                confirmed.or_else(|| {
                    self.active_level
                        .filter(|&prev| level_act(prev) == level_act(area))
                })
            })
            .filter(|&level| game.is_some_and(|zone| zone.contains(level)));
        self.active_level.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_audio::music::{TerrorEdge, TerrorZone};

    #[test]
    fn refresh_and_room_gaps_preserve_a_single_visit() {
        let game = TerrorGame { active: vec![(2, 85), (3, 85)] };
        let refresh = TerrorGame { active: vec![(3, 86), (2, 86)] };
        let mut entry = TerrorEntry::default();
        let mut music = TerrorZone::default();
        let mut tick = |level, zone: &TerrorGame| {
            music.step(entry.step(Some(2), level, Some(zone)))
        };
        assert_eq!(tick(None, &game), None);
        assert_eq!(tick(Some(2), &game), Some(TerrorEdge::Entered));
        assert_eq!(tick(None, &refresh), None);
        assert_eq!(tick(Some(2), &refresh), None);
        assert_eq!(tick(Some(3), &refresh), None);
        assert_eq!(tick(Some(1), &refresh), Some(TerrorEdge::Left));
        assert_eq!(tick(Some(2), &refresh), Some(TerrorEdge::Entered));
    }

    #[test]
    fn clear_rotation_and_teardown_require_fresh_confirmation() {
        let game = TerrorGame { active: vec![(2, 85)] };
        let rotated = TerrorGame { active: vec![(3, 85)] };
        let mut entry = TerrorEntry::default();
        let mut music = TerrorZone::default();
        for (area, level, zone) in [
            (Some(2), None, None),
            (Some(2), None, Some(&rotated)),
            (None, Some(2), Some(&game)),
        ] {
            assert_eq!(music.step(entry.step(Some(2), Some(2), Some(&game))), Some(TerrorEdge::Entered));
            assert_eq!(music.step(entry.step(area, level, zone)), Some(TerrorEdge::Left));
            assert_eq!(music.step(entry.step(Some(2), None, Some(&game))), None);
        }
    }

    #[test]
    fn act_change_during_room_gap_drops_previous_act_terror_visit() {
        let game = TerrorGame { active: vec![(2, 85), (8, 85)] };
        let mut entry = TerrorEntry::default();
        let mut music = TerrorZone::default();
        // Enter Act I Blood Moor (terrorized) and transition to sub-level Den of Evil.
        assert_eq!(music.step(entry.step(Some(1), Some(2), Some(&game))), Some(TerrorEdge::Entered));
        assert_eq!(music.step(entry.step(Some(1), Some(8), Some(&game))), None);
        // Transient room gap inside Act I preserves the visit.
        assert_eq!(music.step(entry.step(Some(1), None, Some(&game))), None);
        // Act transition to Act II (area 40) with no room yet must immediately exit the Act I visit.
        assert_eq!(music.step(entry.step(Some(40), None, Some(&game))), Some(TerrorEdge::Left));
        // Returning to Act I without confirmation does not revive the visit until confirmed again.
        assert_eq!(music.step(entry.step(Some(1), None, Some(&game))), None);
        assert_eq!(music.step(entry.step(Some(1), Some(2), Some(&game))), Some(TerrorEdge::Entered));
        entry.reset();
        assert_eq!(music.step(entry.step(Some(1), None, Some(&game))), Some(TerrorEdge::Left));
    }
}
