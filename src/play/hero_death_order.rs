//! The local hero's death frame through the connected event
//! handler. d2-server applies the gold penalty in `player_death` right after the Death mode change, and the gold pile
//! (`0x9C` action 2, a treasure link made after the player link) can reach the client before or after the Death
//! `0x0D`. The network loop publishes one snapshot after every buffered frame is applied, so the check is per batch:
//! the snapshot that first shows the dropped gold also shows the hero Dying (the window draws the death banner on
//! Dying, `presentation::window::world_drop_tests::hovered_player_label_and_death_banner`), and the class
//! death voice started exactly once in that batch and still plays in the mixer (the gold drop's own cues do not
//! steal it). The later corpse link and Dead mode add no second voice. Whether the voice sounds like retail stays a
//! human check.

use super::{HERO, Position, StarterNetwork, WorldEvent, movement};
use crate::item_sounds::whirlwind_fixture::{memory_audio, voices_of};
use d2_items::items::{CompactItemPlacement, ITEM_WORLD, ITEM_WORLD_HEADER, ItemAction, ItemCode, encode_compact_item_bits};
use d2r_audio::mix::Shared;

/// Rowan, the pickup fixture's hero, is a Sorceress: the requested rows of her death voice.
const VOICE: &str = "sorceress_death";

/// A 0x9C action 2 (DropToGround) gold pile of 1 gold at `(x, y)`, the pickup test's 12-bit amount layout.
fn gold_drop(pile: u32, x: u16, y: u16) -> Vec<u8> {
    let mut body = encode_compact_item_bits(ItemCode(*b"gld "), 101, CompactItemPlacement::Ground { x, y }).unwrap();
    assert_eq!(body.len(), 14);
    body.resize(16, 0);
    body[110 / 8] |= 1 << (110 % 8);
    let mut packet = vec![ITEM_WORLD, ItemAction::DropToGround.raw(), (ITEM_WORLD_HEADER + body.len()) as u8, 0];
    packet.extend(pile.to_le_bytes());
    packet.extend(body);
    packet
}

/// 0x0D player stop with a mode message (8 Death, 9 Dead, 7 Neutral) at the hero's point.
fn player_mode(code: u8) -> Vec<u8> {
    let mut packet = vec![0x0d, 0];
    packet.extend(HERO.to_le_bytes());
    packet.push(code);
    packet.extend(180u16.to_le_bytes());
    packet.extend(200u16.to_le_bytes());
    packet.extend([0, 0]);
    packet
}

/// 0x8E corpse link (assign 1) of the hero's new body.
fn corpse_link(corpse: u32) -> Vec<u8> {
    let mut packet = vec![0x8e, 1];
    packet.extend(HERO.to_le_bytes());
    packet.extend(corpse.to_le_bytes());
    packet
}

/// One buffered batch, then the published facts: (gold pile visible, life, death voices started in the batch and
/// still playing).
fn batch(s: &mut StarterNetwork, mixer: &Shared, packets: &[Vec<u8>], pile: u32) -> (bool, movement::LifeState, usize) {
    let before = voices_of(&s.net.sounds, VOICE);
    for packet in packets {
        s.receive(packet);
    }
    let snapshot = s.pickup_snapshot();
    let gold = snapshot.ground_items.as_deref().is_some_and(|items| items.iter().any(|g| g.key.id == pile));
    let life = snapshot.movement.expect("the connected movement view").life;
    let m = mixer.lock().unwrap();
    let started = voices_of(&s.net.sounds, VOICE).into_iter().filter(|v| !before.contains(v) && m.playing(*v)).count();
    (gold, life, started)
}

fn alive(s: &mut StarterNetwork, now: u64) {
    s.net.on_event(&WorldEvent::Vitals { life: 50, mana: 20, stamina: 100, position: Position { x: 180, y: 200 } }).unwrap();
    s.receive(&player_mode(7));
    assert_eq!(s.net.movement.life, movement::LifeState::Alive, "revived at {now}");
}

