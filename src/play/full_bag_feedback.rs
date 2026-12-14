//! Scripted TCP feedback after an in-range bag pickup. No device or renderer.
use super::{HERO, OTHER, StarterNetwork};
use crate::ground_pick::{self, GroundItemView};
use crate::hero_speech;
use crate::item_sounds::{self, ItemSounds};
use crate::presentation::Action;
use crate::wire::chat_view::LineKind;
use d2_gs::item_commands::{ItemCommand, ItemGuid};
use d2_items::items::{
    CompactItemPlacement as At, ITEM_WORLD, ITEM_WORLD_HEADER, ItemAction, ItemCode, encode_compact_item_bits,
};
use d2r_ui::item_tooltip::Tint;

const ID: u32 = 0x1234;
const AT: At = At::Ground { x: 181, y: 200 };

fn rune(s: &mut StarterNetwork, id: u32, action: ItemAction, at: At) {
    s.pickup_receive(&rune_packet(*b"r01 ", id, action, at));
}

fn rune_packet(code: [u8; 4], id: u32, action: ItemAction, at: At) -> Vec<u8> {
    let body = encode_compact_item_bits(ItemCode(code), 101, at).unwrap();
    let mut packet = vec![ITEM_WORLD, action.raw(), (ITEM_WORLD_HEADER + body.len()) as u8, 0];
    packet.extend(id.to_le_bytes());
    packet.extend(body);
    packet
}

fn filled_bag() -> StarterNetwork {
    d2r_assets::gamefiles::require();
    assert!(ground_pick::full_bag_retail_on() && ground_pick::full_bag_server_on() && hero_speech::on());
    let mut s = StarterNetwork::pickup_fixture();
    for cell in 0..40u8 {
        rune(&mut s, 100 + u32::from(cell), ItemAction::PutInContainer, At::Inventory { x: cell % 10, y: cell / 10 });
    }
    s
}

fn fixture() -> StarterNetwork {
    let mut s = filled_bag();
    rune(&mut s, ID, ItemAction::AddToGround, AT);
    assert!(!offer(&mut s).fresh_drop());
    s
}

fn offer(s: &mut StarterNetwork) -> GroundItemView {
    let snapshot = s.pickup_snapshot();
    let [item] = snapshot.ground_items.as_deref().unwrap().as_slice() else { panic!("expected one rune") };
    assert_eq!((item.key.id, item.subtile), (ID, [181, 200]));
    assert_eq!(snapshot.inventory.as_deref().unwrap().items.len(), 40);
    assert!(snapshot.bag_belt_cursor_empty && snapshot.cursor_item.is_none());
    assert!(ground_pick::bag_has_no_room(item, false, snapshot.inventory.as_deref(), false));
    item.clone()
}

fn begin_pickup(s: &mut StarterNetwork) -> GroundItemView {
    let old = offer(s);
    let press = Action::PickUpGroundItem { item_id: ID, spawn: old.key.spawn, to_cursor: false };
    let request = ItemCommand::PickUpFromGround { item: ItemGuid(ID), to_cursor: false };
    s.pickup_step(&[press], &request.encode(), true);
    old
}

fn remove(s: &mut StarterNetwork) {
    let mut packet = vec![0x0a, 4];
    packet.extend(ID.to_le_bytes());
    s.pickup_receive(&packet);
    s.pickup_step(&[], &[], true);
    assert!(s.world().items.get(ID).is_none());
}

fn remove_pending(s: &mut StarterNetwork) -> GroundItemView {
    let old = begin_pickup(s);
    remove(s);
    old
}

fn refuse(s: &mut StarterNetwork, old: GroundItemView) -> GroundItemView {
    // A resting refresh has no intrinsic drop clip. Only the refusal should replay it.
    rune(s, ID, ItemAction::OnGround, AT);
    s.pickup_step(&[], &[], false);
    let drop = offer(s);
    assert_ne!(drop.key.spawn, old.key.spawn);
    assert!(drop.arrival > old.arrival && drop.held_drop && drop.fresh_drop());
    drop
}

