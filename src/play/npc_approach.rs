//! Queue NPC interactions until the server confirms the hero is close enough. A drawn
//! arrival can precede server arrival, especially in town. Keep the queue across repeat walks.
//!
//! For 1.14d, use `crate::monster_motion::unit_range` with both unit sizes. Retail D2R
//! parity is unverified. A 0x13 within 50 can stop an interactive NPC for 40 frames.
//! Within 6, a free player can begin interaction and receive 0x27. An existing interaction
//! or cursor item can prevent it. At 7 or 8 the server can run to the NPC and interact.
//! Beyond 8, approach first.
//!
//! Local 0x95 / 0x96 updates can follow life, mana or stamina changes, or movement of at least
//! two subtiles after four quiet updates. Town runs use no stamina, so confirmation can lag.
//! A 0x4B refresh can elicit a 0x15 position update.
//!
//! This module decides when to act. `approach` writes the packets.
//! - The range of the 0x13 is the server's range ([`SERVER_BEGIN`]) between the NPC's current point and a hero point
//!   the server confirmed after the last walk was written.
//! - While the drawn walk runs, nothing is decided unless such a confirmation is already in range.
//! - After the drawn arrival: with no such confirmation, the client asks for one (0x4B for its own player, a 1.14d
//!   client command), at most every [`ASK_GAP_MS`] and [`ASKS`] times a walk.
//! - A confirmation out of range walks again to the NPC's current point (0x59 + 0x02 / 0x04, the NPC stops at the
//!   0x59), so the drawn walk starts from the server's point again, at most [`WALKS`] times a press. The same holds
//!   when the NPC walked out of the drawn hero's range while the hero stood. The queued interaction is kept.
//! - A written 0x13 waits [`reply_grace`] for its 0x27. Without one, a fresh confirmation decides: in range, the 0x13
//!   is written once more ([`SENDS`] in all); out of range, a walk. A second unanswered 0x13 in range is the
//!   last attempt. Retry limits and the decision to request a refresh are client policy.
//! - `D2R_NPC_SERVER_RANGE=0`: off (the drawn hero decides, as before).

/// Maximum distance for immediate NPC interaction.
pub const SERVER_BEGIN: i32 = 6;
/// Maximum distance for the server to approach and interact.
#[cfg_attr(not(test), allow(dead_code))] // documents the refused band; the tests check against it
pub const SERVER_REFUSE: i32 = 50;
/// HOST POLICY: walks to the NPC per press (the press's own walk included).
pub const WALKS: u8 = 4;
/// HOST POLICY: 0x4B asks per walk.
pub const ASKS: u8 = 3;
/// HOST POLICY: the shortest time between two asks (ms).
pub const ASK_GAP_MS: u64 = 450;
/// HOST POLICY: 0x13 writes per press (the first and one re-send).
pub const SENDS: u8 = 2;
/// HOST POLICY: the drawn arrival waits this long (ms) for a natural confirmation before it asks.
pub const ARRIVAL_WAIT_MS: u64 = 120;
/// HOST POLICY: the whole press ends this long (ms) after its last walk.
pub const EXPIRE_MS: u64 = 8_000;

/// The switch (module note).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("D2R_NPC_SERVER_RANGE").map_or(true, |v| v.trim() != "0"))
}

/// The time (ms) a written 0x13 waits for its 0x27 (HOST POLICY: two round trips and a margin).
pub fn reply_grace(rtt: u64) -> u64 {
    (2 * rtt + 250).clamp(300, 900)
}

/// Unit distance between the hero (size 2) and the NPC (monstats2 `SizeX`).
pub fn server_range(hero: [i32; 2], npc: [i32; 2], npc_size: i32) -> i32 {
    crate::monster_motion::unit_range(npc[0] - hero[0], npc[1] - hero[1], npc_size, super::approach::PLAYER_SIZE)
}

/// What the NPC press does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NpcStep {
    Wait,
    /// Write the 0x13 (`resend`: the second one).
    Interact { resend: bool },
    /// Write 0x4B for the own player.
    Ask,
    /// Write 0x59 + 0x02 / 0x04 to the NPC's current point.
    Walk { why: &'static str },
    /// The 0x27 came: the press is over.
    Done,
    /// The press ends without a menu.
    Drop { why: &'static str },
}

/// What the tick knows.
#[derive(Clone, Copy, Debug)]
pub struct NpcFacts {
    pub now: u64,
    /// The last hero point the server sent (0x15, 0x95, 0x96, 0x16, 0x0D) and when it came.
    pub confirmed: Option<([i32; 2], u64)>,
    /// The NPC's current point and monstats2 `SizeX`.
    pub npc: [i32; 2],
    pub npc_size: i32,
    /// The drawn hero's sub-tile and whether its walk is still drawn.
    pub drawn: Option<[i32; 2]>,
    pub drawn_moving: bool,
    /// The 0x27 for this NPC came after the first 0x13.
    pub answered: bool,
    pub rtt: u64,
}

/// One press's state (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NpcApproach {
    pub pressed_ms: u64,
    /// The last walk written (the press's own one first).
    pub walked_ms: u64,
    pub walks: u8,
    /// When the drawn walk was first seen ended since the last walk.
    pub arrived_ms: Option<u64>,
    pub asked_ms: Option<u64>,
    pub asks: u8,
    pub sent_ms: Option<u64>,
    pub sends: u8,
}

