//! Installed CPU frames. Author the item events locally and pass them through
//! LiveItems and the request guard in the same order as the game loop.
use super::super::{App, Config, combined_panel_preview};
use super::*;
use crate::inventory_actions::{Ended, InventoryActions, StashClick, Step};
use crate::live_items::{LiveItems, tests::{F, bits, code, stored}};
use crate::presentation::{Actions, Publisher};
use crate::wire::commands::WireCommand;
use d2_gs::d2gs::WorldEvent;
use d2_gs::item_commands::{BodyLoc, Cursor, GridCell, ItemCommand, ItemGuid, StoragePage};
use d2_items::items::{BodyLoc as WireLoc, InvPage, ItemAction, ItemLocation, ItemMode, ItemOwner, ItemPacket, ITEM_OWNED, ITEM_WORLD};
use d2r_assets::item_catalog::ItemCatalog;
use d2r_ui::options::store::Store;
use d2r_ui::stash_panel::SERVER_GRID_EXPANSION;
use std::sync::{Arc, RwLock};
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
use winit::keyboard::ModifiersState;

mod unequal;

const SIZE: [u32; 2] = [1920, 1080];
const PLAYER: u32 = 1;
const OPEN: u32 = 7;
const WORN: u32 = 20;
const NEW: u32 = 21;
const POTION: u32 = 22;
const HAND: Location = Location::Equipment(body_loc::LEFT_ARM);
const SPACE: StashPlace = StashPlace::Stash { column: 2, row: 4 };
const SOURCE: StashPlace = StashPlace::Stash { column: 0, row: 0 };

fn packet(id: u32, base: &[u8; 4], action: ItemAction, mode: ItemMode, at: ItemLocation) -> ItemPacket {
    let owned = action != ItemAction::PutInContainer;
    ItemPacket {
        opcode: if owned { ITEM_OWNED } else { ITEM_WORLD },
        action, item_id: id, length: 0, component: 0,
        owner: owned.then_some(ItemOwner { unit_type: 0, unit_id: PLAYER }),
        item: bits(F, mode, at, code(base)),
    }
}

fn equipped(id: u32) -> ItemPacket {
    packet(id, b"buc ", ItemAction::Equip, ItemMode::Equip,
        ItemLocation::Stored { body_loc: WireLoc::LeftArm, x: 0, y: 0, page: None })
}

fn put(id: u32, base: &[u8; 4], x: u8, y: u8, page: InvPage) -> ItemPacket {
    packet(id, base, ItemAction::PutInContainer, ItemMode::Stored, stored(x, y, Some(page)))
}

fn stash_move(item_id: u32, from: StashPlace, to: StashPlace) -> Action {
    Action::MoveStashItem { opened: OPEN, request: StashMove { item_id, from, to } }
}

struct Game {
    items: LiveItems,
    guard: InventoryActions,
    app: App,
    publisher: Publisher,
    actions: Actions,
}

impl Game {
    fn new() -> Self {
        Self::with_pair(equipped(WORN), put(NEW, b"buc ", 0, 0, InvPage::Stash))
    }

    fn with_pair(worn: ItemPacket, incoming: ItemPacket) -> Self {
        let files = d2r_assets::gamefiles::require();
        let catalog = ItemCatalog::load(&crate::classic_tables::ClassicFiles::new(files), "enUS");
        let mut items = LiveItems::new(Some(Arc::new(catalog)));
        items.set_player(PLAYER);
        items.set_bag_size([10, 4]);
        let mut guard = InventoryActions::new();
        guard.set_player(PLAYER);
        guard.set_in_town(true);
        guard.set_open_page(Some(StoragePage::Stash));
        guard.set_stash_generation(Some(OPEN));
        let (publisher, presenter, actions) = crate::presentation::connected_channel();
        let mut app = App::new(presenter.shared, presenter.actions, Config { size: SIZE, ..Default::default() });
        app.create_ui(Arc::new(RwLock::new(Store::memory())), None).unwrap();
        let mut g = Self { items, guard, app, publisher, actions };
        let _ = g.receive(worn);
        let _ = g.receive(incoming);
        let mut id = 100;
        // Fill with 2x2 caps. One potion leaves three free cells before
        // the only 2x2 stash opening. A 1x1 fallback would choose the wrong cell.
        for (page, [w, h]) in [(InvPage::Inventory, [10, 4]), (InvPage::Stash, SERVER_GRID_EXPANSION)] {
            for x in (0..w).step_by(2) {
                for y in (0..h).step_by(2) {
                    if page == InvPage::Stash && matches!((x, y), (0, 0) | (2, 4)) {
                        continue;
                    }
                    if page == InvPage::Stash && (x, y) == (0, 2) {
                        let _ = g.receive(put(POTION, b"hp1 ", x, y, page));
                        continue;
                    }
                    let _ = g.receive(put(id, b"cap ", x, y, page));
                    id += 1;
                }
            }
        }
        g
    }

