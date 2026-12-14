//! Installed CPU frames through the window's action channel and the real Network and Session.
//! The loopback peer checks 0x3C writes. Its scripted 0x23 inputs do not prove realm acceptance.

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/starter_clicks/_hook_starter_clicks.rs"));

use super::*;
use crate::live_items::Place;
use crate::play::StarterNetwork;
use crate::presentation::{Actions, Publisher};
use crate::server_stats::ServerColumns;
use crate::wire::commands::WireCommand;
use crate::world::ClientWorld;
use d2_gs::d2gs::{Position, WorldEvent, decode_world};
use d2_items::items::{BodyLoc, ITEM_OWNED, ITEM_OWNED_HEADER, ItemAction, ItemFlags};
use d2_items::stream::Writer;
use d2r_ui::draw::{DrawList, Rect, Tex};
use d2r_ui::options::store::Store;
use std::sync::RwLock;

const SIZE: [u32; 2] = [1920, 1080];
const ATTACK: u16 = 0;
const THROW: u16 = 2;
const FIRE_BOLT: u16 = 36;
const SINGLE_SKILL: u16 = 107;

fn receive(world: &mut ClientWorld, bytes: &[u8]) {
    let (event, used) = decode_world(bytes).unwrap().unwrap();
    assert_eq!(used, bytes.len());
    world.apply(&event);
}

// Author a normal equipped item using the connected decoder's classic save columns.
fn equip(world: &mut ClientWorld, extra: u16) {
    let ServerColumns::Classic { items, .. } = ServerColumns::from_env() else {
        panic!("starter items require installed 1.14d stat widths");
    };
    let (code, durability) = match extra {
        FIRE_BOLT => (*b"sst ", 20),
        THROW => (*b"jav ", 2),
        _ => unreachable!(),
    };
    let mut bits = Writer::default();
    // Fresh equipment retains F_NEW (0x2000) and has the reload bit set on the initial 0x9D.
    let flags = d2_items::item_codec::F_NEW | ItemFlags::NEW_ITEM | ItemFlags::IDENTIFIED
        | ItemFlags::START_ITEM | ItemFlags::JUST_SAVED;
    bits.bits(u64::from(flags), 32);
    bits.bits(101, 10);
    bits.bits(1, 3); // equipped
    bits.bits(u64::from(BodyLoc::RightArm.raw()), 4);
    bits.bits(u64::from(BodyLoc::RightArm.raw()), 4); // body grid x
    bits.bits(0, 7); // y, page
    bits.bits(u64::from(u32::from_le_bytes(code)), 32);
    bits.bits(0, 3); // socketed children
    bits.bits(1, 7); // item level
    bits.bits(2, 4); // normal quality
    bits.bits(0, 2); // no alternate graphic or auto affix
    let saved = |bits: &mut Writer, id, value: i64| {
        let row = items.get(id).unwrap();
        bits.bits_checked((row.save_add + value).try_into().unwrap(), row.save_bits.into(), &row.name)
            .unwrap();
    };
    saved(&mut bits, 73, durability);
    saved(&mut bits, 72, durability);
    if extra == THROW {
        bits.bits(60, 9); // 1.14d jav maxstack (d2-compat)
    } else {
        let row = items.get(SINGLE_SKILL).unwrap();
        bits.bits(SINGLE_SKILL.into(), 9);
        bits.bits_checked(FIRE_BOLT.into(), row.param_bits.into(), "skill")
            .unwrap();
        saved(&mut bits, SINGLE_SKILL, 1);
    }
    bits.bits(511, 9);
    let body = bits.finish();
    let mut packet = vec![
        ITEM_OWNED,
        ItemAction::Equip.raw(),
        (ITEM_OWNED_HEADER + body.len()) as u8,
        5, // weapons.txt component for sst and jav
    ];
    packet.extend(100u32.to_le_bytes());
    packet.push(0);
    packet.extend(world.player_id.unwrap().to_le_bytes());
    packet.extend(body);
    receive(world, &packet);
    let item = world.items.get(100).unwrap();
    assert!(world.items.is_local(item));
    assert_eq!(item.place, Place::Equipped(BodyLoc::RightArm.raw()));
    assert_eq!(
        item.own_stats().active_total(SINGLE_SKILL, FIRE_BOLT.into()),
        Some(i64::from(extra == FIRE_BOLT))
    );
}

fn publish(app: &mut App, publisher: &Publisher, net: &mut StarterNetwork) {
    let snapshot = net.snapshot();
    let view = snapshot.skills.as_ref().expect("LoadComplete established the empty learned set");
    assert!(view.ranks.is_empty(), "no learned skills on a fresh join");
    assert_eq!(snapshot.hud, net.world().hud);
    assert_eq!(snapshot.weapon_set, Some(WeaponSet::One));
    publisher.publish(snapshot);
    app.ui
        .as_mut()
        .unwrap()
        .accept_snapshot(app.shared.take_latest().unwrap());
}

