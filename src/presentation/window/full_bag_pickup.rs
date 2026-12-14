//! Installed CPU overlay and loopback D2GS. Only the frame bounds, mouse and server inputs
//! are scripted. No graphics device, sound playback or claim about retail timing.

use super::App;
use crate::ground_pick::{self, GroundKey};
use crate::live_items::Place;
use crate::play::{StarterNetwork, approach};
use crate::presentation::world_view::FrameBounds;
use crate::presentation::{Action, Actions, Config, Location, Snapshot, connected_channel};
use crate::wire::commands::WireCommand;
use d2_gs::d2gs::Position;
use d2_gs::item_commands::{ItemCommand, ItemGuid};
use d2_gs::movement::MoveCommand;
use d2_items::items::{
    CompactItemPlacement as At, ITEM_WORLD, ITEM_WORLD_HEADER, ItemAction, ItemCode, encode_compact_item_bits,
};
use d2r_ui::options::store::Store;
use std::sync::{Arc, RwLock};
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

const SIZE: [u32; 2] = [1920, 1080];
const START: Position = Position { x: 180, y: 200 };
const ITEM: u32 = 0x1234;
const CONTROL: u32 = 0x1235;
const GROUND: [u16; 2] = [192, 200];
const OFFER: At = At::Ground { x: GROUND[0], y: GROUND[1] };
const ARRIVAL: Position = Position { x: 191, y: 200 };

fn rune(net: &mut StarterNetwork, id: u32, action: ItemAction, at: At) {
    let body = encode_compact_item_bits(ItemCode(*b"r01 "), 101, at).unwrap();
    let mut packet = vec![ITEM_WORLD, action.raw(), (ITEM_WORLD_HEADER + body.len()) as u8, 0];
    packet.extend(id.to_le_bytes());
    packet.extend(body);
    net.pickup_receive(&packet);
}

fn place_hero(net: &mut StarterNetwork, at: Position) {
    let mut packet = vec![0x15, 0];
    packet.extend(net.world().player_id.unwrap().to_le_bytes());
    packet.extend(at.x.to_le_bytes());
    packet.extend(at.y.to_le_bytes());
    packet.push(0); // Same-level position update.
    net.pickup_receive(&packet);
    assert_eq!(net.world().position, Some(at));
}

fn remove(net: &mut StarterNetwork, id: u32) {
    let mut packet = vec![0x0a, 4];
    packet.extend(id.to_le_bytes());
    net.pickup_receive(&packet);
    assert!(net.world().items.get(id).is_none());
}

fn check_bag(snapshot: &Snapshot, full: bool) {
    assert!(snapshot.bag_belt_cursor_empty && snapshot.cursor_item.is_none());
    let bag = snapshot.inventory.as_deref().unwrap();
    assert_eq!(bag.size, [10, 4]);
    assert_eq!(bag.items.len(), if full { 40 } else { 39 });
    for cell in 0..bag.items.len() as u8 {
        let location = Location::Bag { column: cell % 10, row: cell / 10 };
        let item = bag.items.iter().find(|i| i.location == location).unwrap();
        assert_eq!(item.size, [1, 1]);
        assert_eq!(item.id, if cell == 39 { CONTROL } else { 100 + u32::from(cell) });
    }
}

fn offered(snapshot: &Snapshot, id: u32, full: bool) -> GroundKey {
    check_bag(snapshot, full);
    let [item] = snapshot.ground_items.as_deref().unwrap().as_slice() else { panic!("expected one offer") };
    assert_eq!(item.key.id, id);
    assert_eq!(item.subtile, GROUND);
    assert_eq!(item.code.as_deref(), Some("r01"));
    assert_eq!(item.size, Some([1, 1]));
    assert!(!item.fresh_drop());
    assert_eq!(ground_pick::bag_has_no_room(item, false, snapshot.inventory.as_deref(), false), full);
    item.key
}

