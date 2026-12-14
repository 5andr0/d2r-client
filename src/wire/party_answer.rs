//! NET.client-wiring.c2s.5d.pending-refusal: the answer windows of the Party screen's 0x5D requests (squelch and
//! hostile 0x5D 3 / 4, `d2_gs::party_roster::RelationRequests`; corpse loot 0x5D 1, `PartyLootRequests`).
//!
//! Both gates allow one request at a time and wait for the server's flags (0x8C / 0x75). The server answers a squelch,
//! a hardcore loot change and a declaration inside the 60 s hostile delay (0x5A 0x10 with the current flags both
//! ways). It refuses a declaration out of town or below level 9 silently (D2MOO `PARTYSCREEN_ToggleHostile`; the
//! client gate checks both on its own roster and room facts, which can be stale). Without an answer the gate stayed
//! shut for the rest of the game, for every row. A request that waited [`PARTY_ANSWER_MS`] after its complete write
//! is a silent refusal and its gate reopens, like the 0x5E gate (`PartyRequests::retire_unanswered`). A failed write
//! reopens the gate at once.
//!
//! Client limitation: the session writer reports no byte progress for 0x5D (`Session::send_message`,
//! `send_party_loot`), so a zero-byte transient and a partial write look the same here. Both reopen the gate.

pub use d2_gs::party_roster::PARTY_ANSWER_MS;

use d2_gs::d2gs::GameFlags;
use d2_gs::party_roster::{PartyLootCommand, PartyLootRefusal, PartyLootRequests, PartyRoster};

/// When the current 0x5D request was written (session clock, ms); None: nothing written waits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnswerClock(Option<u64>);

impl AnswerClock {
    /// The request was written completely at `now_ms`.
    pub fn written(&mut self, now_ms: u64) {
        self.0 = Some(now_ms);
    }

    /// The request was not written, or its gate was reopened.
    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// The written request waited the whole answer window. Read only when the gate refuses with `Pending`: a clock
    /// of an answered request is never consulted (the next complete write replaces it).
    pub fn expired(&self, now_ms: u64) -> bool {
        self.0.is_some_and(|t| now_ms.saturating_sub(t) >= PARTY_ANSWER_MS)
    }
}

