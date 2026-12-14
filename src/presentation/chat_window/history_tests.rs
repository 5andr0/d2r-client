use super::*;
use crate::realm_link::RealmLink;
use crate::wire::{Facts, Wire, chat_view::MessageLog, strings::table};
use d2r_ui::draw::{DrawList, Rect, Tex};
use d2r_ui::frontend::tree;
use d2r_ui::item_tooltip::Tint;
use d2r_ui::options::store::{MemBackend, Store};
use d2r_ui::ui::Input;

type Color = [f32; 4];

fn rgb(r: u8, g: u8, b: u8) -> Color {
    [r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.]
}

fn line(channel: Option<usize>, runs: &[(&str, Color)]) -> GameLine {
    GameLine { channel, runs: runs.iter().map(|(s, color)| (s.to_string(), *color)).collect() }
}

fn messages(wrapped: &str) -> Vec<MessageLine> {
    let world = crate::world::ClientWorld::new("Wren");
    let mut wire = Wire::new();
    // Fix the punctuation and template switches independently of the installed UI language.
    wire.log = MessageLog::with_strings(table(&[
        (0xF9A, "colorcode", "ÿc"),
        (0xFD0, "SysmsgPlayer1", ": "),
        (0xE46, "chatmsg1", " whispers: "),
        (0xE4A, "strwhisperworked", "To ÿc4%sÿc0: %s"),
    ]));
    let long = format!("|cFF36a9C4{wrapped}|rEnd");
    for (kind, base, name, body) in [
        (1, 3, "Ivy", "ÿc6Ink ÿc7Gold ÿc:Pine ÿc;PlÿcUum ÿc<Leaf |c00FF9933Sun|r Sky"),
        (4, 1, "", long.as_str()),
        (2, 3, "Ash", "ÿc;Café |C00FF9933Sun|R Moss"),
        (6, 3, "ÿc4Ivy", "ÿc1Hot |C00FF9933Sun|R Mist"),
    ] {
        let mut frame = vec![0x26, kind, 0, 2, 0, 0, 0, 0, base, 0];
        frame.extend_from_slice(format!("{name}\0{body}\0").as_bytes());
        wire.on_frame(&frame, &Facts { world: &world, now_ms: 50 });
        assert_eq!(wire.refused, 0, "0x26 type {kind}");
    }
    let view = wire.publish();
    assert_eq!(view.lines.len(), 4);
    assert_eq!(view.lines[3].text, "To Ivy: Hot |C00FF9933Sun|R Mist");
    view.lines.clone()
}

// Exclude the open panel's labels and the expanded log's backdrop.
fn glyphs(list: &DrawList, view: Rect) -> Vec<([f32; 4], [f32; 4], Color)> {
    list.quads
        .iter()
        .filter(|q| matches!(q.tex, Tex::Glyphs) && view.contains([q.dst[0] + q.dst[2] / 2., q.dst[1] + q.dst[3] / 2.]))
        .map(|q| (q.src, q.dst, q.tint))
        .collect()
}