fn frame(app: &mut App, actions: &Actions, key: GroundKey) -> Vec<Action> {
    let bounds = FrameBounds {
        items: vec![(key.supplier_key().unwrap(), [940., 420., 40., 40.])],
        ..Default::default()
    };
    App::draw_overlay(
        app.ui.as_mut().unwrap(), &app.config, &app.actions, SIZE, SIZE, Some(bounds),
        #[cfg(feature = "world")]
        None,
        #[cfg(feature = "world")]
        |_, _, _| None,
        true, true, false, None, |_| None, |_, _| None, |_| None, |_| None, |_, _| None, || {},
    );
    std::iter::from_fn(|| actions.try_recv()).collect()
}

fn click(app: &mut App, actions: &Actions, net: &mut StarterNetwork, id: u32, full: bool) -> (GroundKey, Action) {
    let snapshot = net.pickup_snapshot();
    let key = offered(&snapshot, id, full);
    let unit = approach::Unit::Item { id };
    assert_eq!(net.world().position, Some(START));
    assert!(!unit.in_range([START.x, START.y].map(i32::from), GROUND.map(i32::from)));
    assert!(unit.in_range([ARRIVAL.x, ARRIVAL.y].map(i32::from), GROUND.map(i32::from)));
    let ui = app.ui.as_mut().unwrap();
    ui.accept_snapshot(snapshot);
    assert!(!ui.panel.is_open());
    app.dispatch_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(960., 440.),
    });
    // The first overlay frame also publishes the trade receiver's initial facts.
    let initial = frame(app, actions, key);
    assert!(initial.is_empty() || initial == [Action::Wire(WireCommand::TradeUiFacts(Default::default()))], "{initial:?}");
    let left = |state| WindowEvent::MouseInput { device_id: DeviceId::dummy(), state, button: MouseButton::Left };
    app.dispatch_window_event(left(ElementState::Pressed));
    let pressed = frame(app, actions, key);
    assert!(frame(app, actions, key).is_empty(), "holding must not repeat the pickup");
    app.dispatch_window_event(left(ElementState::Released));
    assert!(frame(app, actions, key).is_empty(), "release must not repeat the pickup");
    let [Action::ApproachRun { run }, pickup] = pressed.as_slice() else { panic!("{pressed:?}") };
    assert_eq!(*pickup, Action::PickUpGroundItem { item_id: id, spawn: key.spawn, to_cursor: false });
    let movement = if *run {
        MoveCommand::RunToUnit { unit_type: 4, unit_id: id }
    } else {
        MoveCommand::WalkToUnit { unit_type: 4, unit_id: id }
    };
    net.pickup_step(&pressed, &movement.encode(), false);
    assert_eq!(offered(&net.pickup_snapshot(), id, full), key);
    (key, *pickup)
}

fn arrive(net: &mut StarterNetwork, key: GroundKey, full: bool) {
    place_hero(net, ARRIVAL);
    let request = ItemCommand::PickUpFromGround { item: ItemGuid(key.id), to_cursor: false };
    net.pickup_step(&[], &request.encode(), true);
    net.pickup_step(&[], &[], true);
    // The wire write itself can neither transfer ownership nor replay a refusal.
    assert_eq!(offered(&net.pickup_snapshot(), key.id, full), key);
}

