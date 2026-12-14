//! Feed confirmed membership to the hosted music director. Its TerrorZone
//! owns the entry edge and plays TERROR_ENTER_SOUND once on that edge.

use crate::server_caps::TerrorGame;

#[derive(Default, Debug)]
pub struct TerrorEntry {
    active_level: Option<u16>,
}

impl TerrorEntry {
    /// An ambience fallback can keep an existing visit alive, never start one.
    /// Forget the visit on teardown, expiry, or removal of the confirmed area.
    pub fn step(
        &mut self,
        ambience: Option<u16>,
        confirmed: Option<u16>,
        game: Option<&TerrorGame>,
    ) -> bool {
        self.active_level = ambience
            .and(confirmed.or(self.active_level))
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
}