    fn receive(&mut self, packet: ItemPacket) -> Step {
        self.items.apply(&packet);
        self.guard.on_world_event(&WorldEvent::Item(packet), &self.items, 1)
    }

    fn snapshot(&mut self) -> Snapshot {
        let inventory = self.items.view();
        let mut stash = crate::stash_view::build(&mut self.items, &Default::default(), SERVER_GRID_EXPANSION);
        stash.opened = OPEN;
        assert!(!stash.incomplete_footprints);
        let offers = stash.items.iter().map(|i| StashClick::displayed(PLAYER, OPEN, self.items.get(i.id).unwrap(), i.location).unwrap()).collect();
        let births = inventory.items.iter().filter_map(|i| BagBirth::read(PLAYER, self.items.get(i.id)?)).collect();
        let cursor = self.guard.cursor();
        Snapshot {
            hand_arrivals: inventory.hand_arrivals(&self.items),
            equip_arrivals: inventory.equip_arrivals(&self.items),
            stash_unequip_refusal: self.guard.stash_unequip_refusal(),
            inventory: Some(inventory), stash: Some(stash.into()), stash_clicks: Some(offers),
            bag_move_births: Some(births), bag_belt_cursor_empty: cursor == Cursor::Empty,
            cursor_item: self.items.confirmed_cursor_view(cursor),
            bag_drop_birth: CursorBirth::capture(PLAYER, cursor, &self.items),
            expansion: Some(true), ..Default::default()
        }
    }

    fn accept(&mut self, snapshot: Snapshot) {
        self.publisher.publish(snapshot);
        self.app.ui.as_mut().unwrap().accept_snapshot(self.app.shared.take_latest().unwrap());
    }

    fn draw(&mut self) -> Vec<Action> {
        combined_panel_preview::frame(&mut self.app);
        // Cursor and stash changes also publish trade receiver facts.
        std::iter::from_fn(|| self.actions.try_recv())
            .filter(|a| !matches!(a, Action::Wire(WireCommand::TradeUiFacts(_)))).collect()
    }

