use super::configured_overlay;
use d2r_ui::assets::{GameReader, SheetRef};
use d2r_ui::draw::{DrawList, Rect, Tex};
use d2r_ui::horadric_cube_panel::{CubeEvent, CubeFrame, CubeLayout, CubeMove, CubePanel, CubePlace};
use d2r_ui::inventory::{self, Inventory, InventoryPanel, Item, Location, PanelFrame, ServerCursor, SocketPicture, cursor_item};
use d2r_ui::inventory_layout::{GridLayout, InventoryLayout, Variant};
use d2r_ui::item_tooltip::{self, Line, Look, Tint};
use d2r_ui::options::store::{self, MemBackend, Store};
use d2r_ui::overlay::{FrameOut, Overlay};
use d2r_ui::stash_panel::{StashEvent, StashFrame, StashLayout, StashMove, StashPanel, StashPlace};
use d2r_ui::ui::{Input, Ui};
use d2r_ui::vendor_panel::{self, StoreItem, VendorAction, VendorFrame, VendorHover, VendorInput, VendorLayout, VendorMode, VendorPanel};
use std::sync::{Arc, RwLock};

const CAP: &str = "items/armor/helmet/cap_hat";
const SOCKET: &str = "PANEL\\gemsocket";
const EMPTY_SOCKET: [SocketPicture<'static>; 1] = [SocketPicture::Empty];

fn cap(id: u32, column: u8, row: u8) -> Item<'static> {
    Item { id, label: "Cap", size: [2, 2], location: bag(column, row), icon: Some(CAP) }
}

fn bag(column: u8, row: u8) -> Location {
    Location::Bag { column, row }
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.03, "{a} vs {b}");
}

fn same_rect(a: Rect, b: Rect) {
    for (a, b) in a.arr().into_iter().zip(b.arr()) {
        near(a, b);
    }
}

fn picture(list: &DrawList, art: &SheetRef) -> Rect {
    let q = list.quads.iter().find(|q| matches!(&q.tex, Tex::Sheet(s) if Arc::ptr_eq(s, art))).expect("installed item art");
    Rect::new(q.dst[0], q.dst[1], q.dst[2], q.dst[3])
}

#[derive(Clone, Copy)]
struct ProfileCase {
    extent: [u32; 2],
    large: bool,
}

impl ProfileCase {
    fn output_scale(self) -> f32 {
        self.extent[1] as f32 / 2160.
    }

    fn panel_scale(self) -> f32 {
        self.output_scale() * if self.large { 1.16 } else { 1. }
    }

    fn panel(self, right: bool) -> Rect {
        let [w, h] = self.extent;
        let [x, y] = match (right, self.large) {
            (false, false) => [236., -651.],
            (false, true) => [0., -856.],
            (true, false) => [-1394., -651.],
            (true, true) => [-1346., -856.],
        };
        let origin_x = if right { w as f32 } else { 0. };
        Rect::new(origin_x + x * self.output_scale(), h as f32 * 0.397 + y * self.output_scale(),
            1162. * self.panel_scale(), 1507. * self.panel_scale())
    }

    fn cell(self, right: bool, grid: &GridLayout, column: u8, row: u8, size: [u8; 2]) -> Rect {
        let origin = self.panel(right);
        let scale = self.panel_scale();
        let pixel = |start, offset, step, index| start + (offset + step * f32::from(index)) * scale;
        let x = pixel(origin.x, grid.origin[0], grid.cell[0], column);
        let y = pixel(origin.y, grid.origin[1], grid.cell[1], row);
        let right = pixel(origin.x, grid.origin[0], grid.cell[0], column + size[0]);
        let bottom = pixel(origin.y, grid.origin[1], grid.cell[1], row + size[1]);
        Rect::new(x, y, right - x, bottom - y)
    }