impl NpcApproach {
    /// A press whose walk was written at `now`.
    pub fn walked(now: u64) -> Self {
        Self { pressed_ms: now, walked_ms: now, walks: 1, arrived_ms: None, asked_ms: None, asks: 0, sent_ms: None, sends: 0 }
    }

    /// A press in range at once: its 0x13 was written at `now`.
    pub fn sent(now: u64) -> Self {
        Self { pressed_ms: now, walked_ms: now, walks: 0, arrived_ms: None, asked_ms: None, asks: 0, sent_ms: Some(now), sends: 1 }
    }

    /// The server point counts when it came after the last walk (an older one is where the server WAS).
    fn fresh(&self, f: &NpcFacts, since: u64) -> Option<i32> {
        f.confirmed.filter(|&(_, at)| at >= since).map(|(p, _)| server_range(p, f.npc, f.npc_size))
    }

    /// The decision (module note). It does not change the state; [`Self::apply`] does.
    pub fn step(&self, f: &NpcFacts) -> NpcStep {
        if f.answered {
            return NpcStep::Done;
        }
        if f.now.saturating_sub(self.walked_ms) >= EXPIRE_MS {
            return NpcStep::Drop { why: "no 0x27 and no server point in range before the press expired" };
        }
        let since_walk = self.fresh(f, self.walked_ms);
        if let Some(sent) = self.sent_ms {
            if f.now.saturating_sub(sent) < reply_grace(f.rtt) {
                return NpcStep::Wait;
            }
            // Unanswered: a server point after the 0x13 decides.
            return match self.fresh(f, sent) {
                Some(d) if d <= SERVER_BEGIN && self.sends < SENDS => NpcStep::Interact { resend: true },
                Some(d) if d <= SERVER_BEGIN => NpcStep::Drop { why: "the server's hero is in range and the 0x13 stays unanswered" },
                Some(_) => self.walk("the server's hero stood out of range after the 0x13"),
                None => self.ask(f.now, sent),
            };
        }
        // A server point in range after the walk: interact, the drawn walk may still be on its way.
        if since_walk.is_some_and(|d| d <= SERVER_BEGIN) {
            return NpcStep::Interact { resend: false };
        }
        if f.drawn_moving {
            return NpcStep::Wait;
        }
        let arrived = self.arrived_ms.unwrap_or(f.now);
        // The NPC walked off while the drawn hero stood: walk to its current point.
        if let Some(drawn) = f.drawn
            && server_range(drawn, f.npc, f.npc_size) > SERVER_BEGIN
            && self.asked_ms.is_none()
        {
            return self.walk("the NPC is out of the drawn hero's range");
        }
        match since_walk {
            // The server's point after the walk is out of range: its run ended short or is still on: walk again
            // from there (the drawn walk starts at the server's point).
            Some(_) if self.asked_ms.is_some_and(|asked| f.confirmed.is_some_and(|(_, at)| at >= asked)) => {
                self.walk("the server's hero is out of range after the walk")
            }
            _ if f.now.saturating_sub(arrived) < ARRIVAL_WAIT_MS => NpcStep::Wait,
            _ => self.ask(f.now, self.walked_ms),
        }
    }

    fn walk(&self, why: &'static str) -> NpcStep {
        if self.walks >= WALKS {
            return NpcStep::Drop { why: "the walks of this press are used up" };
        }
        NpcStep::Walk { why }
    }

    /// Ask for the server's point (after `since`), or wait for the answer of the last ask.
    fn ask(&self, now: u64, since: u64) -> NpcStep {
        let since_ask = self.asked_ms.filter(|&a| a >= since).map(|a| now.saturating_sub(a));
        if since_ask.is_some_and(|gap| gap < ASK_GAP_MS) {
            return NpcStep::Wait;
        }
        if self.asks >= ASKS {
            return self.walk("the server sent no point for the asks of this walk");
        }
        NpcStep::Ask
    }