#[test]
#[ignore = "installed game files, default starter hand selection and isolated localhost"]
fn hero_death_frame_shows_gold_only_with_the_dying_hero_and_one_voice() {
    d2r_assets::gamefiles::require();
    let mut s = StarterNetwork::pickup_fixture();
    let (sounds, mixer) = memory_audio();
    s.net.sounds = sounds;
    alive(&mut s, 0);
    let goldlost = vec![0x1d, 0xaf, 1];
    // The two wire orders of one death frame: d2-server's room walk (the gold pile's treasure link is newer than the
    // dying player's link, so it is sent first), and the Death mode first.
    let orders: [(&str, u32, u32, Vec<Vec<u8>>); 2] = [
        ("gold first", 0x700, 0x7e0, vec![gold_drop(0x700, 182, 203), player_mode(8), goldlost.clone()]),
        ("death first", 0x701, 0x7e1, vec![player_mode(8), goldlost.clone(), gold_drop(0x701, 182, 203)]),
    ];
    for (name, pile, corpse, frame) in orders {
        let (gold, life, death_voices) = batch(&mut s, &mixer, &frame, pile);
        assert!(gold, "{name}: the dropped gold is on the ground");
        assert_eq!(life, movement::LifeState::Dying, "{name}: the snapshot that shows the gold shows the hero Dying (banner)");
        assert_eq!(death_voices, 1, "{name}: one death voice starts in the death frame and still plays");
        // Verify audible 48 kHz stereo PCM for the death voice while still Dying.
        let mut peak = 0.0_f32;
        for _ in 0..5 {
            let pcm = mixer.lock().unwrap().pull(1920).unwrap();
            assert!(pcm.iter().all(|v| v.is_finite()));
            peak = pcm.iter().fold(peak, |m, &x| m.max(x.abs()));
        }
        assert!(peak > 1e-4, "{name}: death voice rendered silent PCM ({peak})");
        // The death animation's end: the corpse link and Dead mode. Still dead, no second voice.
        let (gold, life, death_voices) = batch(&mut s, &mixer, &[corpse_link(corpse), player_mode(9)], pile);
        assert!(gold, "{name}: the gold stays");
        assert_eq!(life, movement::LifeState::Dead, "{name}: Dead after the corpse link");
        assert_eq!(death_voices, 0, "{name}: no second voice for the corpse link or Dead mode");
        assert!(s.net.movement.corpses.get(&corpse) == Some(&HERO));
        // Drain the finished death voice before the next independent wire-order scenario
        // so sounds.txt Defer Inst does not suppress the next death scenario.
        for _ in 0..100 {
            let mut m = mixer.lock().unwrap();
            let _ = m.pull(1920).unwrap();
            if m.active() == 0 {
                break;
            }
        }
        assert_eq!(mixer.lock().unwrap().active(), 0, "{name}: death voice drained before next scenario");
        alive(&mut s, u64::from(pile));
    }
}

#[test]
#[ignore = "installed game files, saturated UI and 3D monster voice caps"]
fn hero_death_voice_beats_saturated_ui_and_monster_voice_caps() {
    d2r_assets::gamefiles::require();
    let mut s = StarterNetwork::pickup_fixture();
    let (sounds, mixer) = memory_audio();
    mixer.lock().unwrap().steal = true;
    s.net.sounds = sounds;
    alive(&mut s, 0);
    // Saturate the 4-slot 2D UI cap with distinct priority-255 cursor cues and the 3D cap with monster swings.
    for ui in ["cursor_button_click", "cursor_pass", "cursor_select", "cursor_identify_item"] {
        s.net.sounds.play_resolved(ui);
    }
    assert_eq!(mixer.lock().unwrap().active(), 4, "all 4 2D UI slots filled");
    for i in 0..40u32 {
        s.net.sounds.play_at("weapon_1hs_large_1", [180.0 + (i % 8) as f32, 200.0], [180.0, 200.0]);
    }
    let goldlost = vec![0x1d, 0xaf, 1];
    let (gold, life, death_voices) = batch(
        &mut s,
        &mixer,
        &[gold_drop(0x702, 182, 203), player_mode(8), goldlost],
        0x702,
    );
    assert!(gold, "death gold is visible");
    assert_eq!(life, movement::LifeState::Dying, "hero is Dying on the gold frame");
    assert_eq!(death_voices, 1, "local hero death voice must beat saturated 2D UI and 3D monster caps");
    let pcm = mixer.lock().unwrap().pull(4800).unwrap();
    assert!(pcm.iter().any(|v| v.abs() > 1e-4), "death frame produced non-zero PCM");
}
