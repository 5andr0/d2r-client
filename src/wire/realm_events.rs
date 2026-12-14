//! Replay the classic realm notices through the session decoder, wire and game log.

use super::Wire;
use super::chat_view::{LineKind, MessageLog};
use super::strings::{ClassicStrings, table};
use crate::presentation::chat_window::ChatWindow;
use crate::realm_link::RealmLink;
use crate::world::ClientWorld;
use d2_gs::d2gs::{WorldEvent, decode_world_typed};
use d2r_ui::assets::GameReader;
use d2r_ui::draw::{DrawList, Tex};
use d2r_ui::frontend::game_chat::{self, GameLine};
use d2r_ui::frontend::tree::Tree;
use d2r_ui::item_tooltip::{Look, Tint, runs};
use d2r_ui::overlay::Overlay;
use d2r_ui::ui::Input;

fn notice(kind: u8, color: u8, param: u32) -> [u8; 40] {
    let mut frame = [0; 40];
    frame[..3].copy_from_slice(&[0x5a, kind, color]);
    frame[3..7].copy_from_slice(&param.to_le_bytes());
    frame
}

fn receive(wire: &mut Wire, world: &mut ClientWorld, frame: &[u8; 40]) {
    let (event, used) = decode_world_typed(frame).unwrap().expect("complete 0x5a");
    assert_eq!(used, frame.len());
    assert!(matches!(event, WorldEvent::GameMessage(kind) if kind == frame[1]));
    wire.before_world(world, &event);
    world.apply(&event);
    assert!(wire.session_step(world, &event, frame, 50).is_none());
    assert_eq!(wire.refused, 0);
    assert!(wire.log.notes.is_empty(), "{:?}", wire.log.notes);
}

#[test]
fn sale_uses_the_full_unsigned_count_and_walk_needs_no_local_sale() {
    let mut world = ClientWorld::new("Wren");
    let mut wire = Wire::new();
    wire.log = MessageLog::with_strings(table(&[
        (0x2afc, "SOJSold", "Sold %d rings"),
        (0x2afd, "DiabloWalksEarth", "The visitor arrives"),
    ]));
    let mut sale = notice(0x11, 3, 256);
    sale[7] = 9; // The secondary parameter isn't part of the count.
    let walk = notice(0x12, 9, 17);
    for (i, (frame, text)) in [
        (walk, "The visitor arrives"),
        (walk, "The visitor arrives"),
        (sale, "Sold 256 rings"),
        (sale, "Sold 256 rings"),
        (notice(0x11, 4, u32::MAX), "Sold 4294967295 rings"),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(decode_world_typed(&frame[..39]).unwrap().is_none());
        receive(&mut wire, &mut world, &frame);
        let view = wire.publish();
        assert_eq!(view.lines.len(), i + 1);
        assert_eq!(view.lines.as_slice(), wire.log.lines());
        let line = &view.lines[i];
        assert_eq!(
            (line.kind, line.color, line.text.as_str()),
            (LineKind::Event, frame[2], text)
        );
        assert_eq!((line.seq, line.at_ms), (i as u64 + 1, 50));
    }
}

fn glyphs(list: &DrawList) -> Vec<([f32; 4], [f32; 4], [f32; 4])> {
    list.quads
        .iter()
        .filter(|q| matches!(q.tex, Tex::Glyphs))
        .map(|q| (q.src, q.dst, q.tint))
        .collect()
}

