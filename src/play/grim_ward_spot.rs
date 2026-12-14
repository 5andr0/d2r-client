//! Predict the local Grim Ward totem point (client do 41). Search within 50 subtiles of the
//! corpse for a center and four side cells clear of unit presence (0x1000). A small unit
//! occupies one cell and a large unit a cross. Players and monsters of monstats2 `SizeX` 1 or 2
//! are small. Size 3 is large. Size 0, BaseId 38 and dead units have no presence. Town-capable
//! classes without `interact` use pet presence instead. Only known players and monsters contribute
//! to the estimated grid. Retail D2R parity remains unverified.
//! Off switch: `D2R_GRIM_WARD_SPOT=0` (the corpse's own point, as before).

use std::collections::HashSet;

/// Grim Ward (skills.txt row 150).
pub const GRIM_WARD: u16 = 150;
/// Maximum search radius in subtiles.
const MAX_DISTANCE: i32 = 0x32;
const CROSS: [(i32, i32); 5] = [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)];

pub fn on() -> bool {
    std::env::var("D2R_GRIM_WARD_SPOT").map_or(true, |v| v.trim() != "0")
}

/// Unit presence footprint for mask 0x1000.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    None,
    /// The unit's cell.
    Small,
    /// The cross around the unit's cell.
    Big,
}

/// Map monstats2 `SizeX` to a footprint, excluding pets and BaseId 38. Assume small for unknown sizes.
pub fn monster_presence(size_x: Option<i32>, pet: bool, base_class: Option<u16>) -> Presence {
    if pet || base_class == Some(38) {
        return Presence::None;
    }
    match size_x {
        Some(0) => Presence::None,
        Some(3) => Presence::Big,
        Some(s) if !(0..=3).contains(&s) => Presence::Small, // Unknown sizes count as small.
        _ => Presence::Small,
    }
}

/// The cells carrying 0x1000 for units at their points.
pub fn presence_cells(units: impl IntoIterator<Item = ((i32, i32), Presence)>) -> HashSet<(i32, i32)> {
    let mut cells = HashSet::new();
    for ((x, y), p) in units {
        match p {
            Presence::None => {}
            Presence::Small => {
                cells.insert((x, y));
            }
            Presence::Big => cells.extend(CROSS.iter().map(|&(dx, dy)| (x + dx, y + dy))),
        }
    }
    cells
}

/// Keep a clear starting cross. Otherwise choose the nearest clear cross by Manhattan distance
/// on the first available ring. Break ties in scan order, checking left then right by row,
/// then top and bottom by column. Return `None` if no ring has an opening.
pub fn free_spot(start: (i32, i32), occupied: &HashSet<(i32, i32)>) -> Option<(i32, i32)> {
    let clear = |x: i32, y: i32| CROSS.iter().all(|&(dx, dy)| !occupied.contains(&(x + dx, y + dy)));
    let (sx, sy) = start;
    if clear(sx, sy) {
        return Some(start);
    }
    for r in 1..MAX_DISTANCE {
        let mut best: Option<((i32, i32), i32)> = None;
        let mut consider = |x: i32, y: i32| {
            if clear(x, y) {
                let d = (x - sx).abs() + (y - sy).abs();
                if best.is_none_or(|(_, b)| d < b) {
                    best = Some(((x, y), d));
                }
            }
        };
        for y in sy - r..=sy + r {
            consider(sx - r, y);
            consider(sx + r, y);
        }
        for x in sx - (r - 1)..=sx + (r - 1) {
            consider(x, sy - r);
            consider(x, sy + r);
        }
        if let Some((p, _)) = best {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grim_ward_totem_moves_off_the_hero_to_the_nearest_clear_cross() {
        // A clear corpse point stays.
        assert_eq!(free_spot((10, 10), &presence_cells([((20, 20), Presence::Small)])), Some((10, 10)));
        // The hero on the corpse point: the four side cells hold the hero in their crosses, so the ring's corners
        // (distance 2) are clear; the first in scan order is (9, 9).
        let hero = presence_cells([((10, 10), Presence::Small)]);
        assert_eq!(free_spot((10, 10), &hero), Some((9, 9)));
        // One cell away from the hero: the corpse point's cross holds the hero, the nearest clear cell is chosen.
        assert_eq!(free_spot((11, 10), &hero), Some((12, 10)));
        // A big unit blocks its cross.
        let big = presence_cells([((10, 10), Presence::Big)]);
        assert!(!big.is_empty() && big.contains(&(10, 11)) && big.len() == 5);
        // (10, 12)'s cross holds (10, 11); (9, 12) at distance 1 is the first clear cell.
        assert_eq!(free_spot((10, 12), &big), Some((9, 12)));
    }

    #[test]
    fn grim_ward_presence_follows_size_pet_and_base_rules() {
        assert_eq!(monster_presence(Some(0), false, None), Presence::None);
        assert_eq!(monster_presence(Some(1), false, None), Presence::Small);
        assert_eq!(monster_presence(Some(2), false, None), Presence::Small);
        assert_eq!(monster_presence(Some(3), false, None), Presence::Big);
        assert_eq!(monster_presence(Some(2), true, None), Presence::None);
        assert_eq!(monster_presence(Some(2), false, Some(38)), Presence::None);
    }
}
