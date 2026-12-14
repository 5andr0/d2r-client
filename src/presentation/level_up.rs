//! When the HUD's "New Stats" (`StatUp`) and "New Skill" (`SkillUp`) buttons show.
//!
//! Button visibility follows these rules.
//! - a button shows only after a point is granted during the current game (a level-up or a quest reward);
//! - points already unspent when the game is joined show no button, and nothing carries into a new game;
//! - opening the character panel (stats) or the skill tree (skills) hides it at once, and it stays hidden until
//!   another point is granted, even while points remain unspent; it is not drawn next to the open panel;
//! - otherwise it stays until the game ends.
//!
//! The server sends counts for stat 4 (`statpts`) and stat 5 (`newskills`) in ordinary stat updates (0x1D at join).
//! The client tracks new points in memory because neither the messages nor the save contain a "new" flag.
//!
//! Rule: per game, the "seen" count of each kind starts at the confirmed points of the join. A grant raises the points
//! above it and shows the button while the panel is closed. Opening the panel sets it to the current points, and
//! spending lowers it with the points, so the next grant shows the button again.
//!
//! A game is the character name plus the map seed of the server's `0x03` (`Snapshot::world_identity`); the baseline is
//! taken at the first frame that has both and the skill list (`SkillsView`). Treat missing stats as zero because
//! the server omits zero values. This assumes the attribute updates arrive before 0x03.

/// The confirmed inputs of one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs<'a> {
    /// The character name; empty = not known yet.
    pub character: &'a str,
    /// The server's `0x03` map seed; None = not in a game (the state is dropped).
    pub game: Option<u32>,
    /// The skill list has arrived (the join snapshot is in).
    pub joined: bool,
    pub stat_points: Option<u32>,
    pub skill_points: Option<u32>,
    pub character_open: bool,
    pub tree_open: bool,
}

/// Which buttons to draw this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub stats: bool,
    pub skills: bool,
}

#[derive(Default)]
pub struct LevelUp {
    /// The game the counts belong to, and the seen stat and skill points.
    game: Option<(String, u32)>,
    seen: [u32; 2],
}

impl LevelUp {
    /// One frame: updates the seen counts and returns the buttons to draw.
    pub fn frame(&mut self, i: Inputs<'_>) -> Shown {
        let (Some(seed), false) = (i.game, i.character.is_empty()) else {
            self.game = None;
            return Shown::default();
        };
        let points = [i.stat_points.unwrap_or(0), i.skill_points.unwrap_or(0)];
        if self.game.as_ref().is_none_or(|(name, s)| *s != seed || name != i.character) {
            if !i.joined {
                return Shown::default();
            }
            // The join snapshot: what is unspent now is not new.
            self.game = Some((i.character.to_owned(), seed));
            self.seen = points;
            return Shown::default();
        }
        let open = [i.character_open, i.tree_open];
        let mut shown = [false; 2];
        for k in 0..2 {
            if points[k] < self.seen[k] || open[k] {
                self.seen[k] = points[k];
            }
            shown[k] = !open[k] && points[k] > self.seen[k];
        }
        Shown { stats: shown[0], skills: shown[1] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seed: u32, stat: u32, skill: u32, character_open: bool, tree_open: bool) -> Inputs<'static> {
        Inputs {
            character: "Sorc",
            game: Some(seed),
            joined: true,
            stat_points: Some(stat),
            skill_points: Some(skill),
            character_open,
            tree_open,
        }
    }

    #[test]
    fn points_unspent_at_join_show_nothing() {
        let mut l = LevelUp::default();
        assert_eq!(l.frame(at(7, 5, 2, false, false)), Shown::default());
        assert_eq!(l.frame(at(7, 5, 2, false, false)), Shown::default());
    }

    #[test]
    fn a_grant_in_the_game_shows_until_the_panel_opens() {
        let mut l = LevelUp::default();
        l.frame(at(7, 0, 0, false, false));
        // level-up: 5 stat points, 1 skill point
        assert_eq!(l.frame(at(7, 5, 1, false, false)), Shown { stats: true, skills: true });
        // the tree opens: the skill button goes at once (not drawn beside the open panel)
        assert_eq!(l.frame(at(7, 5, 1, false, true)), Shown { stats: true, skills: false });
        // closed again with the point unspent: stays hidden
        assert_eq!(l.frame(at(7, 5, 1, false, false)), Shown { stats: true, skills: false });
        // the character panel opens and closes without spending
        assert_eq!(l.frame(at(7, 5, 1, true, false)), Shown::default());
        assert_eq!(l.frame(at(7, 5, 1, false, false)), Shown::default());
        // a quest skill point: shows again
        assert_eq!(l.frame(at(7, 5, 2, false, false)), Shown { stats: false, skills: true });
    }

    #[test]
    fn spending_lowers_the_seen_count() {
        let mut l = LevelUp::default();
        l.frame(at(7, 5, 0, false, false));
        // spends 3 in the panel, closes
        l.frame(at(7, 2, 0, true, false));
        assert_eq!(l.frame(at(7, 2, 0, false, false)), Shown::default());
        // next level: 2 + 5 > 2
        assert!(l.frame(at(7, 7, 0, false, false)).stats);
    }

    #[test]
    fn a_new_game_starts_from_its_join() {
        let mut l = LevelUp::default();
        l.frame(at(7, 0, 0, false, false));
        assert!(l.frame(at(7, 5, 1, false, false)).stats, "granted in game 7");
        // out of the game, then a new game with the points still unspent: no button
        assert_eq!(l.frame(Inputs { game: None, ..at(7, 5, 1, false, false) }), Shown::default());
        assert_eq!(l.frame(at(9, 5, 1, false, false)), Shown::default());
        assert_eq!(l.frame(at(9, 5, 1, false, false)), Shown::default());
        // a seed change without a gap is a new game as well
        assert!(l.frame(at(9, 10, 1, false, false)).stats);
        assert_eq!(l.frame(at(11, 10, 1, false, false)), Shown::default());
    }

    #[test]
    fn the_baseline_waits_for_the_join_and_missing_stats_count_as_zero() {
        let mut l = LevelUp::default();
        // in the game, the skill list not yet in: nothing, no baseline
        assert_eq!(l.frame(Inputs { joined: false, ..at(7, 5, 1, false, false) }), Shown::default());
        // the join completes with statpts / newskills never sent (zero values are omitted)
        let none = Inputs { stat_points: None, skill_points: None, ..at(7, 0, 0, false, false) };
        assert_eq!(l.frame(none), Shown::default());
        // the first 0x1D 04 of a level-up is a rise from 0
        assert_eq!(l.frame(Inputs { skill_points: None, ..at(7, 5, 0, false, false) }), Shown { stats: true, skills: false });
        // no character name: nothing
        assert_eq!(l.frame(Inputs { character: "", ..at(7, 5, 0, false, false) }), Shown::default());
    }
}