fn carry(s: &mut StarterNetwork, id: u32) {
    let mut packet = vec![0x2c, 0];
    packet.extend(id.to_le_bytes());
    packet.extend(23u16.to_le_bytes());
    s.pickup_receive(&packet);
}

#[test]
#[ignore = "installed English tables, isolated localhost, default pickup rules"]
fn refusal_replays_resting_refresh_and_exposes_bounds_to_labels() {
    let mut s = fixture();
    let old = remove_pending(&mut s);
    let drop = refuse(&mut s, old.clone());
    assert!(drop.refusal_replay);
    let items = std::slice::from_ref(&drop);
    let labels = |bounds: &[(u64, [f32; 4])], flights: &[(u64, u64)]| {
        ground_pick::labels_for_frame(items, &ground_pick::drawn_items(bounds), flights, |_| Tint::Default)
    };
    let rect = [940., 420., 40., 40.];
    let key = drop.key.supplier_key().unwrap();
    let drawn = [(key, rect)];
    let flight = [(key, drop.arrival)];
    assert!(labels(&[], &[]).is_empty());
    assert!(labels(&[(old.key.supplier_key().unwrap(), rect)], &[]).is_empty());
    assert!(labels(&drawn, &flight).is_empty());
    assert_eq!(labels(&drawn, &[(key, old.arrival)]).len(), 1);
    let current = labels(&drawn, &[]);
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].key, drop.key);

    #[cfg(feature = "world")]
    {
        use crate::loot::{advanced::Script, facts};
        let filter = Script::parse(br#"{"rules":[{"when":{"code":"r01"},"show":false}]}"#).unwrap();
        let input = facts::resolve(&s.world().items, &drop);
        assert_eq!(input.code, "r01");
        let visible = filter.evaluate(&input).show.expect("rule must match the confirmed rune");
        assert!(!visible);
        // Mirror the window ordering. Reveal bypasses filtering after flight suppression.
        for reveal in [false, true, false] {
            let shown = |active: &[(u64, u64)]| {
                labels(&drawn, active).into_iter().filter(|_| reveal || visible).count()
            };
            assert_eq!(shown(&flight), 0);
            assert_eq!(shown(&[]), usize::from(reveal));
        }
    }
}

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/play/_hook_full_bag_feedback_tests.rs"));

#[test]
#[ignore = "installed English audio and tables, isolated localhost, fresh offline mixer, serial execution"]
fn carry_event_starts_offline_voice_and_game_chat_then_cooldown_keeps_redrop() {
    assert_eq!(std::env::var(item_sounds::OFFLINE_ENV).unwrap(), "48000");
    assert!(item_sounds::offline_mixer().is_none(), "requires first mixer open in this process");
    let mut s = fixture();
    let before = s.net.wire.log.lines().len();
    s.net.sounds = ItemSounds::open();
    let old = remove_pending(&mut s);
    let mixer = item_sounds::offline_mixer().expect("offline item output");
    let active = || mixer.lock().unwrap().active();
    assert_eq!(active(), 0);
    carry(&mut s, OTHER);
    assert_eq!(active(), 0);
    assert_eq!(s.net.wire.log.lines().len(), before);

    // Event before reappearance isolates the voice from the subsequent item flip.
    carry(&mut s, HERO);
    assert_eq!(active(), 1);
    let lines = s.net.wire.log.lines();
    assert_eq!(lines.len(), before + 1);
    let line = &lines[before];
    assert_eq!((line.kind, line.color), (LineKind::Chat, 4));
    assert!(matches!(line.text.as_str(), "Rowan says: I can't carry anymore." | "Rowan says: I am overburdened."));
    let first = refuse(&mut s, old);
    assert_eq!(s.net.wire.log.lines().len(), before + 1);

    // Second refusal, opposite order. Arm immediately before dispatch so slow
    // installed reads do not count against the two-second window.
    let old = remove_pending(&mut s);
    assert_eq!(old.key, first.key);
    let second = refuse(&mut s, old);
    assert!(second.arrival > first.arrival);
    let mut available = s.net.full_bag_refusal;
    assert!(available.take_event(true, 23, s.net.now_ms()), "second refusal must accept a late event");
    let voices = active();
    let mut gate = hero_speech::Cooldown::default();
    assert!(gate.try_speak(std::time::Instant::now()));
    *hero_speech::full_bag_cooldown().lock().unwrap() = gate;
    carry(&mut s, HERO);
    assert_eq!(active(), voices);
    assert_eq!(s.net.wire.log.lines().len(), before + 1);
    let mut state = s.net.full_bag_refusal;
    assert!(!state.take_event(true, 23, s.net.now_ms()), "late event must already be consumed");
}