#[test]
#[ignore = "requires installed English UI and item tables, default pickup rules and an isolated loopback peer"]
fn full_bag_click_approaches_once_and_waits_for_the_server() {
    d2r_assets::gamefiles::require();
    assert!(approach::enabled() && ground_pick::ground_full_inv_guard_on());
    assert!(ground_pick::full_bag_retail_on() && ground_pick::full_bag_server_on());
    let mut net = StarterNetwork::pickup_fixture();
    let (_publisher, presenter, actions) = connected_channel();
    let mut app = App::new(presenter.shared, presenter.actions, Config { size: SIZE, ..Default::default() });
    app.create_ui(Arc::new(RwLock::new(Store::memory())), None).unwrap();
    let tables = &app.ui.as_ref().unwrap().tables;
    assert!(!tables.equip_body_locs("cap").is_empty(), "installed equipment rules");
    assert!(tables.equip_body_locs("r01").is_empty(), "no automatic equipment destination");

    // A real positive control fills exactly the final cell, only upon the 0x9C confirmation.
    for cell in 0..39u8 {
        rune(&mut net, 100 + u32::from(cell), ItemAction::PutInContainer, At::Inventory { x: cell % 10, y: cell / 10 });
    }
    rune(&mut net, CONTROL, ItemAction::AddToGround, OFFER);
    let (control, _) = click(&mut app, &actions, &mut net, CONTROL, false);
    arrive(&mut net, control, false);
    remove(&mut net, CONTROL);
    net.pickup_step(&[], &[], true);
    rune(&mut net, CONTROL, ItemAction::PutInContainer, At::Inventory { x: 9, y: 3 });
    net.pickup_step(&[], &[], false);
    assert_eq!(net.world().items.get(CONTROL).unwrap().place, Place::Bag { x: 9, y: 3 });
    check_bag(&net.pickup_snapshot(), true);

    // Removal during approach cancels the queued press. Even the same code, id and
    // coordinates cannot make an old click valid for the replacement spawn.
    place_hero(&mut net, START);
    rune(&mut net, ITEM, ItemAction::AddToGround, OFFER);
    let (old, stale) = click(&mut app, &actions, &mut net, ITEM, true);
    remove(&mut net, ITEM);
    rune(&mut net, ITEM, ItemAction::AddToGround, OFFER);
    let replacement = offered(&net.pickup_snapshot(), ITEM, true);
    assert_ne!(replacement.spawn, old.spawn);
    place_hero(&mut net, ARRIVAL);
    net.pickup_step(&[], &[], false);
    net.pickup_step(&[stale], &[], false);

    // A new physical click on the replacement must still reach the server with a full bag.
    place_hero(&mut net, START);
    let (current, _) = click(&mut app, &actions, &mut net, ITEM, true);
    assert_eq!(current, replacement);
    arrive(&mut net, current, true);
    remove(&mut net, ITEM);
    net.pickup_step(&[], &[], true);
    rune(&mut net, ITEM, ItemAction::DropToGround, OFFER);
    net.pickup_step(&[], &[], false);
    let refused = net.pickup_snapshot();
    check_bag(&refused, true);
    let [drop] = refused.ground_items.as_deref().unwrap().as_slice() else { panic!("missing re-drop") };
    assert_eq!((drop.key.id, drop.subtile), (ITEM, GROUND));
    assert_ne!(drop.key.spawn, current.spawn);
    assert!(drop.fresh_drop());
}