#[test]
fn installed_realm_notices_survive_trade_and_repeated_history_updates() {
    d2r_assets::gamefiles::require();
    let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
    let strings = ClassicStrings::installed();
    let template = strings.key("SOJSold").expect("installed sale template");
    let walk = strings.key("DiabloWalksEarth").expect("installed walk notice");
    assert_eq!(strings.get(0x2afc), Some(template));
    assert_eq!(strings.get(0x2afd), Some(walk));
    let sale = template.replace("%d", "70001").replace("%u", "70001");
    assert!(sale.contains("70001"), "sale template {template:?}");
    assert!(!walk.trim().is_empty());

    let mut world = ClientWorld::new("Wren");
    let mut wire = Wire::new();
    let sold = notice(0x11, 4, 70001);
    let walks = notice(0x12, 4, 0);
    for frame in [sold, sold, walks, walks] {
        receive(&mut wire, &mut world, &frame);
    }
    let view = wire.publish();
    let texts = [sale.as_str(), sale.as_str(), walk, walk];
    assert_eq!(view.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), texts);

    // Check the actual persistent history via its CPU draw list. The reference bypasses
    // ChatWindow's sequence filter, channel assignment and packet color conversion.
    let look = Look::from_assets(&overlay.assets);
    let log = Tree::load(&overlay.assets, game_chat::LOG_FILE).unwrap();
    let expected = texts.map(|text| GameLine {
        runs: runs(text, look.color(Tint::Unique), &look, &mut Vec::new()),
        channel: None,
    });
    let input = Input::default();
    let reference = overlay.custom(&input, 1920, 1080, |u| game_chat::draw_closed(u, &log, &expected, &[]));
    let glyphs_expected = glyphs(&reference.list);
    assert!(!glyphs_expected.is_empty());

    let (_realm, link) = RealmLink::local_pair();
    let mut window = ChatWindow::with_link(&overlay.assets, link);
    // Trade hides the log at receipt. Closing it must reveal both copies of each
    // packet, even with no fresh lines. Replaying a snapshot must not add copies.
    let hidden = overlay.custom(&input, 1920, 1080, |u| {
        window.draw_closed(u, Some(&view.lines), false, true, false)
    });
    assert!(glyphs(&hidden.list).is_empty());
    for lines in [None, Some(view.lines.as_slice())] {
        let history = overlay.custom(&input, 1920, 1080, |u| window.draw_closed(u, lines, false, false, true));
        assert_eq!(glyphs(&history.list), glyphs_expected);
    }
}

#[test]
fn installed_trade_hidden_history_dispatches_walk_once_per_packet() {
    use crate::item_sounds::ItemSounds;

    d2r_assets::gamefiles::require();
    let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
    let strings = ClassicStrings::installed();
    let sale = strings.key("SOJSold").unwrap().replace("%d", "70001").replace("%u", "70001");
    let walk = strings.key("DiabloWalksEarth").unwrap();
    assert!(sale.contains("70001") && !walk.is_empty());
    let texts = [sale.as_str(), sale.as_str(), walk, walk];
    let input = Input::default();
    let (_realm, link) = RealmLink::local_pair();
    let mut window = ChatWindow::with_link(&overlay.assets, link);
    let mut world = ClientWorld::new("Wren");
    let mut wire = Wire::new();

    // Record the same dispatch as the play loop. No sample is decoded or substituted.
    let mut sounds = ItemSounds::silent("realm notice dispatch");
    let mut dispatch = |wire: &mut Wire| {
        for name in wire.take_sounds() {
            sounds.play_resolved(&name);
        }
        sounds.take_resolved()
    };
    let sold = notice(0x11, 4, 70001);
    let walks = notice(0x12, 4, 0);
    for (i, packet) in [sold, sold, walks, walks].iter().enumerate() {
        receive(&mut wire, &mut world, packet);
        let requests = dispatch(&mut wire);
        if i < 2 {
            assert!(requests.is_empty(), "sale queued {requests:?}");
        } else {
            assert_eq!(requests, ["monster_diablo_taunt_ex"]);
        }
        let view = wire.publish();
        assert_eq!(view.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), &texts[..=i]);
        let hidden = overlay.custom(&input, 1920, 1080, |u| {
            window.draw_closed(u, Some(&view.lines), false, true, false)
        });
        assert!(glyphs(&hidden.list).is_empty());
        assert!(dispatch(&mut wire).is_empty(), "hidden update replayed packet {i}");
    }

    // Reopen with no new messages, then resubmit the same history. Both Walk
    // lines must still be visible, with no second dispatch for either one.
    let look = Look::from_assets(&overlay.assets);
    let log = Tree::load(&overlay.assets, game_chat::LOG_FILE).unwrap();
    let expected = texts.map(|text| GameLine {
        runs: runs(text, look.color(Tint::Unique), &look, &mut Vec::new()),
        channel: None,
    });
    let reference = overlay.custom(&input, 1920, 1080, |u| game_chat::draw_closed(u, &log, &expected, &[]));
    let expected = glyphs(&reference.list);
    assert!(!expected.is_empty());
    let replay = wire.publish();
    for lines in [None, Some(replay.lines.as_slice())] {
        let visible = overlay.custom(&input, 1920, 1080, |u| window.draw_closed(u, lines, false, false, true));
        assert_eq!(glyphs(&visible.list), expected);
        assert!(dispatch(&mut wire).is_empty(), "history replay queued another sound");
    }
}