/// The corpse-loot request of a Party screen click (`PartyLootRequests::request`). A request still pending after a
/// written request's whole answer window is a silent refusal: the gate reopens and the click is asked again.
pub fn party_loot_request(
    requests: &mut PartyLootRequests,
    clock: &mut AnswerClock,
    roster: &PartyRoster,
    game: &GameFlags,
    player: u32,
    allow: bool,
    now_ms: u64,
) -> Result<PartyLootCommand, PartyLootRefusal> {
    match requests.request(roster, game, player, allow) {
        Err(PartyLootRefusal::Pending) if clock.expired(now_ms) => {
            eprintln!("party loot: the last request had no flag answer (silent refusal); the gate reopens");
            requests.cancel();
            clock.clear();
            requests.request(roster, game, player, allow)
        }
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Wire;
    use crate::wire::commands::{Refusal, WireCommand};
    use crate::world::ClientWorld;
    use d2_gs::party_roster::{GAME_FLAG_HARDCORE, RelationKind, RelationRefusal, SRV_PLAYER_JOIN, SRV_RELATION};

    fn apply(world: &mut ClientWorld, bytes: &[u8]) {
        let (event, used) = d2_gs::d2gs::decode_world(bytes).unwrap().unwrap();
        assert_eq!(used, bytes.len());
        world.apply(&event);
    }

    fn join(player: u32, name: &str, level: u16) -> Vec<u8> {
        let mut p = vec![SRV_PLAYER_JOIN, 0, 0];
        p.extend_from_slice(&player.to_le_bytes());
        p.push(3);
        let mut n = [0u8; 16];
        n[..name.len()].copy_from_slice(name.as_bytes());
        p.extend_from_slice(&n);
        for v in [level, 0xFFFF, 0, 0, 0] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&[0, 0]);
        let len = p.len() as u16;
        p[1..3].copy_from_slice(&len.to_le_bytes());
        p
    }

    /// Local player 1 ("Me") and Paly (2), with the published flags of 1 toward 2.
    fn roster(flags: u8) -> ClientWorld {
        let mut world = ClientWorld::new("Me");
        let mut assign = [0u8; 26];
        assign[0] = 0x59;
        assign[1] = 1;
        assign[5] = 3;
        assign[6..8].copy_from_slice(b"Me");
        assign[22..26].copy_from_slice(&[40, 0, 50, 0]);
        apply(&mut world, &assign);
        apply(&mut world, &join(1, "Me", 30));
        apply(&mut world, &join(2, "Paly", 24));
        apply(&mut world, &[SRV_RELATION, 1, 0, 0, 0, 2, 0, 0, 0, flags, 0]);
        world
    }

    #[test]
    fn the_answer_clock_expires_only_after_the_whole_window() {
        let mut clock = AnswerClock::default();
        assert!(!clock.expired(u64::MAX), "nothing written");
        clock.written(10_000);
        assert!(!clock.expired(10_000 + PARTY_ANSWER_MS - 1));
        assert!(clock.expired(10_000 + PARTY_ANSWER_MS));
        clock.written(20_000);
        assert!(!clock.expired(10_000 + PARTY_ANSWER_MS), "a later write replaces the clock");
        clock.clear();
        assert!(!clock.expired(u64::MAX));
    }

    /// c2s.5d.pending-refusal: an unanswered squelch keeps every relation toggle shut until its window ends; a failed
    /// write reopens the gate at once; an answered toggle never reports a silent refusal.
    #[test]
    fn wire_party_relation_silent_refusal_and_failed_write_reopen_the_gate() {
        let squelch = |on| WireCommand::Relation { kind: RelationKind::Squelch, player: 2, on };
        let pending = || -> Result<d2_gs::d2gs_messages::ClientMessage, Refusal> { Err(Refusal::Relation(RelationRefusal::Pending)) };

        // Silent refusal: the squelch is written at 1000 and no 0x8C / 0x75 answers it.
        let world = roster(0);
        let mut wire = Wire::new();
        assert_eq!(wire.relation_command(&squelch(true), &world, 0).unwrap().encode(), vec![0x5D, 3, 1, 2, 0, 0, 0]);
        wire.relation_written(1_000);
        assert_eq!(wire.relation_command(&squelch(true), &world, 1_000 + PARTY_ANSWER_MS - 1), pending());
        assert_eq!(wire.relation_command(&squelch(true), &world, 1_000 + PARTY_ANSWER_MS).unwrap().encode(), vec![0x5D, 3, 1, 2, 0, 0, 0]);

        // A failed write releases the toggle at once, before any window.
        let mut wire = Wire::new();
        wire.relation_command(&squelch(true), &world, 0).unwrap();
        wire.relation_unsent();
        assert_eq!(wire.relation_command(&squelch(true), &world, 1).unwrap().encode(), vec![0x5D, 3, 1, 2, 0, 0, 0]);

        // A toggle that was never written (no clock) stays pending: only a written request can time out.
        let mut wire = Wire::new();
        wire.relation_command(&squelch(true), &world, 0).unwrap();
        assert_eq!(wire.relation_command(&squelch(true), &world, u64::MAX), pending());

        // The server answers: the flags change, the next click asks for the opposite; nothing waits.
        let mut world = roster(0);
        let mut wire = Wire::new();
        wire.relation_command(&squelch(true), &world, 0).unwrap();
        wire.relation_written(0);
        apply(&mut world, &[SRV_RELATION, 1, 0, 0, 0, 2, 0, 0, 0, 4, 0]);
        assert_eq!(wire.relation_command(&squelch(true), &world, 10), Err(Refusal::Relation(RelationRefusal::Unchanged)));
        assert_eq!(wire.relation_command(&squelch(false), &world, 10).unwrap().encode(), vec![0x5D, 3, 0, 2, 0, 0, 0]);
    }

    /// c2s.5d.pending-refusal: the hardcore corpse-loot gate reopens after an unanswered write, the same way.
    #[test]
    fn party_loot_silent_refusal_reopens_the_gate_after_the_answer_window() {
        let world = roster(0);
        let hardcore = d2_gs::d2gs::GameFlags { difficulty: 0, flags: GAME_FLAG_HARDCORE, expansion: true, ladder: false };
        let mut requests = PartyLootRequests::default();
        let mut clock = AnswerClock::default();
        let first = super::party_loot_request(&mut requests, &mut clock, &world.party, &hardcore, 2, true, 0).unwrap();
        assert_eq!(first.encode(), [0x5D, 1, 1, 2, 0, 0, 0]);
        clock.written(500);
        assert_eq!(
            super::party_loot_request(&mut requests, &mut clock, &world.party, &hardcore, 2, true, 500 + PARTY_ANSWER_MS - 1),
            Err(PartyLootRefusal::Pending)
        );
        assert_eq!(
            super::party_loot_request(&mut requests, &mut clock, &world.party, &hardcore, 2, true, 500 + PARTY_ANSWER_MS),
            Ok(first)
        );
    }
}