#[test]
#[ignore = "installed English tables, isolated localhost, default pickup rules"]
fn peer_drop_refresh_keeps_pickup_pending_until_removal_and_return() {
    use crate::live_items::Holder;
    use d2_items::items::ItemMode;

    let mut s = filled_bag();
    let owned = |s: &StarterNetwork| {
        let items = &s.world().items;
        let mut cells: Vec<_> = items.items().filter(|i| items.is_local(i))
            .map(|i| (i.id, i.spawn, i.place)).collect();
        cells.sort_unstable_by_key(|i| i.0);
        cells
    };
    let original = owned(&s);
    assert_eq!(original.len(), 40);
    let donor = rune_packet(*b"r02 ", ID, ItemAction::DropToGround, AT);
    s.pickup_receive(&donor);
    let old = begin_pickup(&mut s);
    assert_eq!(old.code.as_deref(), Some("r02"));
    assert_eq!((old.action, old.mode), (ItemAction::DropToGround, Some(ItemMode::OnGround)));
    assert!(!old.held_drop && !old.fresh_drop() && !old.refusal_replay);
    let request = ItemCommand::PickUpFromGround { item: ItemGuid(ID), to_cursor: false };
    let pending = s.net.full_bag_refusal;
    assert_ne!(pending, ground_pick::FullBagRefusal::default());
    let lines = s.net.wire.log.lines().len();

    // Check both the write itself and the identical peer broadcast. Neither
    // transfers the rune, clears the request or manufactures a second arrival.
    for repeated in [false, true] {
        if repeated { s.pickup_receive(&donor); }
        s.pickup_step(&[], &[], true);
        assert_eq!(s.net.inventory.guard().pending(), Some(request));
        assert_eq!(s.net.full_bag_refusal, pending);
        assert_eq!(s.net.wire.log.lines().len(), lines);
        assert_eq!(offer(&mut s), old);
        assert_eq!(s.world().items.get(ID).unwrap().holder, Holder::World);
        assert_eq!(owned(&s), original);
    }

    // Only the type-4 removal retires the old spawn. Only the subsequent
    // resting return can complete the refusal and start the local replay.
    remove(&mut s);
    assert_eq!(s.net.inventory.guard().pending(), Some(request));
    assert_eq!(s.net.full_bag_refusal, pending);
    assert_eq!(owned(&s), original);
    let resting = rune_packet(*b"r02 ", ID, ItemAction::OnGround, AT);
    s.pickup_receive(&resting);
    s.pickup_step(&[], &[], false);
    assert!(s.net.inventory.guard().pending().is_none());
    let refused = s.net.full_bag_refusal;
    assert_ne!(refused, pending);
    assert_ne!(refused, ground_pick::FullBagRefusal::default());
    let replay = offer(&mut s);
    assert_eq!(replay.code, old.code);
    assert_ne!(replay.key.spawn, old.key.spawn);
    assert!(replay.arrival > old.arrival && replay.refusal_replay && replay.fresh_drop());
    assert_eq!(owned(&s), original);

    // A second resting snapshot cannot trigger another replay or another write.
    s.pickup_receive(&resting);
    s.pickup_step(&[], &[], false);
    assert_eq!(offer(&mut s), replay);
    assert_eq!(s.net.full_bag_refusal, refused);
    assert_eq!(owned(&s), original);
}