fn frame(app: &mut App) -> DrawList {
    App::draw_overlay(
        app.ui.as_mut().unwrap(),
        &app.config,
        &app.actions,
        SIZE,
        SIZE,
        None,
        #[cfg(feature = "world")]
        None,
        #[cfg(feature = "world")]
        |_, _, _| None,
        true,
        true,
        false,
        None,
        |_| None,
        |_, _| None,
        |_| None,
        |_| None,
        |_, _| None,
        || {},
    )
    .list
}

// Measure the actual sprite quads. Attack can appear on both hands and in the
// open picker, so keep the two closed HUD rectangles out of the tile search.
fn icon(ui: &UiState, list: &DrawList, side: Side, skill: u16, exclude: &[Rect]) -> Rect {
    let art = ui.tables.skill(skill).unwrap().icon.as_ref().unwrap();
    let name = art.sheet.strip_prefix("data/hd/global/ui/").unwrap_or(&art.sheet);
    let sheet = ui.overlay.assets.sheet(name).unwrap();
    assert!(art.frame < sheet.frames);
    let src = sheet.frame_rect(art.frame).map(|v| v as f32);
    let hits: Vec<_> = list
        .quads
        .iter()
        .filter_map(|quad| {
            let [x, y, w, h] = quad.dst;
            let rect = Rect::new(x, y, w, h);
            let left = rect.center()[0] < SIZE[0] as f32 / 2.;
            (matches!(&quad.tex, Tex::Sheet(s) if Arc::ptr_eq(s, &sheet))
                && quad.src == src
                && left == (side == Side::Left)
                && !exclude.contains(&rect))
            .then_some(rect)
        })
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "{side:?} skill {skill}, found {hits:?}, excluded {exclude:?}"
    );
    hits[0]
}

fn hands(ui: &UiState, list: &DrawList, ids: [u16; 2]) -> [Rect; 2] {
    assert_eq!(ui.snapshot.hud.own_hand_ids(), ids.map(Some));
    [
        icon(ui, list, Side::Left, ids[0], &[]),
        icon(ui, list, Side::Right, ids[1], &[]),
    ]
}

fn queued(actions: &Actions, phase: &str) -> Vec<Action> {
    let all: Vec<_> = std::iter::from_fn(|| actions.try_recv()).collect();
    eprintln!("starter {phase}: {all:?}");
    all
}

fn click(app: &mut App, actions: &Actions, rect: Rect) -> DrawList {
    let ui = app.ui.as_mut().unwrap();
    ui.cursor_moved(rect.center().map(f64::from));
    assert!(queued(actions, "before press").is_empty());
    ui.left_button(true);
    frame(app);
    assert!(queued(actions, "press").is_empty());
    app.ui.as_mut().unwrap().left_button(false);
    frame(app)
}