#[cfg(feature = "world")]
#[test]
#[ignore = "requires installed English UI and item tables, default pickup rules and isolated loopback D2GS"]
fn rejected_world_clears_ground_label_and_pick_until_current_bounds_return() {
    use d2r_ui::draw::Tex;

    d2r_assets::gamefiles::require();
    assert!(approach::enabled());
    let mut net = StarterNetwork::pickup_fixture();
    for cell in 0..39u8 {
        rune(&mut net, 100 + u32::from(cell), ItemAction::PutInContainer, At::Inventory { x: cell % 10, y: cell / 10 });
    }
    rune(&mut net, CONTROL, ItemAction::AddToGround, OFFER);
    let snapshot = net.pickup_snapshot();
    let key = offered(&snapshot, CONTROL, false);
    let (_publisher, presenter, actions) = connected_channel();
    let mut app = App::new(presenter.shared, presenter.actions, Config { size: SIZE, ..Default::default() });
    app.create_ui(Arc::new(RwLock::new(Store::memory())), None).unwrap();
    let ui = app.ui.as_mut().unwrap();
    ui.accept_snapshot(snapshot);
    let items = ui.snapshot.ground_items.as_deref().unwrap();
    assert!(items[0].label.as_deref().is_some_and(|s| !s.is_empty()));
    ui.loot.update(items, ui.snapshot.loot_facts.as_deref(), std::time::Instant::now());
    assert!(ui.loot.visible(key));

    // Keep the offer, spawn and UI alive. Only the renderer's optional frame bounds change.
    const OLD: f32 = 760.;
    const NEW: f32 = 1160.;
    let bounds = |x: f32| FrameBounds {
        items: vec![(key.supplier_key().unwrap(), [x - 20., 420., 40., 40.])],
        ..Default::default()
    };
    let mut draw = |stage: &str, world: Option<FrameBounds>, x: f32, down: bool, label: Option<f32>, pickup: bool| {
        let ui = app.ui.as_mut().unwrap();
        ui.cursor_moved([f64::from(x), 440.]);
        ui.left_button(down);
        let out = App::draw_overlay(
            ui, &app.config, &app.actions, SIZE, SIZE, world, None, |_, _, _| None,
            true, true, false, None, |_| None, |_, _| None, |_| None, |_| None, |_, _| None, || {},
        );
        // A single ground label is centered immediately above its item's drawn rectangle.
        for center in [OLD, NEW] {
            let cards = out.list.quads.iter().filter(|q| {
                let [left, top, w, h] = q.dst;
                matches!(&q.tex, Tex::White) && (left + w * 0.5 - center).abs() < 0.5
                    && (top + h - 420.).abs() < 0.5
            }).count();
            assert_eq!(cards, usize::from(label == Some(center)), "{stage} label at {center}");
        }
        let picks: Vec<_> = std::iter::from_fn(|| actions.try_recv())
            .filter(|a| matches!(a, Action::PickUpGroundItem { .. }))
            .collect();
        let expected = Action::PickUpGroundItem { item_id: key.id, spawn: key.spawn, to_cursor: false };
        assert_eq!(picks, if pickup { vec![expected] } else { vec![] }, "{stage} pickup");
    };

    draw("visible", Some(bounds(OLD)), OLD, false, Some(OLD), false);
    draw("rejected press", None, OLD, true, None, false);
    draw("still rejected", None, OLD, false, None, false);
    draw("recovered old position", Some(bounds(NEW)), OLD, true, None, false);
    draw("release", Some(bounds(NEW)), OLD, false, None, false);
    draw("current position", Some(bounds(NEW)), NEW, false, Some(NEW), false);
    draw("fresh press", Some(bounds(NEW)), NEW, true, Some(NEW), true);
    draw("held", Some(bounds(NEW)), NEW, true, Some(NEW), false);
    draw("released", Some(bounds(NEW)), NEW, false, Some(NEW), false);
}