    fn hover(&mut self, before: &Snapshot, equip: bool) {
        self.accept(before.clone());
        assert_eq!(self.draw(), []);
        let layout = self.app.ui.as_ref().unwrap().stash_layout.as_ref().unwrap();
        let [x, y] = layout.transform(SIZE.map(|n| n as f32)).rect(layout.grid.footprint(0, 0, [2, 2])).center();
        self.app.dispatch_window_event(WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(), position: PhysicalPosition::new(f64::from(x), f64::from(y)),
        });
        assert_eq!(self.draw(), []);
        let ui = self.app.ui.as_ref().unwrap();
        assert_eq!(ui.stash.hovered_item(), Some(NEW));
        let card = ui.quick.drawn.first().expect("stash item card");
        assert_eq!(card.hints.contains(&ui.overlay.assets.strings[EQUIP]), equip, "{card:?}");
    }

    fn left(&mut self, state: ElementState) {
        self.app.dispatch_window_event(WindowEvent::MouseInput { device_id: DeviceId::dummy(), state, button: MouseButton::Left });
    }

    fn shift_click(&mut self, expected: &[Action]) -> Vec<Action> {
        self.app.dispatch_window_event(WindowEvent::ModifiersChanged(ModifiersState::SHIFT.into()));
        self.left(ElementState::Pressed);
        let sent = self.draw();
        assert_eq!(sent, expected, "Shift press");
        assert_eq!(self.draw(), [], "held button");
        self.app.dispatch_window_event(WindowEvent::ModifiersChanged(ModifiersState::empty().into()));
        self.left(ElementState::Released);
        assert_eq!(self.draw(), [], "release must not pick up the stash item");
        assert_eq!(self.draw(), [], "idle");
        sent
    }

    fn dispatch(&mut self, action: Action) -> ItemCommand {
        assert!(action.matches_stash(Some(OPEN), Some(true)));
        let Action::MoveStashItem { request, .. } = action else { panic!("{action:?}") };
        // These tests isolate movement. The equip requirements gate is permissive.
        self.guard.on_stash_move(request, &self.items, SERVER_GRID_EXPANSION, 1, &|_| Ok(())).unwrap().send.unwrap()
    }
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_shift_stash_equip_full_bag_confirms_both_shields_once() {
    let mut g = Game::new();
    let before = g.snapshot();
    assert_eq!(bag_cell_for(before.inventory.as_deref().unwrap(), [1, 1], &[], None), None);
    g.hover(&before, true);
    let first = stash_move(WORN, StashPlace::Inventory(HAND), SPACE);
    let press = g.shift_click(&[first]);
    g.shift_click(&[]); // still waiting for the first confirmation
    assert_eq!(g.dispatch(press[0]), ItemCommand::UnequipToCursor { loc: BodyLoc::LeftArm });
    let lift = g.receive(packet(WORN, b"buc ", ItemAction::Unequip, ItemMode::OnCursor, stored(0, 0, None)));
    assert_eq!(lift.send, Some(ItemCommand::PlaceCursorItem {
        item: ItemGuid(WORN), cell: GridCell { x: 2, y: 4 }, page: StoragePage::Stash,
    }));
    let lifted = g.snapshot();
    assert_eq!(lifted.cursor_item.as_ref().unwrap().id, WORN);
    assert!(!lifted.inventory.as_ref().unwrap().items.iter().any(|i| i.location == HAND));
    g.accept(lifted);
    assert_eq!(g.draw(), [], "hand empty, cursor occupied");
    let placed = g.receive(put(WORN, b"buc ", 2, 4, InvPage::Stash));
    assert_eq!(placed.report.unwrap().ended, Ended::Done);
    let stored_old = g.snapshot();
    assert!(stored_old.bag_belt_cursor_empty);
    g.accept(stored_old.clone());
    let second = stash_move(NEW, SOURCE, StashPlace::Inventory(HAND));
    let actions = g.draw();
    assert_eq!(actions, [second]);
    g.accept(stored_old);
    assert_eq!(g.draw(), [], "duplicate confirmation");
    assert_eq!(g.dispatch(actions[0]), ItemCommand::PickUpStoredItem { item: ItemGuid(NEW) });
    let pick = g.receive(packet(NEW, b"buc ", ItemAction::RemoveFromContainer, ItemMode::OnCursor, stored(0, 0, Some(InvPage::Stash))));
    assert_eq!(pick.send, Some(ItemCommand::EquipCursorItem { item: ItemGuid(NEW), loc: BodyLoc::LeftArm }));
    let held = g.snapshot();
    assert_eq!(held.cursor_item.as_ref().unwrap().id, NEW);
    g.accept(held);
    assert_eq!(g.draw(), []);
    assert_eq!(g.receive(equipped(NEW)).report.unwrap().ended, Ended::Done);
    let done = g.snapshot();
    assert!(done.bag_belt_cursor_empty && !g.guard.busy());
    assert!(done.inventory.as_ref().unwrap().items.iter().any(|i| i.id == NEW && i.location == HAND));
    assert!(done.stash.as_ref().unwrap().items.iter().any(|i| i.id == WORN && i.location == (Location::Bag { column: 2, row: 4 })));
    g.accept(done);
    assert_eq!(g.draw(), []);
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_shift_stash_equip_packed_refusal_consumes_only_the_shortcut() {
    let mut g = Game::new();
    let _ = g.receive(put(80, b"cap ", 2, 4, InvPage::Stash));
    let packed = g.snapshot();
    g.hover(&packed, false);
    g.shift_click(&[]);
    let ui = g.app.ui.as_ref().unwrap();
    assert!(ui.quick.follow.is_none() && ui.stash_press.is_none() && !ui.stash.has_selection());

    // Both edges and Shift release may precede the draw. Use the press modifier.
    g.app.dispatch_window_event(WindowEvent::ModifiersChanged(ModifiersState::SHIFT.into()));
    g.left(ElementState::Pressed);
    g.app.dispatch_window_event(WindowEvent::ModifiersChanged(ModifiersState::empty().into()));
    g.left(ElementState::Released);
    assert_eq!(g.draw(), []);
    assert_eq!(g.draw(), []);

    // Same pixel, same real pickup offer, no Shift.
    let offer = *packed.stash_clicks.as_deref().unwrap().iter().find(|c| c.id == NEW).unwrap();
    g.left(ElementState::Pressed);
    assert_eq!(g.draw(), []);
    g.left(ElementState::Released);
    assert_eq!(g.draw(), [Action::PickStashItem(offer)]);
    assert_eq!(g.draw(), []);
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_shift_stash_equip_cancels_stale_receipts_even_between_draws() {
    let mut g = Game::new();
    let before = g.snapshot();
    let _ = g.receive(packet(WORN, b"buc ", ItemAction::Unequip, ItemMode::OnCursor, stored(0, 0, None)));
    let lifted = g.snapshot();
    let _ = g.receive(put(WORN, b"buc ", 2, 4, InvPage::Stash));
    let placed = g.snapshot();
    let _ = g.receive(packet(100, b"cap ", ItemAction::RemoveFromContainer, ItemMode::OnCursor, stored(0, 0, Some(InvPage::Inventory))));
    let unrelated = g.snapshot();
    assert_eq!(unrelated.cursor_item.as_ref().unwrap().id, 100);

    let closed = Snapshot { stash: None, stash_clicks: None, ..before.clone() };
    let mut reopened = before.clone();
    Arc::make_mut(reopened.stash.as_mut().unwrap()).opened += 1;
    let _ = g.receive(put(100, b"cap ", 0, 0, InvPage::Inventory));
    g.items.remove(POTION);
    let _ = g.receive(put(WORN, b"buc ", 0, 2, InvPage::Stash));
    let moved_elsewhere = g.snapshot();
    g.items.remove(WORN);
    let missing = g.snapshot();
    let _ = g.receive(put(91, b"buc ", 2, 4, InvPage::Stash));
    let wrong_item = g.snapshot();
    let _ = g.receive(equipped(WORN));
    g.items.remove(NEW);
    let replaced = g.snapshot();
    let _ = g.receive(put(NEW, b"buc ", 0, 0, InvPage::Stash));
    let reused = g.snapshot();
    let first = stash_move(WORN, StashPlace::Inventory(HAND), SPACE);
    for (reason, changed) in [
        ("closed", closed), ("different open", reopened), ("source replaced", replaced),
        ("same ID reused", reused), ("another cursor", unrelated), ("missing shield", missing),
        ("different shield at destination", wrong_item), ("different destination", moved_elsewhere),
    ] {
        g.hover(&before, true);
        g.shift_click(&[first]);
        g.accept(changed);
        g.accept(placed.clone());
        assert_eq!(g.draw(), [], "{reason} must retire the follow-up");
        assert!(g.app.ui.as_ref().unwrap().quick.follow.is_none(), "{reason}");
    }

    g.hover(&before, true);
    g.shift_click(&[first]);
    g.accept(lifted);
    g.accept(before.clone()); // restored to the hand after a refused placement
    g.accept(placed.clone());
    assert_eq!(g.draw(), [], "restoration must not resume a later move");

    g.hover(&before, true);
    g.shift_click(&[first]);
    let (_, since) = g.app.ui.as_mut().unwrap().quick.follow.as_mut().unwrap();
    *since -= FOLLOW_TIMEOUT + Duration::from_millis(1);
    g.accept(placed.clone());
    assert_eq!(g.draw(), [], "expired before the confirmation was drawn");
    assert!(g.app.ui.as_ref().unwrap().quick.follow.is_none());

    // A window can miss the cursor frame entirely. The exact two placements
    // in the same open still allow the second request once.
    g.hover(&before, true);
    g.shift_click(&[first]);
    g.accept(placed);
    assert_eq!(g.draw(), [stash_move(NEW, SOURCE, StashPlace::Inventory(HAND))]);
    assert_eq!(g.draw(), []);
}

#[test]
#[ignore = "requires installed English item tables and panel layouts"]
fn installed_shift_stash_equip_full_bag_reserves_the_worn_shield_footprint() {
    // The full-bag receipt test uses two Bucklers. Swap the larger Tower Shield
    // between sides so using the incoming size would reverse both decisions.
    for tower_in_stash in [true, false] {
        let mut g = Game::new();
        if tower_in_stash {
            g.items.remove(POTION);
            g.items.remove(NEW);
            let _ = g.receive(put(NEW, b"tow ", 0, 0, InvPage::Stash));
        } else {
            g.items.remove(WORN);
            let at = ItemLocation::Stored { body_loc: WireLoc::LeftArm, x: 0, y: 0, page: None };
            let _ = g.receive(packet(WORN, b"tow ", ItemAction::Equip, ItemMode::Equip, at));
        }
        let before = g.snapshot();
        let inv = before.inventory.as_deref().unwrap();
        let stash = before.stash.as_deref().unwrap();
        let worn = inv.items.iter().find(|i| i.id == WORN).unwrap();
        let incoming = stash.items.iter().find(|i| i.id == NEW).unwrap();
        let (small, large) = if tower_in_stash { (worn.size, incoming.size) } else { (incoming.size, worn.size) };
        assert_eq!(small, [2, 2]);
        assert!(large[0] == 2 && large[1] > 2);
        assert_eq!(bag_cell_for(inv, [1, 1], &[], None), None);
        assert_eq!(stash_cell_for(stash, small), Some([2, 4]));
        assert_eq!(stash_cell_for(stash, large), None);
        assert_eq!(equip_target(incoming, inv, &g.app.ui.as_ref().unwrap().tables), Some((body_loc::LEFT_ARM, Some(WORN))));

        g.hover(&before, tower_in_stash);
        if tower_in_stash {
            g.shift_click(&[stash_move(WORN, StashPlace::Inventory(HAND), SPACE)]);
        } else {
            g.shift_click(&[]);
            assert!(g.app.ui.as_ref().unwrap().quick.follow.is_none());
        }
    }
}

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/item_hints/_hook_stash_equip_tests.rs"));