fn profile(name: &str, class: u8, player: u32, extra: Option<u16>) {
    eprintln!("starter {name} class={class} extra={extra:?}");
    let mut world = ClientWorld::new(name);
    world.apply(&WorldEvent::ActLoaded {
        act: 0,
        area: 1,
        seed: 1,
    });
    world.apply(&WorldEvent::PlayerAssigned {
        id: player,
        class,
        name: name.as_bytes().to_vec(),
        position: Position { x: 180, y: 200 },
    });
    world.apply(&WorldEvent::Attribute { id: 12, raw: 1 });
    if let Some(skill) = extra {
        equip(&mut world, skill);
    }
    let mut states = vec![0xaa, 0];
    states.extend(player.to_le_bytes());
    states.extend([8, 0xff]); // complete empty local state list
    receive(&mut world, &states);
    let initial = [ATTACK, extra.unwrap_or(ATTACK)];
    let mut net = StarterNetwork::load(world, initial[1]);
    assert!(net.world().skills.new_character());
    assert!(net.world().hud.skill_owner.is_some());
    assert_eq!(net.world().hud.own_hand_ids(), [None, None]);
    // An echoed 0x23 must not be what makes a starter tile selectable.
    let before = net.snapshot().skills.unwrap();
    assert!(before.ranks.is_empty());
    let expected: Vec<_> = std::iter::once(ATTACK).chain(extra).collect();
    assert_eq!(before.selectable.iter().map(|s| s.id).collect::<Vec<_>>(), expected);

    // Buttons need a confirmed icon. Supply the initial pair through server events.
    net.hand(player, Side::Left, initial[0]);
    net.hand(player, Side::Right, initial[1]);
    let (publisher, presenter, actions) = crate::presentation::channel();
    let mut app = App::new(presenter.shared, presenter.actions, Config::default());
    app.create_ui(Arc::new(RwLock::new(Store::memory())), None).unwrap();
    publish(&mut app, &publisher, &mut net);
    let mut closed = frame(&mut app);
    // follow_trade publishes receiver facts once per new UI. Picker clicks change none of them.
    assert_eq!(
        queued(&actions, "initial frame"),
        [Action::Wire(WireCommand::TradeUiFacts(Default::default()))],
        "{name} initial frame"
    );
    let ui = app.ui.as_ref().unwrap();
    let view = ui.snapshot.skills.as_ref().unwrap();
    assert_eq!(
        view.selectable.iter().map(|s| (s.id, s.source)).collect::<Vec<_>>(),
        expected.iter().map(|&id| (id, None)).collect::<Vec<_>>()
    );
    if extra == Some(FIRE_BOLT) {
        assert!(view.effective_ranks.contains(&(FIRE_BOLT, 1)));
    }
    let mut ids = initial;
    let mut last_click = None;
    for (index, side) in [Side::Left, Side::Right].into_iter().enumerate() {
        let ui = app.ui.as_ref().unwrap();
        let allowed: Vec<_> = expected
            .iter()
            .copied()
            .filter(|&id| {
                let rule = ui.tables.skill_rule(id).unwrap();
                !rule.passive && (side == Side::Right || rule.left)
            })
            .collect();
        let choices = model::skill_choices(&ui.snapshot, &ui.tables, side, &ui.skill_keys);
        assert_eq!(choices.iter().map(|c| c.id).collect::<Vec<_>>(), allowed);
        assert!(allowed.contains(&initial[index]));
        // On a one-choice hand, reselecting Attack must still emit exactly one request.
        // For each change, first have the peer retain the old selection. Only a fresh
        // click gets the requested hand, followed by another click to restore the original.
        for (skill, reply) in allowed
            .into_iter()
            .filter(|&id| id != initial[index])
            .flat_map(|id| [(id, initial[index]), (id, id)])
            .chain([(initial[index], initial[index])])
        {
            let buttons = hands(app.ui.as_ref().unwrap(), &closed, ids);
            eprintln!("starter {name} {side:?} skill={skill} button={:?}", buttons[index]);
            let open = click(&mut app, &actions, buttons[index]);
            assert!(queued(&actions, "HUD release").is_empty());
            let ui = app.ui.as_ref().unwrap();
            assert_eq!(ui.picker.open, Some(side));
            let tile = icon(ui, &open, side, skill, &buttons);
            eprintln!("starter {name} {side:?} skill={skill} tile={tile:?}");
            click(&mut app, &actions, tile);
            let requests = queued(&actions, "tile release");
            let [
                Action::SelectSkill {
                    side: selected,
                    skill: id,
                    source: None,
                    weapon_set: WeaponSet::One,
                    owner,
                },
            ] = requests.as_slice()
            else {
                panic!("expected exactly one own skill request on the active set, got {requests:?}");
            };
            assert_eq!((*selected, *id, *owner), (side, skill, net.world().hud.skill_owner));
            net.select(requests[0]);
            last_click = Some(requests[0]);
            let ui = app.ui.as_ref().unwrap();
            assert_eq!(ui.picker.open, None);
            assert_eq!(ui.snapshot.hud, net.world().hud);
            // A release frame can still contain the old panel's quads. Check a full
            // closed frame with no new snapshot before supplying the server response.
            let waiting = frame(&mut app);
            assert!(queued(&actions, "waiting for confirmation").is_empty());
            assert_eq!(hands(app.ui.as_ref().unwrap(), &waiting, ids), buttons);
            net.hand(player + 100, side, skill);
            assert_eq!(net.world().hud, app.ui.as_ref().unwrap().snapshot.hud);
            net.hand(player, side, reply);
            ids[index] = reply;
            publish(&mut app, &publisher, &mut net);
            closed = frame(&mut app);
            assert!(queued(&actions, "server selection").is_empty());
            let ui = app.ui.as_ref().unwrap();
            assert_eq!(ui.picker.open, None);
            hands(ui, &closed, ids);
        }
    }
    assert_eq!(ids, initial);
    net.finish_after_switch(last_click.unwrap());
}

#[test]
#[ignore = "requires installed English UI, skill and item tables and classic 1.14d item stat widths"]
fn new_character_clicks_own_starter_tiles() {
    d2r_assets::gamefiles::require();
    assert!(crate::play::new_char_fix_on());
    let bare = ["Aspen", "Beech", "Cherry", "Hazel", "Linden", "Maple", "Poplar"]
        .into_iter()
        .enumerate()
        .map(|(class, name)| (name, class as u8, None));
    let equipped = [("Willow", 1, Some(FIRE_BOLT)), ("Rowan", 0, Some(THROW))];
    // Each run owns a new world, channel, UI and settings. Report every failing
    // profile in this installed batch even if an earlier click failed.
    let mut failures = Vec::new();
    for (i, (name, class, extra)) in bare.chain(equipped).enumerate() {
        if std::panic::catch_unwind(|| profile(name, class, 10 + i as u32, extra)).is_err() {
            failures.push((name, class, extra));
        }
    }
    assert!(
        failures.is_empty(),
        "failed starter profiles (name, class, extra): {failures:?}"
    );
}