#[test]
fn mixed_chat_and_whispers_draw_wrapped_history_without_control_glyphs() {
    d2r_assets::gamefiles::require();
    let reader = d2r_ui::assets::GameReader::new().expect("installed game files");
    let settings = std::sync::Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
    let mut overlay = crate::presentation::window::configured_overlay(Box::new(reader), settings).unwrap();
    let (mut realm, link) = RealmLink::local_pair();
    let mut window = ChatWindow::with_link(&overlay.assets, link);
    let look = Look::from_assets(&overlay.assets);
    let set = look.color(Tint::Set);
    let plum = rgb(174, 0, 255);
    let sun = rgb(255, 153, 51);
    let ice = rgb(54, 169, 196);
    let wrapped = "WWWW ".repeat(12);
    let lines = messages(&wrapped);
    let expected = [
        line(
            Some(GAME),
            &[
                ("Ivy", look.color(Tint::Unique)),
                (": ", look.color(Tint::Default)),
                ("Ink ", rgb(0, 0, 0)),
                ("Gold ", rgb(208, 194, 125)),
                ("Pine ", rgb(0, 128, 0)),
                ("Plum ", plum),
                ("Leaf ", rgb(0, 200, 0)),
                ("Sun", sun),
                (" Sky", look.color(Tint::Magic)),
            ],
        ),
        line(Some(GAME), &[(&wrapped, ice), ("End", look.color(Tint::Red))]),
        line(None, &[("Ash whispers: ", set), ("Café ", plum), ("Sun", sun), (" Moss", set)]),
        line(None, &[("To Ivy: Hot ", set), ("Sun", sun), (" Mist", set)]),
    ];

    // Feed the real update via draw_closed, then replay the same snapshot in both persistent views.
    let input = Input::default();
    let closed = overlay.custom(&input, 1920, 1080, |u| window.draw_closed(u, Some(&lines), false, false, false));
    let history = window.history.clone();
    assert_eq!(history.len(), expected.len());
    for ((_, actual), plain) in history.iter().zip(&expected) {
        assert_eq!(actual, plain);
    }
    let expanded = overlay.custom(&input, 1920, 1080, |u| window.draw_closed(u, Some(&lines), false, false, true));
    let open = overlay.custom(&input, 1920, 1080, |u| {
        window.draw_closed(u, Some(&lines), true, false, false);
        let mut over = false;
        window.draw_open(u, Some(""), &mut over);
    });
    assert_eq!(window.history, history);

    // Plain runs use the same installed layout and atlas, bypassing both parsers.
    overlay.custom(&input, 1920, 1080, |u| {
        let log = &window.trees.as_ref().unwrap().log;
        let view = tree::rect(u, log.get("GlobalChatListContainer").unwrap(), [0., 0.]);
        game_chat::draw_closed(u, log, &expected, &window.channels);
        let reference = glyphs(&u.list, view);
        for (name, frame) in [("closed", closed), ("expanded", expanded), ("open", open)] {
            let actual = glyphs(&frame.list, view);
            assert_eq!(actual.len(), reference.len(), "{name} history glyph count");
            for (i, (glyph, plain)) in actual.iter().zip(&reference).enumerate() {
                assert_eq!(glyph, plain, "{name} glyph {i} source, position and tint");
            }
            let ys: Vec<_> = actual.iter().filter(|q| q.2 == ice).map(|q| q.1[1]).collect();
            assert_eq!(ys.len(), wrapped.matches('W').count(), "{name} wrapped glyph count");
            assert_ne!(ys.first(), ys.last(), "{name} must span multiple rows");
        }
    });
    check_other_lines(&mut window, &mut realm, &overlay.assets);
}

fn check_other_lines(window: &mut ChatWindow, realm: &mut RealmLink, a: &Assets) {
    let seq = window.seen_seq;
    let start = window.history.len();
    let system = "ÿc1red ÿc6ink |c00123456text|r";
    let lines = [
        MessageLine { seq: seq + 1, kind: LineKind::Event, color: 0, text: system.into(), at_ms: 0 },
        MessageLine { seq: seq + 2, kind: LineKind::Party, color: 0, text: system.into(), at_ms: 0 },
        MessageLine { seq: seq + 3, kind: LineKind::Chat, color: 6, text: "|c00123456é|r |c1234567é |cZZ |c00ÿc".into(), at_ms: 0 },
    ];
    let text = "|c00123456é|r plain";
    realm.send(&ToGame::Chat(vec![
        chat::ChatLine::Talk { who: "Ivy".into(), text: text.into() },
        chat::ChatLine::WhisperFrom { who: "Ash".into(), text: text.into() },
    ]));
    window.update(a, &lines);
    let added = &window.history[start..];
    assert_eq!(added.len(), 5);
    let red = Look::from_assets(a).color(Tint::Red);
    let literal = line(None, &[("red ink |c00123456text|r", red)]);
    assert_eq!(added[0].1, literal);
    assert_eq!(added[1].1, literal);
    // An unsupported packet base still falls back to white, even for a known inline slot.
    let tint = rgb(18, 52, 86);
    assert_eq!(window.reported, [6]);
    assert_eq!(added[2].1, line(Some(GAME), &[("é", tint), (" |c1234567é |cZZ |c00", [1.; 4])]));
    let gray = d2r_ui::style::color(a, "FontColorLightGray");
    for (i, base) in [(3, [1.; 4]), (4, gray)] {
        assert_eq!(added[i].1.channel, None);
        assert_eq!(&added[i].1.runs[1..], &[("é".to_owned(), tint), (" plain".to_owned(), base)]);
    }
}

// BNCS carries the control prefix as one byte. Synthetic 0x26 frames below use UTF-8.
fn mixed_body() -> String {
    d2_bnet::wire::bytes_text(b"\xffc6I\xffcAn\xffcMk\xffc7G\xffcUo\xffculd\xffc0D|C0036A9C4C|RR")
}

