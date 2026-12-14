//! S2C 0x65, the arena score ("kill count") of a roster player.
//!
//! Ignore scores for missing roster entries. Interpret the u16 score as signed and refresh
//! the party view. Bit 1 of the 0x01 arena flags enables score display and descending score
//! order within parties. Otherwise sort by name and retain scores without showing them.
//! For example, 0x00100004 enables client updates and Expansion but leaves the arena bit clear.
//! D2R arena display remains unconfirmed.

/// Arena level bit in 0x01.
pub const ARENA_LEVEL: u32 = 2;
/// Local score position at 800x600, font 4.
pub const OWN_SCORE_AT: (i32, i32) = (600, 25);
/// Score column x coordinate at 800x600, font 4.
pub const ROSTER_SCORE_X: i32 = 130;
pub const SCORE_FONT: u8 = 4;

/// Sign-extend the score from the wire.
pub fn score(raw: u16) -> i32 {
    i32::from(raw as i16)
}

/// The scores the client draws, or None outside an arena level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArenaScores {
    /// Local score if received.
    pub own: Option<i32>,
    /// Roster players with their score, high first (the party sort in an arena level).
    pub roster: Vec<(u32, i32)>,
}

/// `arena_flags`: the join's 0x01 flags. `scores`: 0x65 by player GUID. `in_roster`: the roster check.
pub fn arena_scores(arena_flags: u32, scores: &std::collections::BTreeMap<u32, i32>, own: Option<u32>, in_roster: impl Fn(u32) -> bool) -> Option<ArenaScores> {
    if arena_flags & ARENA_LEVEL == 0 {
        return None;
    }
    let mut roster: Vec<(u32, i32)> = scores.iter().filter(|(id, _)| in_roster(**id)).map(|(id, s)| (*id, *s)).collect();
    roster.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let own = own.and_then(|id| roster.iter().find(|(r, _)| *r == id).map(|(_, s)| *s));
    Some(ArenaScores { own, roster })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn wire_kill_count_is_a_signed_arena_score() {
        assert_eq!((score(0), score(2), score(0x7FFF), score(0x8000), score(0xFFFF)), (0, 2, 32767, -32768, -1));
        let scores = BTreeMap::from([(1, 2), (5, -3), (9, 7), (4, 1)]);
        // Hide scores outside arena levels.
        assert_eq!(arena_scores(0x0010_0004, &scores, Some(1), |_| true), None);
        // An arena level: high first; player 4 left the roster.
        let a = arena_scores(0x0010_0006, &scores, Some(1), |id| id != 4).unwrap();
        assert_eq!(a, ArenaScores { own: Some(2), roster: vec![(9, 7), (1, 2), (5, -3)] });
        assert_eq!(arena_scores(ARENA_LEVEL, &scores, Some(8), |_| true).unwrap().own, None);
    }
}