    /// The state after `step` was written at `now` (Wait marks the drawn arrival).
    pub fn apply(&mut self, step: NpcStep, f: &NpcFacts) {
        match step {
            NpcStep::Wait => {
                if !f.drawn_moving && self.arrived_ms.is_none() {
                    self.arrived_ms = Some(f.now);
                }
            }
            NpcStep::Interact { .. } => {
                self.sent_ms = Some(f.now);
                self.sends += 1;
            }
            NpcStep::Ask => {
                self.asked_ms = Some(f.now);
                self.asks += 1;
            }
            NpcStep::Walk { .. } => {
                *self = Self { pressed_ms: self.pressed_ms, walked_ms: f.now, walks: self.walks + 1, arrived_ms: None, asked_ms: None, asks: 0, sent_ms: None, sends: self.sends };
            }
            NpcStep::Done | NpcStep::Drop { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NPC: [i32; 2] = [4532, 4606];

    fn facts(now: u64, confirmed: Option<([i32; 2], u64)>, drawn: [i32; 2], moving: bool) -> NpcFacts {
        NpcFacts { now, confirmed, npc: NPC, npc_size: 2, drawn: Some(drawn), drawn_moving: moving, answered: false, rtt: 40 }
    }

    /// Run `a` through `steps` facts, applying each step; returns the steps.
    fn drive(a: &mut NpcApproach, fs: &[NpcFacts]) -> Vec<NpcStep> {
        fs.iter().map(|f| {
            let s = a.step(f);
            a.apply(s, f);
            s
        }).collect()
    }

    /// For two size 2 units, an interaction can begin at unit distance 6 or less.
    #[test]
    fn the_server_range_is_the_classic_unit_distance() {
        assert_eq!(server_range([4529, 4607], NPC, 2), 1, "akara-03: the server's hero ended next to Akara");
        assert_eq!(server_range([4532, 4601], NPC, 2), 4, "5 sub-tiles on an axis");
        assert_eq!(server_range([4532, 4600], NPC, 2), SERVER_BEGIN, "6 sub-tiles on an axis begins (near table 6)");
        assert_eq!(server_range([4532, 4599], NPC, 2), 8, "7 sub-tiles on an axis is the server's own walk (near table 8)");
        assert!(server_range([4518, 4617], NPC, 2) > 8, "akara-03 press: 14/11 apart is beyond the server walk");
        assert!(server_range([4532, 4606 + 30], NPC, 2) > SERVER_REFUSE, "30 on an axis is refused");
    }

    /// Mode A (akara-03): the drawn hero stood 1 sub-tile from the stop at the press, the server's hero was 14 away.
    /// The old order wrote the 0x13 at once; now the drawn arrival asks for the server's point first.
    #[test]
    fn a_drawn_arrival_asks_for_the_server_point_before_the_0x13() {
        let mut a = NpcApproach::walked(1_000);
        let stale = Some(([4518, 4617], 500));
        let s = drive(&mut a, &[
            facts(1_010, stale, [4529, 4608], false),
            facts(1_100, stale, [4529, 4608], false),
            facts(1_140, stale, [4529, 4608], false),
        ]);
        assert_eq!(s, [NpcStep::Wait, NpcStep::Wait, NpcStep::Ask], "the stale point before the walk does not count");
        // the 0x15 answer: the server's hero still runs, 10 away
        let s = drive(&mut a, &[facts(1_190, Some(([4524, 4613], 1_190)), [4529, 4608], false)]);
        assert_eq!(s, [NpcStep::Walk { why: "the server's hero is out of range after the walk" }]);
        assert_eq!((a.walks, a.asks, a.walked_ms), (2, 0, 1_190));
        // the new walk is drawn from the server's point; the next 0x96 / 0x15 is in range
        let s = drive(&mut a, &[
            facts(1_300, Some(([4524, 4613], 1_190)), [4527, 4611], true),
            facts(1_700, Some(([4530, 4608], 1_650)), [4529, 4608], true),
        ]);
        assert_eq!(s, [NpcStep::Wait, NpcStep::Interact { resend: false }], "in range on the server: interact while drawn");
    }

    /// A confirmation in range that came before the walk does not count; one after it does, even mid-walk.
    #[test]
    fn only_a_server_point_after_the_walk_counts() {
        let a = NpcApproach::walked(2_000);
        assert_eq!(a.step(&facts(2_100, Some(([4530, 4608], 1_999)), [4520, 4615], true)), NpcStep::Wait);
        assert_eq!(a.step(&facts(2_100, Some(([4530, 4608], 2_050)), [4520, 4615], true)), NpcStep::Interact { resend: false });
    }

    /// The written 0x13 waits for its 0x27; without it a fresh point in range re-sends once, then the queue ends.
    #[test]
    fn an_unanswered_0x13_is_sent_once_more_in_range() {
        let mut a = NpcApproach::walked(0);
        let f = |now, conf_at| facts(now, Some(([4530, 4608], conf_at)), [4530, 4608], false);
        assert_eq!(drive(&mut a, &[f(100, 50)]), [NpcStep::Interact { resend: false }]);
        let grace = reply_grace(40);
        assert_eq!(drive(&mut a, &[f(100 + grace - 1, 50)]), [NpcStep::Wait], "inside the grace");
        assert_eq!(drive(&mut a, &[f(100 + grace, 50)]), [NpcStep::Ask], "no point after the 0x13: ask");
        assert_eq!(drive(&mut a, &[f(100 + grace + 10, 50)]), [NpcStep::Wait], "the ask gap");
        let answered = 100 + grace + 40;
        assert_eq!(drive(&mut a, &[f(answered, answered)]), [NpcStep::Interact { resend: true }]);
        assert_eq!(a.sends, SENDS);
        let later = answered + grace + 60;
        assert_eq!(a.step(&f(later, later)), NpcStep::Drop { why: "the server's hero is in range and the 0x13 stays unanswered" });
        let mut done = f(later, later);
        done.answered = true;
        assert_eq!(a.step(&done), NpcStep::Done, "the 0x27 ends the press");
    }

    /// kashya-03 (the server's run ended 7 sub-tiles off): an unanswered 0x13 and a point out of range walk again.
    #[test]
    fn a_server_end_out_of_range_walks_again() {
        let mut a = NpcApproach::sent(0);
        let grace = reply_grace(40);
        let off = Some(([4532, 4599], grace + 5));
        assert_eq!(a.step(&facts(grace + 10, off, [4532, 4604], false)), NpcStep::Walk { why: "the server's hero stood out of range after the 0x13" });
        a.apply(NpcStep::Walk { why: "" }, &facts(grace + 10, off, [4532, 4604], false));
        assert_eq!((a.walks, a.sent_ms, a.sends), (1, None, 1), "the walk keeps the send count");
    }

    /// Mode B (akara-01, Gheed walks): the NPC left the drawn hero's range while the hero stood: walk to its
    /// current point and keep the queue; bounded by WALKS.
    #[test]
    fn a_walking_npc_is_followed_to_its_current_point() {
        let mut a = NpcApproach::walked(0);
        let mut moved = facts(500, None, [4529, 4608], false);
        moved.npc = [4520, 4620];
        assert_eq!(a.step(&moved), NpcStep::Walk { why: "the NPC is out of the drawn hero's range" });
        for _ in 1..WALKS {
            a.apply(NpcStep::Walk { why: "" }, &moved);
        }
        assert_eq!(a.walks, WALKS);
        assert_eq!(a.step(&moved), NpcStep::Drop { why: "the walks of this press are used up" });
    }

    /// Asks are spaced and bounded per walk; a silent server leads to a walk.
    #[test]
    fn asks_are_spaced_and_bounded() {
        let mut a = NpcApproach::walked(0);
        let drawn = [4530, 4608];
        let mut steps = Vec::new();
        let mut now = 10;
        while now < 4_000 {
            let f = facts(now, None, drawn, false);
            let s = a.step(&f);
            a.apply(s, &f);
            if s != NpcStep::Wait {
                steps.push((now, s));
            }
            if matches!(s, NpcStep::Walk { .. }) {
                break;
            }
            now += 10;
        }
        let asks: Vec<u64> = steps.iter().filter(|(_, s)| *s == NpcStep::Ask).map(|(t, _)| *t).collect();
        assert_eq!(asks.len(), usize::from(ASKS));
        assert!(asks.windows(2).all(|w| w[1] - w[0] >= ASK_GAP_MS), "{asks:?}");
        assert_eq!(asks[0], 10 + ARRIVAL_WAIT_MS, "the first ask after the arrival wait");
        assert!(matches!(steps.last(), Some((_, NpcStep::Walk { why: "the server sent no point for the asks of this walk" }))));
    }

    #[test]
    fn the_press_expires_after_its_last_walk() {
        let a = NpcApproach::walked(0);
        assert!(matches!(a.step(&facts(EXPIRE_MS, None, [4530, 4608], false)), NpcStep::Drop { .. }));
        assert_eq!(a.step(&facts(EXPIRE_MS - 1, None, [4530, 4608], true)), NpcStep::Wait);
    }

    #[test]
    fn the_reply_grace_follows_the_round_trip() {
        assert_eq!(reply_grace(0), 300);
        assert_eq!(reply_grace(100), 450);
        assert_eq!(reply_grace(1_000), 900);
    }
}