fn body_runs(base: Color) -> Vec<(String, Color)> {
    vec![
        ("Ink".into(), rgb(0, 0, 0)),
        ("Gold".into(), rgb(208, 194, 125)),
        ("D".into(), rgb(240, 240, 240)),
        ("C".into(), rgb(54, 169, 196)),
        ("R".into(), base),
    ]
}

#[test]
fn incoming_chat_slots_and_letters_survive_history_and_overhead_routing() {
    use crate::presentation::message_log::{LAYOUT, MessageLogPresenter};

    d2r_assets::gamefiles::require();
    let reader = d2r_ui::assets::GameReader::new().expect("installed game files");
    let settings = std::sync::Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
    let mut overlay = crate::presentation::window::configured_overlay(Box::new(reader), settings).unwrap();
    let (_realm, link) = RealmLink::local_pair();
    let mut window = ChatWindow::with_link(&overlay.assets, link);
    let look = Look::from_assets(&overlay.assets);
    let body = mixed_body();
    let mut unresolved = Vec::new();
    assert_eq!(chat_runs(&body, [1.; 4], &look, &mut unresolved), body_runs([1.; 4]));
    assert_eq!(unresolved, ['A', 'M', 'U', 'u']);

    let world = crate::world::ClientWorld::new("Wren");
    let mut wire = Wire::new();
    wire.log = MessageLog::with_strings(table(&[(0xE46, "chatmsg1", " whispers: "), (0xE4A, "strwhisperworked", "To %s: %s")]));
    for (kind, base, name) in [(1, 6, ""), (4, 7, ""), (2, 7, "Ivy"), (6, 6, "Ivy"), (5, 3, ""), (7, 3, "")] {
        let (unit, id) = match kind {
            5 => (0, 37),
            7 => (1, 38),
            _ => (2, 0),
        };
        let mut frame = vec![0x26, kind, 0, unit, id, 0, 0, 0, base, 0];
        frame.extend_from_slice(format!("{name}\0{body}\0").as_bytes());
        wire.on_frame(&frame, &Facts { world: &world, now_ms: 50 });
        assert_eq!(wire.refused, 0, "0x26 type {kind}");
    }
    let view = wire.publish();
    window.update(&overlay.assets, &view.lines);
    // Packet bases 6 and 7 fall back to white. Inline 6 and 7 remain distinct.
    assert_eq!(window.reported, [6, 7]);
    assert_eq!(window.history.len(), 4);
    for (_, row) in &window.history[..2] {
        assert_eq!(row, &GameLine { channel: Some(GAME), runs: body_runs([1.; 4]) });
    }
    let set = look.color(Tint::Set);
    let mut received = line(None, &[("Ivy whispers: ", set)]);
    received.runs.extend(body_runs(set));
    assert_eq!(window.history[2].1, received);
    assert_eq!(window.history[3].1, line(None, &[("To Ivy: InkGoldD", set), ("C", rgb(54, 169, 196)), ("R", set)]));

    // Type 5 draws above the player. Type 7 contributes neither history nor an overhead.
    assert_eq!(view.overhead.len(), 1);
    assert_eq!((view.overhead[0].unit_type, view.overhead[0].unit_id), (0, 37));
    assert_eq!(view.overhead[0].text, body);
    let log = MessageLogPresenter::load(&overlay.assets);
    overlay.custom(&Input::default(), 1920, 1080, |u| {
        let fields = u.assets.fields(LAYOUT, "MessageText");
        let style = d2r_ui::style::style_of(fields.get("text/style").unwrap());
        log.draw_overheads(u, [(&view.overhead[0], [960., 540.])], [1920., 1080.]);
        let mut plain = DrawList::new();
        for (text, tint) in body_runs(style.color) {
            u.fonts.draw(&mut plain, &text, &style.color(tint), Rect::new(0., 0., u.w, u.h), u.scale);
        }
        let ink = |list: &DrawList| {
            list.quads.iter().filter(|q| matches!(q.tex, Tex::Glyphs)).map(|q| (q.src, q.tint)).collect::<Vec<_>>()
        };
        let expected = ink(&plain);
        assert!(!expected.is_empty());
        assert_eq!(ink(&u.list), expected);
    });
}

