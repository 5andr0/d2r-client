//! Bestiary speculative residency policy. Sizes are admission allowances, not asset LODs.
use std::time::Duration;

const MIB: u64 = 1 << 20;
pub(super) const SAMPLE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug)]
pub(super) struct Budget {
    pub usage: u64,
    pub room_cap: u64,
    pub limit: u64,
    pub commit_free: u64,
    pub ram_free: u64,
}
impl Budget {
    pub fn headroom(self) -> u64 {
        self.limit.saturating_sub(self.usage).min(self.room_cap)
    }

    // Leave space for the current actor, effects, display resizing and unrelated allocations.
    fn reserve(self) -> u64 {
        (self.limit / 8).clamp(512 * MIB, 1280 * MIB)
    }

    pub fn pressure(self) -> bool {
        self.headroom() < self.reserve()
            || self.commit_free < 2 * 1024 * MIB
            || self.ram_free < 512 * MIB
    }

    /// Prefer releasing unused speculative owners in the band above the hard eviction floor.
    pub fn trim_speculative(self) -> bool {
        self.pressure() || self.headroom() < self.reserve() + 256 * MIB
    }

    pub fn admits(self) -> bool {
        // The five original scenes added ~1.72 GiB resident on the test adapter.
        // Allow 1 GiB for a single incoming stage including transient staging.
        self.headroom() >= self.reserve().saturating_add(1024 * MIB)
            && source_headroom(self.commit_free, self.ram_free)
    }
}

/// Never evict the live scene. Retire every never-visited cached scene at once;
/// hard pressure can then retire one visited scene per fresh budget reading.
pub(super) fn eviction_list(
    retained: impl Iterator<Item = u8>, last_used: &[u64; 5], hard: bool,
) -> Vec<u8> {
    let mut victims = Vec::new();
    let mut oldest = None;
    for act in retained {
        let last = last_used[usize::from(act - 1)];
        if last == 0 {
            victims.push(act);
        } else if oldest.is_none_or(|(age, _)| last < age) {
            oldest = Some((last, act));
        }
    }
    if hard && victims.is_empty() {
        victims.extend(oldest.map(|(_, act)| act));
    }
    victims
}

/// A visible Stone draw must be encoded and its frame submitted for display
/// before this opening can start work for any unselected Act.
#[derive(Default)]
pub(super) struct Opening {
    encoded: bool,
    shown: bool,
}
impl Opening {
    pub fn encoded_stone(&mut self) { self.encoded = true; }
    pub fn new_frame(&mut self) { self.encoded = false; }
    pub fn presented(&mut self) -> bool {
        let first = self.encoded && !self.shown;
        self.shown |= std::mem::take(&mut self.encoded);
        first
    }
    pub fn shown(&self) -> bool { self.shown }
}

pub(super) fn source_headroom(commit_free: u64, ram_free: u64) -> bool {
    commit_free >= 4 * 1024 * MIB && ram_free >= 1536 * MIB
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admission_reserves_room_for_foreground_and_one_inflight_stage() {
        let g = 1024 * MIB;
        assert!(
            Budget {
                limit: 6 * g,
                room_cap: u64::MAX,
                usage: 3 * g,
                commit_free: 6 * g,
                ram_free: 4 * g
            }
            .admits()
        );
        let near = Budget {
            limit: 6 * g,
            room_cap: u64::MAX,
            usage: 4 * g + 512 * MIB,
            commit_free: 6 * g,
            ram_free: 4 * g,
        };
        assert!(!near.admits() && !near.pressure());
        assert!(
            !Budget {
                usage: 0,
                commit_free: 3 * g,
                ..near
            }
            .admits()
        );
        assert!(
            Budget {
                usage: 0,
                commit_free: g,
                ..near
            }
            .pressure()
        );
        assert!(
            !Budget {
                usage: 0,
                ram_free: g,
                ..near
            }
            .admits()
        );
        for (usage, limit) in [(5 * g + 512 * MIB, 6 * g), (7 * g, 6 * g), (0, 0)] {
            let b = Budget {
                room_cap: u64::MAX,
                usage,
                limit,
                commit_free: 6 * g,
                ram_free: 4 * g,
            };
            assert!(!b.admits() && b.pressure());
        }
    }
    #[test]
    fn room_left_at_thirteen_and_fourteen_point_seven_of_sixteen() {
        let g = 1024 * MIB;
        let starting = Budget {
            usage: 13 * g,
            limit: 16 * g,
            room_cap: u64::MAX,
            ram_free: 8 * g,
            commit_free: 12 * g,
        };
        assert!(starting.admits());
        let busy = Budget {
            usage: 16 * g - 1331 * MIB,
            ..starting
        };
        assert!(!busy.admits() && busy.trim_speculative() && !busy.pressure());
        let under_floor = Budget {
            usage: 15 * g,
            ..starting
        };
        assert!(under_floor.pressure());
    }
    #[test]
    fn falling_budget_retires_all_unvisited_before_oldest_visited() {
        let g = 1024 * MIB;
        for capacity in [6*g, 8*g, 16*g] {
            let before = Budget {
                usage: capacity - 3*g, limit: capacity, room_cap: 3*g,
                commit_free: 6*g, ram_free: 4*g,
            };
            assert!(before.admits());
            let shrink = Budget { limit: before.usage + 400*MIB, ..before };
            assert!(shrink.pressure() && !shrink.admits());
            let board_only = Budget { room_cap: 400*MIB, ..before };
            assert!(board_only.pressure() && !board_only.admits());
        }
        let ages = [0, 4, 7, 0, 3];
        assert_eq!(eviction_list([1,2,4,5].into_iter(), &ages, false), [1,4]);
        assert_eq!(eviction_list([1,2,4,5].into_iter(), &ages, true), [1,4]);
        assert_eq!(eviction_list([2,5].into_iter(), &ages, true), [5]);
        assert!(eviction_list([2,5].into_iter(), &ages, false).is_empty());
    }
    #[test]
    fn first_stone_requires_a_presented_composite_in_this_opening() {
        let mut gate = Opening::default();
        assert!(!gate.presented());
        gate.encoded_stone();
        assert!(!gate.shown());
        gate.new_frame(); // abandoned encoder
        assert!(!gate.presented());
        gate.encoded_stone();
        assert!(gate.presented());
        for _ in 0..5 { gate.new_frame(); assert!(gate.shown()); assert!(!gate.presented()); }
        assert!(!Opening::default().shown());
        assert!(!source_headroom(3 << 30, 8 << 30));
    }
}