    fn frame<T>(self, overlay: &mut Overlay, input: Input, mut draw: impl FnMut(&mut Ui<'_>) -> T) -> (T, FrameOut) {
        let mut result = None;
        let [w, h] = self.extent;
        let out = overlay.custom(&input, w, h, |ui| {
            result = Some(draw(ui));
            assert_eq!(ui.scale, self.output_scale());
        });
        (result.unwrap(), out)
    }

    fn click<T>(self, overlay: &mut Overlay, cursor: [f32; 2], mut draw: impl FnMut(&mut Ui<'_>) -> Option<T>) -> Option<T> {
        let press = Input { cursor, down: true, pressed: true, ..Default::default() };
        assert!(self.frame(overlay, press, &mut draw).0.is_none());
        self.frame(overlay, Input { cursor, released: true, ..Default::default() }, &mut draw).0
    }
}

#[test]
fn installed_item_panels_share_paint_hit_and_cross_panel_geometry() {
    let reader = GameReader::new().expect("the installed game files");
    let mut reader = Some(reader);
    for large in [false, true] {
        let reader = reader.take().map_or_else(GameReader::new, Ok).unwrap();
        let mut backend = MemBackend::default();
        backend.docs.insert(store::DOC.into(), serde_json::json!({
            "format": store::FORMAT, "version": store::CURRENT,
            "options": {"gameplay.large_font": large},
        }).to_string());
        let settings = Arc::new(RwLock::new(Store::load(Box::new(backend), |_| None)));
        let mut overlay = configured_overlay(Box::new(reader), settings).unwrap();
        let art = overlay.assets.sheet(CAP).unwrap();
        let socket_art = overlay.assets.sheet(SOCKET).unwrap();
        assert_eq!(overlay.assets.large_font(), large);
        assert_eq!(overlay.assets.text("@strClose"), "Close");
        assert_eq!(cursor_item::cell_size(&overlay.assets), Some([98., 98.]));
        let store_layout = VendorLayout::load(&overlay.assets).unwrap();
        let cube_layout = CubeLayout::load(&overlay.assets).unwrap();
        for variant in [Variant::Classic, Variant::Expansion] {
            let bag_layout = InventoryLayout::load(&overlay.assets, variant).unwrap();
            let stash_layout = StashLayout::load(&overlay.assets, variant).unwrap();
            let bag_items = [cap(1, 6, 1)];
            let stash_items = [cap(2, 2, 1)];
            let cube_items = [cap(3, 1, 1)];
            let store_items = [StoreItem { tab: 0, item: cap(4, 4, 1) }];
            let inventory = Inventory { size: [10, 4], equipment: &[], items: &bag_items };
            let stash = Inventory { size: d2r_ui::stash_panel::server_grid(variant), equipment: &[], items: &stash_items };
            let cube = Inventory { size: [3, 4], equipment: &[], items: &cube_items };
            let inv_frame = PanelFrame { inventory: &inventory, gold: None, weapon_set: None };
            let stash_frame = StashFrame { stash: &stash, gold_bank: None, carried: None, inventory: Some((&bag_layout, &inventory)) };
            let cube_frame = CubeFrame { cube: &cube, carried: None, inventory: Some((&bag_layout, &inventory)) };
            let vendor_frame = VendorFrame {
                mode: VendorMode::Trade, title: None, store: &store_items, grid: vendor_panel::SERVER_GRID,
                gold_bank: None, available: None, repair_all_cost: None, inventory: Some((&bag_layout, &inventory)),
            };
            for extent in [[1920, 1080], [1440, 810]] {
                let case = ProfileCase { extent, large };
                let right = case.panel(true);
                let left = case.panel(false);
                let bag_rect = case.cell(true, &bag_layout.grid, 6, 1, [2, 2]);
                let to_bag = case.cell(true, &bag_layout.grid, 0, 0, [2, 2]);
                let bag_point = case.cell(true, &bag_layout.grid, 0, 0, [1, 1]).center();
                let hover = |cursor| Input { cursor, ..Default::default() };
                let mut bag_panel = InventoryPanel::default();
                bag_panel.set_open(true);
                let (anchor, frame) = case.frame(&mut overlay, hover([bag_rect.right().next_down(), bag_rect.center()[1]]), |ui| {
                    same_rect(inventory::panel_rect(ui, &bag_layout), right);
                    assert!(right.contains([right.right().next_down(), right.center()[1]]));
                    assert!(!inventory::panel_rect(ui, &bag_layout).contains([right.right(), right.center()[1]]));
                    assert_eq!(bag_panel.draw(ui, &bag_layout, &inv_frame), None);
                    let anchor = bag_panel.hovered_bag_tooltip_anchor(ui, &bag_layout, &inventory, 1).unwrap();
                    assert_eq!(bag_panel.draw_sockets(ui, &bag_layout, &inventory, 1, &EMPTY_SOCKET), 1);
                    let drawn = item_tooltip::draw(ui, &Look::from_assets(ui.assets), anchor, &[Line::new("Cap", Tint::Default)]).unwrap();
                    near(drawn.center()[0], anchor.center()[0]);
                    near(drawn.bottom(), anchor.y);
                    anchor
                });
                same_rect(anchor, bag_rect);
                same_rect(picture(&frame.list, &art), bag_rect);
                near(picture(&frame.list, &socket_art).w, socket_art.frame_w as f32 * case.panel_scale());
                case.frame(&mut overlay, hover([bag_rect.right(), bag_rect.center()[1]]), |ui| {
                    bag_panel.draw(ui, &bag_layout, &inv_frame);
                    assert!(bag_panel.hovered_bag_tooltip_anchor(ui, &bag_layout, &inventory, 1).is_none());
                });
                let bounds = case.cell(true, &bag_layout.grid, 0, 0, bag_layout.grid.cells);
                let outside_bag = [bounds.right(), bounds.bottom() - 0.25];
                let held = ServerCursor { id: 99, size: Some([2, 2]) };
                bag_panel.set_server_cursor(Some(held));
                assert_eq!(case.click(&mut overlay, outside_bag, |u| bag_panel.draw(u, &bag_layout, &inv_frame)), None);
                assert!(bag_panel.take_cursor_place().is_none());
                case.click(&mut overlay, bag_point, |u| bag_panel.draw(u, &bag_layout, &inv_frame));
                assert_eq!(bag_panel.take_cursor_place().unwrap().to, bag(0, 0));

                let stash_rect = case.cell(false, &stash_layout.grid, 2, 1, [2, 2]);
                let mut panel = StashPanel::default();
                panel.set_open(true);
                let (_, frame) = case.frame(&mut overlay, hover(stash_rect.center()), |u| {
                    same_rect(StashPanel::bounds(u, &stash_layout), left);
                    assert_eq!(panel.draw(u, &stash_layout, &stash_frame), None);
                    assert_eq!(panel.hovered_item(), Some(2));
                    assert_eq!(panel.draw_sockets(u, &stash_layout, &stash_frame, 2, &EMPTY_SOCKET), 1);
                });
                same_rect(picture(&frame.list, &art), stash_rect);
                near(picture(&frame.list, &socket_art).w, socket_art.frame_w as f32 * case.panel_scale());
                case.click(&mut overlay, stash_rect.center(), |u| panel.draw(u, &stash_layout, &stash_frame));
                assert!(panel.carrying(&stash));
                let (_, frame) = case.frame(&mut overlay, hover(bag_point), |u| {
                    panel.draw(u, &stash_layout, &stash_frame);
                    same_rect(panel.placement_feedback().unwrap().area, to_bag);
                });
                let carry = picture(&frame.list, &art);
                near(carry.center()[0], bag_point[0]);
                near(carry.w, 196. * case.panel_scale());
                assert_eq!(case.click(&mut overlay, outside_bag, |u| panel.draw(u, &stash_layout, &stash_frame)), None);
                assert_eq!(case.click(&mut overlay, bag_point, |u| panel.draw(u, &stash_layout, &stash_frame)),
                    Some(StashEvent::Move(StashMove { item_id: 2, from: StashPlace::Stash { column: 2, row: 1 }, to: StashPlace::Inventory(bag(0, 0)) })));
                panel.set_open(false);
                panel.set_open(true);
                let deposit = StashFrame { carried: Some(bag_items[0]), ..stash_frame };
                let stash_point = case.cell(false, &stash_layout.grid, 0, 0, [1, 1]).center();
                assert_eq!(case.click(&mut overlay, stash_point, |u| panel.draw(u, &stash_layout, &deposit)),
                    Some(StashEvent::Move(StashMove { item_id: 1, from: StashPlace::Inventory(bag(6, 1)), to: StashPlace::Stash { column: 0, row: 0 } })));

                let cube_rect = case.cell(false, &cube_layout.grid, 1, 1, [2, 2]);
                let mut panel = CubePanel::default();
                panel.set_open(true);
                let (_, frame) = case.frame(&mut overlay, hover(cube_rect.center()), |u| {
                    same_rect(CubePanel::bounds(u, &cube_layout), left);
                    assert_eq!(panel.draw(u, &cube_layout, &cube_frame), None);
                    assert_eq!(panel.hovered_item(), Some(3));
                    assert_eq!(panel.draw_sockets(u, &cube_layout, &cube, 3, &EMPTY_SOCKET), 1);
                });
                same_rect(picture(&frame.list, &art), cube_rect);
                near(picture(&frame.list, &socket_art).w, socket_art.frame_w as f32 * case.panel_scale());
                case.click(&mut overlay, cube_rect.center(), |u| panel.draw(u, &cube_layout, &cube_frame));
                assert!(panel.carrying(&cube));
                case.frame(&mut overlay, hover(bag_point), |u| {
                    panel.draw(u, &cube_layout, &cube_frame);
                    same_rect(panel.placement_feedback().unwrap().area, to_bag);
                });
                assert_eq!(case.click(&mut overlay, outside_bag, |u| panel.draw(u, &cube_layout, &cube_frame)), None);
                assert_eq!(case.click(&mut overlay, bag_point, |u| panel.draw(u, &cube_layout, &cube_frame)),
                    Some(CubeEvent::Move(CubeMove { item_id: 3, from: CubePlace::Cube { column: 1, row: 1 }, to: CubePlace::Inventory(bag(0, 0)) })));
                panel.set_open(false);
                panel.set_open(true);
                let deposit = CubeFrame { carried: Some(bag_items[0]), ..cube_frame };
                let cube_point = case.cell(false, &cube_layout.grid, 0, 0, [1, 1]).center();
                // Use a disjoint target on the empty cube rather than replacing the occupied source.
                let empty_cube = Inventory { size: [3, 4], equipment: &[], items: &[] };
                let deposit = CubeFrame { cube: &empty_cube, ..deposit };
                assert_eq!(case.click(&mut overlay, cube_point, |u| panel.draw(u, &cube_layout, &deposit)),
                    Some(CubeEvent::Move(CubeMove { item_id: 1, from: CubePlace::Inventory(bag(6, 1)), to: CubePlace::Cube { column: 0, row: 0 } })));

                let store_rect = case.cell(false, &store_layout.grid, 4, 1, [2, 2]);
                let mut panel = VendorPanel::default();
                panel.set_open(true);
                let purchase = VendorInput { secondary_pressed: true, ctrl: false };
                let (buy, frame) = case.frame(&mut overlay, hover(store_rect.center()), |u| {
                    same_rect(VendorPanel::bounds(u, &store_layout), left);
                    let result = panel.draw(u, &store_layout, &vendor_frame, purchase);
                    assert_eq!(panel.hovered(), Some(VendorHover::Store { item_id: 4, tab: 0 }));
                    assert_eq!(panel.draw_sockets(u, &store_layout, &store_items, vendor_frame.grid, 4, &EMPTY_SOCKET), 1);
                    result
                });
                assert_eq!(buy, Some(VendorAction::Buy { item_id: 4, tab: 0 }));
                same_rect(picture(&frame.list, &art), store_rect);
                near(picture(&frame.list, &socket_art).w, socket_art.frame_w as f32 * case.panel_scale());
                assert_eq!(case.frame(&mut overlay, hover([store_rect.right(), store_rect.center()[1]]),
                    |u| panel.draw(u, &store_layout, &vendor_frame, purchase)).0, None);
                let sell = VendorInput { secondary_pressed: false, ctrl: true };
                assert_eq!(case.click(&mut overlay, [bag_rect.right().next_down(), bag_rect.center()[1]], |u| panel.draw(u, &store_layout, &vendor_frame, sell)),
                    Some(VendorAction::Sell { item_id: 1, from: bag(6, 1) }));
                assert_eq!(case.click(&mut overlay, [bag_rect.right(), bag_rect.center()[1]], |u| panel.draw(u, &store_layout, &vendor_frame, sell)), None);

                // An item that overhangs the last cell is not drawn and cannot be bought or sold from that cell.
                let store_column = vendor_frame.grid[0].min(store_layout.grid.cells[0]) - 1;
                let store_items = [StoreItem { tab: 0, item: cap(5, store_column, 1) }];
                let invalid_store = VendorFrame { store: &store_items, ..vendor_frame };
                let store_edge = case.cell(false, &store_layout.grid, store_column, 1, [1, 1]).center();
                assert_eq!(case.frame(&mut overlay, hover(store_edge), |u| panel.draw(u, &store_layout, &invalid_store, purchase)).0, None);

                let bag_items = [cap(6, 9, 0)];
                let invalid_inventory = Inventory { items: &bag_items, ..inventory };
                let invalid_bag = VendorFrame { inventory: Some((&bag_layout, &invalid_inventory)), ..vendor_frame };
                let bag_edge = case.cell(true, &bag_layout.grid, 9, 0, [1, 1]).center();
                assert_eq!(case.click(&mut overlay, bag_edge, |u| panel.draw(u, &store_layout, &invalid_bag, sell)), None);
                assert_eq!(panel.hovered(), None);

                let pointer = [extent[0] as f32 * 0.5, extent[1] as f32 * 0.5];
                let cursor = cursor_item::CursorItem { id: 99, label: "Cap", size: Some([2, 2]), icon: Some(CAP) };
                let (area, frame) = case.frame(&mut overlay, hover(pointer), |u| cursor_item::draw(u, Some(&cursor)).unwrap());
                near(area.center()[0], pointer[0]);
                near(area.center()[1], pointer[1]);
                near(area.w, 196. * case.output_scale());
                same_rect(picture(&frame.list, &art), area);
            }
        }
    }
}

#[test]
fn confirmed_ground_press_uses_the_installed_profile_and_visible_holder() {
    use super::{WorldPress, occlusion::Occlusion, world_drop, world_pickup, world_pressed};
    use crate::ground_pick::{drawn_items, ground_candidates, ground_frame, ground_items};
    use crate::live_items::tests::{F, bits, code, live, stored};
    use crate::presentation::Action;
    use d2r_ui::panel_slots::borders::PanelBorders;
    use d2_items::items::{ItemAction, ItemLocation, ItemMode, ItemPacket};

    let reader = GameReader::new().expect("the installed game files");
    let id = 40;
    let mut items = live();
    let packet = |action, mode, location| ItemPacket {
        opcode: 0x9c,
        action,
        length: 0,
        component: 0,
        item_id: id,
        owner: None,
        item: bits(F, mode, location, code(b"hax ")),
    };
    let drop_reply = packet(ItemAction::DropToGround, ItemMode::Dropping, ItemLocation::Ground { x: 5010, y: 5104 });
    items.apply(&drop_reply);
    let first = ground_items(&items).pop().unwrap();
    items.apply(&packet(ItemAction::GroundToCursor, ItemMode::OnCursor, stored(0, 0, None)));
    let held = ground_items(&items);
    assert_eq!(items.cursor_view().map(|item| item.id), Some(id));
    items.apply(&drop_reply);
    let redropped = ground_items(&items);
    assert_eq!(redropped.len(), 1);
    assert_eq!((redropped[0].key, redropped[0].subtile), (first.key, first.subtile));
    assert!(redropped[0].arrival > first.arrival && redropped[0].fresh_drop());
    let supplier = first.key.supplier_key().unwrap();

    let mut reader = Some(reader);
    for large in [false, true] {
        let reader = reader.take().map_or_else(GameReader::new, Ok).unwrap();
        let mut backend = MemBackend::default();
        backend.docs.insert(store::DOC.into(), serde_json::json!({
            "format": store::FORMAT, "version": store::CURRENT,
            "options": {"gameplay.large_font": large},
        }).to_string());
        let settings = Arc::new(RwLock::new(Store::load(Box::new(backend), |_| None)));
        let mut overlay = configured_overlay(Box::new(reader), settings).unwrap();
        assert_eq!(overlay.assets.large_font(), large);
        let borders = PanelBorders::load(&overlay.assets).unwrap();
        for variant in [Variant::Classic, Variant::Expansion] {
            let layout = InventoryLayout::load(&overlay.assets, variant).unwrap();
            for extent in [[1920, 1080], [1440, 810]] {
                let case = ProfileCase { extent, large };
                let size = extent.map(|value| value as f32);
                let ((body, holder), _) = case.frame(&mut overlay, Input::default(), |u| {
                    let [_, holder] = borders.draw(u, [false, true]);
                    (inventory::panel_rect(u, &layout), holder.unwrap())
                });
                let edge_strip = [holder.y + 1., holder.center()[1], holder.bottom() - 1.]
                    .into_iter().map(|y| [holder.right() - 2., y]).find(|&at| {
                        holder.contains(at) && !body.contains(at)
                            && !cursor_item::hud_covers(&overlay.assets, size, case.output_scale(), at)
                    }).unwrap_or_else(|| panic!("no holder-only point for {large} {variant:?} {extent:?}: {holder:?} {body:?}"));
                let free_scene = [size[0] / 2., size[1] * 0.42];
                assert!(holder.contains(edge_strip) && !body.contains(edge_strip), "{large} {variant:?} {extent:?}");
                assert!(!holder.contains(free_scene) && !body.contains(free_scene));

                // Each box stands for output pixels returned by a successfully presented frame.
                let click = |at, open, over_hud, modal, consumed, has_bounds, confirmed: &[_], cursor_item: Option<u32>| {
                    let [x, y] = at;
                    let boxes = [(supplier, [x - 1., y - 1., 2., 2.])];
                    let drawn = drawn_items(if has_bounds { &boxes } else { &[] });
                    let occlusion = Occlusion {
                        covered: if open { vec![holder, body] } else { vec![] },
                        over_hud,
                        modal,
                        ..Default::default()
                    };
                    let input = Input { cursor: at, pressed: true, ..Default::default() };
                    let frame = ground_frame(None, &ground_candidates(confirmed, &drawn), &[],
                        occlusion.world_cursor(at, size), &occlusion.covered, false, |_| vec![]);
                    let press = WorldPress {
                        pressed: world_pressed(&input, size),
                        consumed,
                        over_panel: occlusion.over_panel(at),
                        over_hud,
                        blocked: modal,
                    };
                    (world_pickup(press, frame.target, cursor_item.is_none(), open), world_drop(press, cursor_item, None, None))
                };
                let pickup = |to_cursor| Some(Action::PickUpGroundItem { item_id: id, spawn: first.key.spawn, to_cursor });
                for at in [body.center(), edge_strip] {
                    assert_eq!(click(at, true, false, false, false, true, &redropped, None), (None, None));
                    assert_eq!(click(at, true, false, false, false, true, &held, Some(id)), (None, None));
                }
                for (hud, modal, consumed) in [(true, false, false), (false, true, false), (false, false, true)] {
                    assert_eq!(click(free_scene, true, hud, modal, consumed, true, &redropped, None), (None, None));
                    assert_eq!(click(free_scene, true, hud, modal, consumed, true, &held, Some(id)), (None, None));
                }
                assert_eq!(click(free_scene, true, false, false, false, false, &redropped, None), (None, None));
                assert_eq!(click(free_scene, true, false, false, false, true, &held, None), (None, None));
                assert_eq!(click(free_scene, true, false, false, false, true, &redropped, None), (pickup(true), None));
                assert_eq!(click(free_scene, true, false, false, false, true, &held, Some(id)),
                    (None, Some(Action::DropCursorItem { item_id: id })));
                assert_eq!(click(edge_strip, false, false, false, false, true, &redropped, None), (pickup(false), None));
            }
        }
    }
    eprintln!("Executed installed ground press profiles: Classic/Expansion, HD/Large Font, 1920x1080/1440x810");
}