#[test]
fn linked_channel_and_whispers_draw_pipe_inline_and_reset_glyphs() {
    use chat::ChatLine::*;

    d2r_assets::gamefiles::require();
    let reader = d2r_ui::assets::GameReader::new().unwrap();
    let settings = std::sync::Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
    let mut overlay = crate::presentation::window::configured_overlay(Box::new(reader), settings).unwrap();
    let (mut realm, link) = RealmLink::local_pair();
    let mut window = ChatWindow::with_link(&overlay.assets, link);
    let joined = ChannelJoined("Lobby".into());
    let mut messages = vec![joined.clone()];
    let white = [1.; 4];
    let gray = d2r_ui::style::color(&overlay.assets, "FontColorLightGray");
    let mut expected = vec![GameLine { channel: None, runs: chat::runs(&overlay.assets, &joined, white) }];
    assert!(expected[0].runs[0].0.contains("Lobby"));
    assert_eq!(expected[0].runs[0].1, rgb(124, 193, 255));
    let ice = rgb(54, 169, 196);
    for (kind, base) in [(0, white), (1, gray), (2, gray)] {
        let make = |text| {
            let who = "Ivy*Ash".to_string();
            match kind {
                0 => Talk { who, text },
                1 => WhisperFrom { who, text },
                _ => WhisperTo { who, text },
            }
        };
        // Use the installed plain prefix, independent of how the coded body is parsed.
        let mut runs = chat::runs(&overlay.assets, &make(String::new()), white);
        assert_eq!(runs.len(), 1);
        assert!(runs[0].0.contains("Ivy"));
        runs.extend([("X".into(), ice), ("Y".into(), rgb(208, 194, 125)), ("Z".into(), base)]);
        expected.push(GameLine { channel: None, runs });
        messages.push(make(d2_bnet::wire::bytes_text(b"|c8036a9C4X\xffc7Y|rZ")));
    }
    realm.send(&ToGame::Chat(messages));
    let input = Input::default();
    let frame = overlay.custom(&input, 1920, 1080, |u| window.draw_closed(u, None, false, false, false));
    assert_eq!(window.history.len(), expected.len());
    for ((_, actual), plain) in window.history.iter().zip(&expected) {
        assert_eq!(actual, plain);
    }
    overlay.custom(&input, 1920, 1080, |u| {
        let log = &window.trees.as_ref().unwrap().log;
        let view = tree::rect(u, log.get("GlobalChatListContainer").unwrap(), [0., 0.]);
        game_chat::draw_closed(u, log, &expected, &window.channels);
        let reference = glyphs(&u.list, view);
        assert_eq!(reference.iter().filter(|q| q.2 == ice).count(), 3);
        assert_eq!(glyphs(&frame.list, view), reference);
    });
}

#[test]
fn linked_realm_bodies_reset_to_each_message_colour() {
    use chat::ChatLine::*;

    d2r_assets::gamefiles::require();
    let reader = d2r_ui::assets::GameReader::new().expect("installed game files");
    let assets = Assets::load(Box::new(reader)).unwrap();
    let (mut realm, link) = RealmLink::local_pair();
    let mut window = ChatWindow::with_link(&assets, link);
    let color = |key| d2r_ui::style::color(&assets, key);
    let gold = color("FontColorGold");
    let gray = color("FontColorLightGray");
    // Only the emote has a trailing delimiter. WhisperTo strips template codes before substitution.
    let cases = [
        (Talk { who: "Ivy".into(), text: mixed_body() }, [1.; 4], 1, 0),
        (Emote { who: "Ivy".into(), text: mixed_body() }, gold, 1, 1),
        (WhisperFrom { who: "Ivy".into(), text: mixed_body() }, gray, 1, 0),
        (WhisperTo { who: "Ivy".into(), text: mixed_body() }, gray, 1, 0),
        (Info(mixed_body()), color("FontColorYellow"), 0, 0),
        (Error(mixed_body()), color("FontColorRed"), 0, 0),
        (Broadcast(mixed_body()), color("FontColorLightBlue"), 0, 0),
    ];
    let message = ToGame::Chat(cases.iter().map(|(line, ..)| line.clone()).collect());
    let decoded = ToGame::decode(&message.encode()).unwrap();
    assert_eq!(decoded, message);
    realm.send(&decoded);
    window.update(&assets, &[]);
    assert_eq!(window.history.len(), cases.len());
    for ((_, row), (kind, base, head, tail)) in window.history.iter().zip(cases) {
        let expected = body_runs(base);
        assert_eq!(row.channel, None);
        assert_eq!(row.runs.len(), head + expected.len() + tail, "{kind:?}");
        assert_eq!(&row.runs[head..head + expected.len()], expected.as_slice(), "{kind:?}");
    }
}