#[cfg(feature = "world")]
#[test]
#[ignore = "requires installed English UI and item tables, isolated empty profile and loopback D2GS"]
fn queued_hidden_pickup_survives_rebind_and_physical_release() {
    use super::loot_keys::Source;
    use d2r_ui::bindings::{COMMANDS, Input};
    use d2r_ui::options::store::gameplay::ids::UNFILTERED_ITEM_LABEL_DISPLAY;

    d2r_assets::gamefiles::require();
    assert!(approach::enabled());
    let mut net = StarterNetwork::pickup_fixture();
    for cell in 0..39u8 {
        rune(&mut net, 100 + u32::from(cell), ItemAction::PutInContainer, At::Inventory { x: cell % 10, y: cell / 10 });
    }
    rune(&mut net, CONTROL, ItemAction::AddToGround, OFFER);
    let snapshot = net.pickup_snapshot();
    let key = offered(&snapshot, CONTROL, false);
    let (_publisher, presenter, actions) = connected_channel();
    let mut app = App::new(presenter.shared, presenter.actions, Config { size: SIZE, ..Default::default() });
    let store = Arc::new(RwLock::new(Store::memory()));
    assert_eq!(store.read().unwrap().get(UNFILTERED_ITEM_LABEL_DISPLAY).as_str(), Some("hold"));
    app.create_ui(store, None).unwrap();
    let bind = |ui: &mut super::UiState, button| {
        let row = COMMANDS.iter().position(|c| c.id == "show_items_unfiltered").unwrap();
        let options = &mut ui.overlay.options;
        options.start_capture(row, 0);
        options.capture_key(Input::Mouse(button));
        options.apply();
        assert_eq!(options.bindings().get(row, 0), Some(Input::Mouse(button)));
        ui.follow_character_keys();
    };
    let ui = app.ui.as_mut().unwrap();
    ui.accept_snapshot(snapshot);
    bind(ui, 5);
    // The CPU overlay skips the world renderer's pre-frame loot update.
    ui.loot.settings.advanced_enabled = true;
    ui.loot.settings.advanced = crate::loot::advanced::Script::parse(br#"{"rules":[{"when":{},"show":false}]}"#).unwrap();
    let facts = std::collections::BTreeMap::from([(key, crate::loot::Facts::default())]);
    ui.loot.update(ui.snapshot.ground_items.as_deref().unwrap(), Some(&facts), std::time::Instant::now());
    assert!(!ui.loot.visible(key));
    app.dispatch_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(960., 440.),
    });
    let initial = frame(&mut app, &actions, key);
    assert!(initial.is_empty() || initial == [Action::Wire(WireCommand::TradeUiFacts(Default::default()))]);

    // Enter after the native window-focus gate. Consume the one-frame Hold pulse first
    // so only the queued click can reveal the hidden item after Mouse5 goes up.
    let mouse = |button, state| WindowEvent::MouseInput { device_id: DeviceId::dummy(), state, button };
    assert!(app.ui.as_mut().unwrap().loot_pointer(Input::Mouse(5), Source::Mouse(5)));
    assert!(frame(&mut app, &actions, key).is_empty());
    app.dispatch_window_event(mouse(MouseButton::Left, ElementState::Pressed));
    let ui = app.ui.as_mut().unwrap();
    assert!(ui.mouse_presses.front().unwrap().loot_unfiltered);
    bind(ui, 4);
    assert!(ui.reveal_at_press());
    app.dispatch_window_event(mouse(MouseButton::Forward, ElementState::Released));
    let ui = app.ui.as_mut().unwrap();
    assert!(!ui.reveal_at_press());
    assert!(!ui.loot_pointer(Input::Mouse(5), Source::Mouse(5)));
    assert!(!ui.loot.visible(key));
    let pressed = frame(&mut app, &actions, key);
    let [Action::ApproachRun { run }, pickup] = pressed.as_slice() else { panic!("{pressed:?}") };
    assert_eq!(*pickup, Action::PickUpGroundItem { item_id: CONTROL, spawn: key.spawn, to_cursor: false });
    let movement = if *run {
        MoveCommand::RunToUnit { unit_type: 4, unit_id: CONTROL }
    } else {
        MoveCommand::WalkToUnit { unit_type: 4, unit_id: CONTROL }
    };
    net.pickup_step(&pressed, &movement.encode(), false);

    // Rebind again with the approach outstanding. Neither release can issue another click.
    let ui = app.ui.as_mut().unwrap();
    assert!(ui.loot_pointer(Input::Mouse(4), Source::Mouse(4)));
    bind(ui, 5);
    app.dispatch_window_event(mouse(MouseButton::Back, ElementState::Released));
    app.dispatch_window_event(mouse(MouseButton::Left, ElementState::Released));
    assert!(!app.ui.as_ref().unwrap().reveal_at_press());
    assert!(frame(&mut app, &actions, key).is_empty());
    assert!(!app.ui.as_ref().unwrap().loot.visible(key));
    arrive(&mut net, key, false);
}
