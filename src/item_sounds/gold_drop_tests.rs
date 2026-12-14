//! Manual gold drops through the confirmed ground state and a device-free mixer.
use super::{ItemSounds, Played, tests::drop_mixer};
use crate::ground_pick::tests::{compact_gold_packet, gold_catalog};
use crate::ground_pick::{GroundAmount, GroundItemView, ground_items};
use crate::live_items::{LiveItems, OWN_GOLD_DROP_WINDOW};
use d2_items::items::ItemAction::{self, AddToGround, DropToGround, OnGround};
use d2r_audio::items::CueAt;
use std::time::{Duration, Instant};

struct Drops {
    items: LiveItems,
    sounds: ItemSounds,
}

impl Drops {
    fn new() -> Self {
        Self {
            items: LiveItems::new(Some(gold_catalog())),
            sounds: drop_mixer().0,
        }
    }

    fn receive(&mut self, action: ItemAction, id: u32, x: u16, amount: u32) -> GroundItemView {
        let packet = compact_gold_packet(action, id, x, amount);
        self.items.apply(&packet);
        self.sounds.server_item_live(&packet, &self.items);
        let view = ground_items(&self.items)
            .into_iter()
            .find(|v| v.key.id == id)
            .expect("confirmed pile");
        // An undecoded amount would take the permissive match path.
        assert_eq!(view.amount, GroundAmount::Gold(amount));
        view
    }

    fn advance_ms(&mut self, ms: u64) -> Vec<Played> {
        let player = self.sounds.player.as_mut().unwrap();
        let played = player.advance(Duration::from_millis(ms).as_secs_f64());
        self.sounds.report(played.clone());
        played
    }

    fn expect_throw(&mut self, id: u32, x: u16, amount: u32) -> GroundItemView {
        let pile = self.receive(DropToGround, id, x, amount);
        assert!(pile.held_drop && pile.fresh_drop());
        assert_eq!(self.sounds.started, ["item_flippy", "item_gold+delay"]);
        pile
    }
}

fn at_rest(pile: &GroundItemView) {
    assert!(!pile.held_drop && !pile.fresh_drop(), "{:?}", pile.key);
}

#[test]
fn stale_note_leaves_matching_gold_at_rest() {
    let mut drops = Drops::new();
    let expired = Instant::now() - OWN_GOLD_DROP_WINDOW - Duration::from_millis(1);
    drops.items.note_own_gold_drop_at(25, expired);
    at_rest(&drops.receive(DropToGround, 101, 5001, 25));
    assert!(drops.sounds.started.is_empty());
    assert!(drops.advance_ms(1000).is_empty());
}

#[test]
fn mismatched_amount_preserves_the_pending_throw() {
    let mut drops = Drops::new();
    drops.items.note_own_gold_drop(150);
    at_rest(&drops.receive(DropToGround, 101, 5001, 25));
    assert!(drops.sounds.started.is_empty());
    drops.expect_throw(102, 5002, 150);
}

#[test]
fn competing_reveals_leave_the_note_for_a_new_drop() {
    let mut drops = Drops::new();
    let known = drops.receive(OnGround, 101, 5001, 600);
    at_rest(&known);
    drops.items.note_own_gold_drop(600);
    let repeat = drops.receive(DropToGround, 101, 5001, 600);
    at_rest(&repeat);
    assert_eq!((repeat.key, repeat.arrival), (known.key, known.arrival));
    at_rest(&drops.receive(OnGround, 102, 5002, 600));
    at_rest(&drops.receive(AddToGround, 103, 5003, 600));
    assert!(drops.sounds.started.is_empty());
    // A new DropToGround with the same amount carries no sender to distinguish two players.
    drops.expect_throw(104, 5004, 600);
}

#[test]
fn matching_drop_throws_once_and_lands_once_at_the_gold_frame() {
    let mut drops = Drops::new();
    drops.items.note_own_gold_drop(600);
    let pile = drops.expect_throw(101, 5001, 600);
    let echo = drops.receive(DropToGround, 101, 5001, 600);
    assert_eq!((echo.key, echo.arrival), (pile.key, pile.arrival));
    drops.sounds.fresh_ground_drop(101, &drops.items);
    at_rest(&drops.receive(DropToGround, 102, 5002, 600));
    assert_eq!(drops.sounds.started, ["item_flippy", "item_gold+delay"]);

    // The fixture uses gld dropsfxframe 12. The engine's 25 Hz delay clock puts it at 480 ms.
    assert!(drops.advance_ms(479).is_empty());
    let landing = drops.advance_ms(1);
    assert!(
        matches!(landing.as_slice(), [Played::Started { sound, at: CueAt::Item, .. }] if sound == "item_gold"),
        "{landing:?}"
    );
    drops.receive(DropToGround, 101, 5001, 600);
    assert!(drops.advance_ms(1000).is_empty());
    assert_eq!(
        drops.sounds.started,
        ["item_flippy", "item_gold+delay", "item_gold"]
    );
}

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/item_sounds/gold_drop_tests/_hook_gold_drop_tests.rs"));
