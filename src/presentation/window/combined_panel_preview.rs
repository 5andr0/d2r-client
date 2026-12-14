//! Installed-data CPU frame for the combined-panel reference. Everything placed in the scene is authored fixture state.
use super::*;
use crate::inventory_actions::{ItemRules, PlayerStats};
use crate::item_requirements::RequirementViews;
use crate::live_items::LiveItems;
use crate::merchant_price_view::PriceWire;
use crate::presentation::ResistanceTotal;
use crate::world::PlayerHud;
use d2r_assets::item_catalog::ItemCatalog;
use d2r_ui::draw;
use d2r_ui::inventory::Location;
use d2r_ui::inventory_layout::body_loc;
use d2_items::items::{ItemAction, ItemFlags, ItemOwner, ItemPacket, decode_item_bits};

#[cfg(all(test, windows))]
mod levitation_ui;

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const PLAYER: u32 = 1;
const GUARD: u32 = 40;
const GUARD_LOCATION: Location = Location::Bag { column: 2, row: 0 };
const PALADIN: u8 = 3;
const LEVEL: u32 = 38;
const STRENGTH: u32 = 70;
const DEXTERITY: u32 = 61;

#[derive(Default)]
struct SaveBits {
    bytes: Vec<u8>,
    len: usize,
}

impl SaveBits {
    fn put(&mut self, value: u32, width: usize) -> &mut Self {
        assert!(width == 32 || value < (1 << width));
        for bit in 0..width {
            if self.len % 8 == 0 {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |= (((value >> bit) & 1) as u8) << (self.len % 8);
            self.len += 1;
        }
        self
    }
}

/// Packet body, using the same LSB-first layout as the protocol fixtures.
fn item_bits(code: &[u8; 4], location: Location, flags: u32) -> SaveBits {
    let mut bits = SaveBits::default();
    bits.put(ItemFlags::ITEM | ItemFlags::IDENTIFIED | flags, 32).put(101, 10);
    match location {
        Location::Equipment(slot) => {
            bits.put(1, 3).put(u32::from(slot), 4).put(0, 4).put(0, 4).put(0, 3);
        }
        Location::Bag { column, row } => {
            bits.put(0, 3).put(0, 4).put(u32::from(column), 4).put(u32::from(row), 4).put(1, 3);
        }
    }
    bits.put(u32::from_le_bytes(*code), 32);
    bits
}

fn publish_item(items: &mut LiveItems, wire: &mut PriceWire, id: u32, location: Location, bits: SaveBits) {
    let equipped = matches!(location, Location::Equipment(_));
    let packet = ItemPacket {
        opcode: if equipped { 0x9d } else { 0x9c },
        action: if equipped { ItemAction::Equip } else { ItemAction::PutInContainer },
        length: 0,
        component: 0,
        item_id: id,
        owner: equipped.then_some(ItemOwner { unit_type: 0, unit_id: PLAYER }),
        item: decode_item_bits(&bits.bytes),
    };
    items.apply(&packet);
    wire.on_item(&packet, items);
}

pub(super) fn make_scene(files: &d2r_assets::gamefiles::GameFiles, tables: &Tables) -> Snapshot {
    // The live client's catalog view (the 1.14d stack and useable cells).
    let catalog = Arc::new(ItemCatalog::load(&crate::classic_tables::ClassicFiles::new(files), "enUS"));
    let mut items = LiveItems::new(Some(catalog))
        .with_set_membership_tables(crate::set_membership::installed());
    items.set_player(PLAYER);
    let mut wire = PriceWire::default();

    let mut bits = item_bits(b"tow ", GUARD_LOCATION, 0);
    // Header: zero socket fillers, level 38, Set, no alternate picture or automagic. Installed setitems row 40.
    bits.put(0, 3).put(LEVEL, 7).put(5, 4).put(0, 1).put(0, 1).put(40, 12);
    // Visible instance values from the reference; defense includes the installed save offset.
    bits.put(23 + 10, 11).put(60, 8).put(55, 9).put(0, 5);
    // Base set properties from setitems.txt and save widths from itemstatcost.txt. No conditional set list.
    bits.put(20, 9).put(20, 6).put(127, 9).put(1, 3).put(511, 9);
    publish_item(&mut items, &mut wire, GUARD, GUARD_LOCATION, bits);

    // Other stock supplies visual occupancy. Its identity and placement are authored; the art is catalog-resolved.
    let equipment = [
        (b"wsp ", body_loc::RIGHT_ARM),
        (b"pa3 ", body_loc::LEFT_ARM),
        (b"skp ", body_loc::HEAD),
        (b"ltp ", body_loc::TORSO),
        (b"vbt ", body_loc::FEET),
        (b"vgl ", body_loc::GLOVES),
        (b"mbl ", body_loc::BELT),
        (b"amu ", body_loc::NECK),
        (b"rin ", body_loc::RIGHT_RING),
        (b"rin ", body_loc::LEFT_RING),
    ];
    let bag = [
        (b"tbk ", 0, 0), (b"ibk ", 1, 0), (b"box ", 0, 2),
        (b"rvs ", 7, 0), (b"mp3 ", 8, 0), (b"mp3 ", 9, 0),
        (b"key ", 4, 1), (b"hp3 ", 5, 1), (b"hp3 ", 6, 1), (b"hp3 ", 7, 1), (b"mp3 ", 8, 1), (b"mp3 ", 9, 1),
        (b"hp3 ", 4, 2), (b"mp3 ", 5, 2), (b"hp3 ", 6, 2), (b"mp3 ", 7, 2), (b"mp3 ", 8, 2), (b"hp3 ", 9, 2),
        (b"cm1 ", 4, 3), (b"cm1 ", 5, 3), (b"cm1 ", 6, 3), (b"cm1 ", 7, 3), (b"cm1 ", 8, 3), (b"cm1 ", 9, 3),
    ];
    let placements = equipment.into_iter().map(|(code, slot)| (code, Location::Equipment(slot)))
        .chain(bag.into_iter().map(|(code, column, row)| (code, Location::Bag { column, row })));
    for (offset, (code, location)) in placements.enumerate() {
        // itemtypes.txt selects an installed InvGfx variant for jewelry and small charms.
        // Their graphic index is carried only in a complete item header.
        let use_inventory_variant = matches!(code, b"amu " | b"rin " | b"cm1 ");
        let mut bits = item_bits(code, location, if use_inventory_variant { 0 } else { ItemFlags::COMPACT_SAVE });
        if use_inventory_variant {
            // Normal item, first inventory graphic, no automagic.
            bits.put(0, 3).put(LEVEL, 7).put(2, 4).put(1, 1).put(0, 3).put(0, 1);
            if code == b"cm1 " {
                // Normal charm's typed extra field: no suffix on this comparison stock.
                bits.put(0, 1).put(0, 11);
            }
            bits.put(511, 9);
        }
        publish_item(&mut items, &mut wire, 100 + offset as u32, location, bits);
    }

    for (slot, code) in [b"hp3 ", b"mp3 ", b"hp3 ", b"hp3 "].into_iter().enumerate() {
        let mut bits = SaveBits::default();
        bits.put(ItemFlags::ITEM | ItemFlags::IDENTIFIED | ItemFlags::COMPACT_SAVE, 32).put(101, 10);
        bits.put(2, 3).put(0, 4).put(slot as u32, 4).put(0, 4).put(0, 3);
        bits.put(u32::from_le_bytes(*code), 32);
        let packet = ItemPacket {
            opcode: 0x9d, action: ItemAction::PutInBelt, length: 0, component: 0,
            item_id: 200 + slot as u32,
            owner: Some(ItemOwner { unit_type: 0, unit_id: PLAYER }),
            item: decode_item_bits(&bits.bytes),
        };
        items.apply(&packet);
    }

    let [floor, ceiling] = tables.level_bounds(PALADIN, LEVEL).expect("installed Paladin experience");
    let experience = floor + (ceiling - floor) * 40 / 100;
    let totals = vec![(0, STRENGTH as i32), (2, DEXTERITY as i32)];
    let rules = ItemRules::load(files);
    let item_requirements = RequirementViews::load().publish(
        Some(&rules), &items, Some(PLAYER),
        PlayerStats { class: Some(PALADIN), level: Some(LEVEL), strength: Some(STRENGTH), dexterity: Some(DEXTERITY) },
        &totals, Some(true), None, &|item| wire.header(item),
    );
    items.confirm_inventory_loaded();
    let inventory = items.view();
    assert_eq!(inventory.items.len(), 1 + equipment.len() + bag.len(), "fixture items published through LiveItems");
    let belt = items.belt_view();
    assert_eq!(belt.items.len(), 4);
    Snapshot {
        hud: PlayerHud {
            character_name: "Haeravon-Hammer".into(),
            class: Some(PALADIN),
            attributes: [(0, STRENGTH), (1, 25), (2, DEXTERITY), (3, 144), (4, 50), (12, LEVEL), (13, experience)].into(),
            life: Some(597),
            max_life: Some(597),
            mana: Some(283),
            max_mana: Some(283),
            stamina: Some(244),
            max_stamina: Some(305),
            stamina_q8: [Some(244 << 8), Some(305 << 8)],
            left_skill: Some(112),
            right_skill: Some(113),
            ..Default::default()
        },
        inventory: Some(inventory),
        belt: Some(belt),
        gold: Some(31_655),
        attack_damages: [Some([826, 837]), None],
        weapon_set: Some(WeaponSet::One),
        item_requirements,
        difficulty: Some(0),
        expansion: Some(true),
        stat_totals: totals,
        resistance_totals: [26, 75, 75, 74].map(|value| ResistanceTotal { resist: Some(value), max_bonus: Some(0) }),
        defense_total: Some(362),
        ..Default::default()
    }
}

const SIZE: [u32; 2] = [WIDTH, HEIGHT];
const EXTENT: [f32; 2] = [WIDTH as f32, HEIGHT as f32];

pub(super) fn frame(app: &mut App) -> d2r_ui::overlay::FrameOut {
    App::draw_overlay(app.ui.as_mut().unwrap(), &app.config, &app.actions, SIZE, SIZE, None, #[cfg(feature = "world")] None, #[cfg(feature = "world")] |_, _, _| None, true, true, false, None, |_| None, |_, _| None, |_| None, |_| None, |_, _| None, || {}) // Player not busy; clientmove: no move focus
}

fn menu_center(app: &mut App, name: &str) -> [f32; 2] {
    use d2r_ui::{jsonc, playtest_hud::{HUD_PANEL, Panel}};
    let mut point = None;
    app.ui.as_mut().unwrap().overlay.custom(&Input::default(), WIDTH, HEIGHT, |ui| {
        let hud = ui.assets.layout(HUD_PANEL);
        let [x, y] = Panel::from_layout(&hud).unwrap().origin(ui.w, ui.h, ui.scale);
        let menu = ui.assets.fields(HUD_PANEL, "MiniMenu");
        let menu = jsonc::rect_of(menu.get("rect"));
        let button = ui.assets.fields(HUD_PANEL, name);
        let area = jsonc::rect_of(button.get("rect"));
        let sheet = ui.sheet(button.get("filename").unwrap().as_str().unwrap()).unwrap();
        let scale = jsonc::num(button.get("rect").and_then(|r| r.get("scale"))).unwrap_or(1.);
        point = Some([
            x + ui.px(menu.x + area.x + scale * sheet.frame_w as f32 * 0.5),
            y + ui.px(menu.y + area.y + scale * sheet.h as f32 * 0.5),
        ]);
    });
    point.expect("installed HUD button")
}

pub(super) fn click_menu(app: &mut App, name: &str) {
    let cursor = menu_center(app, name);
    let ui = app.ui.as_mut().unwrap();
    ui.cursor_moved(cursor.map(f64::from));
    ui.left_button(true);
    frame(app);
    app.ui.as_mut().unwrap().left_button(false);
    frame(app);
}

fn tooltip_rect(list: &draw::DrawList, background: [f32; 4], anchor: draw::Rect) -> Option<draw::Rect> {
    list.quads.iter().rev().filter_map(|q| {
        let [x, y, w, h] = q.dst;
        let rect = draw::Rect::new(x, y, w, h);
        (matches!(q.tex, draw::Tex::White) && q.tint == background
            && (rect.center()[0] - anchor.center()[0]).abs() < 0.5).then_some(rect)
    }).next()
}

fn check_labels(state: &mut UiState, actual: &draw::DrawList) {
    let glyphs = |quads: &[draw::Quad], area: draw::Rect| {
        quads.iter().filter_map(|q| {
            let [x, y, w, h] = q.dst;
            (matches!(q.tex, draw::Tex::Glyphs) && area.contains([x + w / 2., y + h / 2.])).then_some(q.dst)
        }).collect::<Vec<_>>()
    };
    let layout = state.char_layout.as_ref().unwrap();
    state.overlay.custom(&Input::default(), WIDTH, HEIGHT, |ui| {
        let [x, y] = CharacterPanel::origin(ui, layout);
        ui.scale *= layout.panel_scale;
        for path in ["FireResistanceTitle", "ColdResistanceTitle", "LightningResistanceTitle", "PoisonResistanceTitle"] {
            let label = layout.widget(path).unwrap();
            let text = ui.assets.text(label.fields.get("text").and_then(serde_json::Value::as_str).unwrap());
            assert!(text.contains('\n'), "{path} uses an installed line break");
            let fitted = text.replace('\n', " ");
            let style = label.style.unwrap();
            let r = label.rect;
            let area = draw::Rect::new(x + ui.px(r.x), y + ui.px(r.y), ui.px(r.w), ui.px(r.h));
            let advance = ui.text_width(&fitted, &style);
            assert!(advance <= area.w, "{path} needs {advance:.2}px, has {:.2}px", area.w);
            ui.text(&fitted, &style, area);
            let expected = glyphs(&ui.list.quads, area);
            assert!(!expected.is_empty());
            assert_eq!(glyphs(&actual.quads, area), expected, "{path}");
            ui.list.quads.clear();
            eprintln!("{path}: fitted advance {advance:.2}px in {:.2}px", area.w);
        }
    });
}

#[test]
#[ignore = "requires the installed English HUD, character and inventory profiles"]
fn combined_character_inventory_preview() {
    use d2r_ui::options::store::{Store, gameplay::ids::LARGE_FONT};

    let files = d2r_assets::gamefiles::require();
    let output = std::env::var_os("D2R_CONNECTED_COMBINED_PANEL_OUTPUT").map(std::path::PathBuf::from);
    for (large, profile) in [(false, "hd"), (true, "large-font")] {
        let (publisher, presenter, actions) = crate::presentation::channel();
        let mut settings = Store::memory();
        settings.set(LARGE_FONT, serde_json::Value::Bool(large));
        // Preserve the retail reference's exact card height.
        settings.set(d2r_ui::options::store::gameplay::ids::SHOW_ITEM_LEVEL, false.into());
        let mut app = App::new(presenter.shared, presenter.actions, Config { size: SIZE, ..Default::default() });
        app.present_trace = None;
        app.create_ui(Arc::new(std::sync::RwLock::new(settings)), None).unwrap();
        let ui = app.ui.as_mut().unwrap();
        assert_eq!(ui.overlay.assets.large_font(), large);
        assert!(ui.panel_borders.is_some(), "installed holders");
        assert_eq!(ui.tables.class_name(PALADIN), Some("Paladin"));
        publisher.publish(make_scene(files, &ui.tables));
        ui.accept_snapshot(app.shared.take_latest().unwrap());

        let parts = InventoryParts::new(ui.snapshot.inventory.as_deref());
        let inventory = parts.inventory();
        let guard = inventory.items.iter().find(|item| item.id == GUARD).unwrap();
        assert_eq!((guard.location, guard.size, guard.label), (GUARD_LOCATION, [2, 3], "Sigon's Guard"));
        let layout = ui.layout.as_ref().unwrap();
        let grid = &layout.grid;
        let transform = layout.transform(EXTENT);
        let anchor = transform.rect(grid.footprint(2, 0, guard.size));
        let points = [(2, 0), (3, 2)].map(|(column, row)| transform.rect(grid.footprint(column, row, [1, 1])).center());
        let potion = transform.rect(grid.footprint(5, 1, [1, 1]));
        let belt = BeltParts::new(ui.snapshot.belt.as_deref(), &ui.tables);
        let lower = model::lower_hud(&ui.snapshot, &ui.tables, &belt,
            &ui.belt_labels, OpenPanels { left: true, right: true });
        assert!((lower.experience.unwrap() - 0.40).abs() < 0.000_01);
        assert_eq!(lower.stamina_fill, Some(0.80));
        let look = item_tooltip::Look::from_assets(&ui.overlay.assets);
        let output_color = look.background;
        let colors = [Tint::Red, Tint::Magic, Tint::Set, Tint::Unique, Tint::Substring].map(|tint| look.color(tint));
        let expected_hints = [item_hints::DROP, item_hints::HOLD_SHIFT]
            .map(|key| ui.overlay.assets.strings[key].clone());
        let (mut pitch, mut padding) = (0., 0.);
        ui.overlay.custom(&Input::default(), WIDTH, HEIGHT, |u| {
            pitch = u.line_h(&look.font);
            padding = u.px(look.padding[1] + look.padding[3]);
        });
        for item in inventory.items {
            let icon = item.icon.unwrap_or_else(|| panic!("fixture item {} {:?}: no sprite ({})", item.id, item.location, item.label));
            assert!(ui.overlay.assets.sheet(icon).is_some(), "fixture item {}: missing {icon}", item.id);
        }
        click_menu(&mut app, "MiniMenuCharacter");
        click_menu(&mut app, "MiniMenuInventory");
        let ui = app.ui.as_mut().unwrap();
        assert!(ui.char_panel.is_open() && ui.panel.is_open(), "normal HUD buttons open both panels");

        let neutral = frame(&mut app);
        assert!(tooltip_rect(&neutral.list, output_color, anchor).is_none());
        // The first frame publishes initial trade receiver state locally.
        if let Some(action) = actions.try_recv() {
            assert!(matches!(&action, Action::Wire(crate::wire::commands::WireCommand::TradeUiFacts(facts))
                if *facts == Default::default()), "unexpected panel action {action:?}");
        }

        // A shorter card fits above its item and must touch the footprint without overlap.
        app.ui.as_mut().unwrap().cursor_moved(potion.center().map(f64::from));
        let short = tooltip_rect(&frame(&mut app).list, output_color, potion).expect("centered potion card");
        assert!(short.y > 0. && (short.bottom() - potion.y).abs() < 0.01, "{profile} potion {potion:?}, card {short:?}");

        let mut first = None;
        for (index, cursor) in points.into_iter().enumerate() {
            app.ui.as_mut().unwrap().cursor_moved(cursor.map(f64::from));
            let out = frame(&mut app);
            let ui = app.ui.as_mut().unwrap();
            let [drawn] = ui.quick.drawn.as_slice() else {
                panic!("{profile} pointer {cursor:?}, footprint {anchor:?}, expected one card, got {:?}", ui.quick.drawn);
            };
            // The body and the shortcut hints each have their own vertical padding.
            let height = (drawn.body.len() + drawn.hints.len()) as f32 * pitch + 2. * padding;
            let overlap = (height - anchor.y).max(0.);
            eprintln!(
                "{profile} pointer {cursor:?}, footprint {anchor:?}, pitch {pitch}, padding {padding} per block, \
                 expected height {height}, overlap {:.2} (expected {overlap:.2}), {drawn:?}",
                drawn.rect.bottom() - anchor.y,
            );
            assert_eq!(ui.panel.hovered_item(), Some(GUARD));
            assert_eq!(drawn.body.len(), 18, "ten shield rows, a blank, set title and six members");
            assert_eq!(drawn.hints, expected_hints, "insufficient strength, another shield equipped");
            let card = tooltip_rect(&out.list, output_color, anchor).expect("card centered at the installed item footprint");
            assert_eq!(card, drawn.rect, "painted background matches the hovered card");
            assert!((card.h - height).abs() < 0.01 && card.y >= 0. && card.bottom() <= EXTENT[1]);
            assert!((card.bottom() - anchor.y - overlap).abs() < 0.01, "only the top clamp can cause overlap");
            if let Some(first) = first {
                assert_eq!(first, card, "both ordinary hover points resolve to the same card");
            } else {
                first = Some(card);
            }
            for color in colors {
                assert!(out.list.quads.iter().any(|q| matches!(q.tex, draw::Tex::Glyphs) && q.tint == color
                    && card.contains([q.dst[0] + q.dst[2] * 0.5, q.dst[1] + q.dst[3] * 0.5])));
            }
            if index == 0 {
                if let Some(path) = output.as_ref() {
                    let mut rgba = vec![0; (WIDTH * HEIGHT * 4) as usize];
                    draw::raster(&out.list, ui.overlay.glyphs(), &mut rgba, WIDTH, HEIGHT);
                    std::fs::write(path.join(format!("combined-{profile}-1920x1080.rgba")), rgba).unwrap();
                }
                check_labels(ui, &out.list);
            }
        }
        app.ui.as_mut().unwrap().cursor_moved([-1., -1.]);
        assert!(tooltip_rect(&frame(&mut app).list, output_color, anchor).is_none());
        assert!(actions.try_recv().is_none(), "panel opens and hover stay local");
        assert!(app.gfx.is_none());
    }
}

use crate::inventory_actions::{BagBirth, CursorBirth, Ended, Failure, InventoryActions, Step};
use crate::live_items::Place;
use crate::presentation::Actions;
use d2_gs::{d2gs::WorldEvent, item_commands::{Cursor, ItemCommand, ItemGuid, SoundCue}};

const ID: u32 = 29;
const SOURCE: [u8; 2] = [1, 0];
const TARGET: [u8; 2] = [9, 0];

fn tape(hex: &str) -> ItemPacket {
    let bytes: Vec<_> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i+2],16).unwrap()).collect();
    let (packet, used) = d2_items::items::decode_item_packet(&bytes).unwrap().unwrap();
    assert_eq!(used, bytes.len());
    packet
}

fn lift() -> ItemPacket {
    tape("9d051e051d0000000001000000100080006510123237470782b14041e13f")
}

fn placed() -> ItemPacket {
    tape("9c0419051d000000100080006580123237470782b14041e13f")
}

fn bag_item(id: u32, at: [u8; 2], code: &[u8; 4]) -> ItemPacket {
    let [column,row] = at;
    let bits = item_bits(code,Location::Bag { column, row },ItemFlags::COMPACT_SAVE);
    ItemPacket { item_id: id, item: decode_item_bits(&bits.bytes), ..placed() }
}

struct BagGame {
    app: App,
    input: Actions,
    inv: InventoryActions,
    items: LiveItems,
}

impl BagGame {
    fn new() -> Self {
        let files = d2r_assets::gamefiles::require();
        let mut items = LiveItems::new(Some(Arc::new(ItemCatalog::load(&crate::classic_tables::ClassicFiles::new(files), "enUS"))));
        items.set_player(PLAYER);
        items.set_bag_size([10,4]);
        let mut inv = InventoryActions::new();
        inv.set_player(PLAYER);
        let (_publisher,presenter,input) = crate::presentation::channel();
        let mut app = App::new(presenter.shared,presenter.actions,Config { size: SIZE, ..Default::default() });
        app.present_trace = None;
        app.create_ui(Arc::new(std::sync::RwLock::new(d2r_ui::options::store::Store::memory())), None).unwrap();
        let mut g = Self { app,input,inv,items };
        let _ = g.server(bag_item(ID,SOURCE,b"sst "));
        g.publish();
        g.app.ui.as_mut().unwrap().toggle_inventory();
        assert!(g.app.ui.as_ref().unwrap().panel.is_open());
        g
    }

    fn server(&mut self, packet: ItemPacket) -> Step {
        self.items.apply(&packet);
        self.inv.on_world_event(&WorldEvent::Item(packet), &self.items, 1)
    }

    fn publish(&mut self) {
        let view = self.items.view();
        let births = view.items.iter().filter_map(|v| BagBirth::read(PLAYER,self.items.get(v.id)?)).collect();
        let cursor = self.inv.cursor();
        let ui = self.app.ui.as_mut().unwrap();
        ui.accept_snapshot(Snapshot {
            inventory: Some(view), bag_move_births: Some(births),
            cursor_item: self.items.confirmed_cursor_view(cursor),
            bag_drop_birth: CursorBirth::capture(PLAYER,cursor,&self.items),
            expansion: Some(true), ..Default::default()
        });
    }

    fn move_to(&mut self, cell: [u8;2]) {
        let ui=self.app.ui.as_mut().unwrap();
        let l=ui.layout.as_ref().unwrap();
        let at=l.transform(EXTENT).rect(l.grid.footprint(cell[0],cell[1],[1,1])).center();
        ui.cursor_moved(at.map(f64::from));
    }

    fn edge(&mut self, cell: [u8;2], down: bool) {
        self.move_to(cell);
        self.app.ui.as_mut().unwrap().left_button(down);
    }

    fn draw(&mut self) -> Vec<Action> {
        frame(&mut self.app);
        let actions: Vec<_> = std::iter::from_fn(|| self.input.try_recv()).collect();
        actions.into_iter().filter(|a| !matches!(a,Action::Wire(crate::wire::commands::WireCommand::TradeUiFacts(_)))).collect()
    }

    fn click(&mut self, cell: [u8;2]) -> Vec<Action> {
        self.edge(cell,true);
        assert!(self.draw().is_empty());
        self.edge(cell,false);
        self.draw()
    }

    fn dispatch(&mut self, action: Action) -> Step {
        self.inv.on_action(&action,&self.items,None,1,&|_| Ok(())).unwrap()
    }

    fn direct(&mut self) {
        let _ = self.server(lift());
        self.publish();
        assert_eq!(self.inv.cursor(),Cursor::Holding(ItemGuid(ID)));
        assert_eq!(self.app.ui.as_ref().unwrap().snapshot.cursor_item.as_ref().unwrap().size,Some([1,3]));
    }
}

fn wire(command: ItemCommand) -> Vec<u8> {
    let mut bytes=Vec::new();
    command.write(&mut bytes).unwrap();
    bytes
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_confirmed_direct_and_chained_requests() {
    for chained in [false,true] {
        let mut g=BagGame::new();
        let send = if chained {
            assert!(g.click(SOURCE).is_empty());
            let actions=g.click(TARGET);
            let [action @ Action::MoveBagItem { free_bag: true,.. }] = actions.as_slice() else { panic!("{actions:?}"); };
            let pick=g.dispatch(*action).send.unwrap();
            assert_eq!(wire(pick),[0x19,29,0,0,0]);
            assert_eq!(g.inv.cursor(),Cursor::Empty);
            g.inv.bag_pickup_written(pick);
            let result=g.server(lift());
            assert_eq!(result.cue,Some(SoundCue::PickUp));
            result.send.unwrap()
        } else {
            g.direct();
            let actions=g.click(TARGET);
            let [action @ Action::PlaceBagCursor(_)] = actions.as_slice() else { panic!("{actions:?}"); };
            g.dispatch(*action).send.unwrap()
        };
        assert_eq!(wire(send),[0x18,29,0,0,0,9,0,0,0,0,0,0,0,0,0,0,0]);
        assert_eq!(g.items.get(ID).unwrap().place,Place::Cursor);
        g.inv.bag_drop_written(send);
        let mut incomplete=placed();
        incomplete.item.location=None;
        incomplete.item.mode=None;
        assert_eq!(g.server(incomplete),Step::default());
        let reply=g.server(placed());
        assert_eq!(reply.report.unwrap().ended,Ended::Done);
        assert_eq!(reply.cue,Some(SoundCue::Place));
        assert_eq!(g.server(placed()),Step::default());
        g.publish();
        let snapshot=&g.app.ui.as_ref().unwrap().snapshot;
        assert!(snapshot.cursor_item.is_none());
        assert_eq!(snapshot.inventory.as_ref().unwrap().items.iter().find(|i| i.id==ID).unwrap().location,Location::Bag { column:9,row:0 });
    }
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_authoritative_correction_and_write_boundary() {
    for (written,target) in [(true,[4,1]),(false,TARGET)] {
        let mut g=BagGame::new();
        g.direct();
        let actions=g.click(TARGET);
        let [action @ Action::PlaceBagCursor(_)] = actions.as_slice() else { panic!("{actions:?}"); };
        let send=g.dispatch(*action).send.unwrap();
        if written {g.inv.bag_drop_written(send);}
        let reply=g.server(bag_item(ID,target,b"sst "));
        assert!(matches!(reply.report.unwrap().ended,Ended::Failed { failure: Failure::OwnershipLost,.. }));
        assert_eq!((reply.send,reply.cue,g.inv.cursor()),(None,None,Cursor::Empty));
        assert_eq!(g.items.get(ID).unwrap().place,Place::Bag { x: target[0],y: target[1] });
    }
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_destination_occupied_before_owned_lift() {
    let mut g=BagGame::new();
    assert!(g.click(SOURCE).is_empty());
    let actions=g.click(TARGET);
    let [action @ Action::MoveBagItem {free_bag:true,..}] = actions.as_slice() else { panic!("{actions:?}"); };
    let pick=g.dispatch(*action).send.unwrap();
    g.inv.bag_pickup_written(pick);
    let _=g.server(bag_item(99,TARGET,b"hp3 "));
    let next=g.server(lift());
    assert_eq!(next.send,None);
    assert!(matches!(next.report.unwrap().ended,Ended::Failed { failure: Failure::BagDestinationChanged,.. }));
    assert_eq!(g.inv.cursor(),Cursor::Holding(ItemGuid(ID)));
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_replacement_or_different_release_cell() {
    for replace in [false,true] {
        let mut g=BagGame::new();
        g.direct();
        g.edge(TARGET,true);
        assert!(g.draw().is_empty());
        if replace {
            let spawn=g.items.get(ID).unwrap().spawn;
            g.items.remove(ID);
            let _=g.inv.on_item_removed(ID,&g.items,1);
            let _=g.server(lift());
            assert_ne!(g.items.get(ID).unwrap().spawn,spawn);
            g.publish();
        }
        g.edge(if replace {TARGET} else {[5,0]},false);
        assert!(g.draw().is_empty());
    }
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_coalesced_press_and_release_respect_the_cell() {
    let mut g=BagGame::new();
    g.direct();
    g.edge(TARGET,true);
    g.edge([5,0],false);
    assert!(g.draw().is_empty(),"a coalesced release over a different cell must retire this bag click");
    g.edge(TARGET,true);
    g.edge(TARGET,false);
    assert!(matches!(g.draw().as_slice(),[Action::PlaceBagCursor(_)]));
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_focus_loss_retires_pending_placement() {
    let mut g=BagGame::new();
    g.direct();
    g.edge(TARGET,true);
    assert!(g.draw().is_empty());
    let ui=g.app.ui.as_mut().unwrap();
    ui.left_button(false);
    ui.discard_presses("focus-loss");
    assert!(g.draw().is_empty(),"regaining focus before the next overlay frame cannot release a bag placement");
    assert!(matches!(g.click(TARGET).as_slice(),[Action::PlaceBagCursor(_)]));
}


#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_queued_click_uses_original_birth_and_physical_release() {
    let mut g=BagGame::new();
    g.direct();
    g.edge(TARGET,true);
    let initial=g.items.get(ID).unwrap().spawn;
    g.items.remove(ID);
    let _=g.inv.on_item_removed(ID,&g.items,1);
    let _=g.server(lift());
    g.publish();
    assert_ne!(g.items.get(ID).unwrap().spawn,initial);
    g.edge(TARGET,false);
    assert!(g.draw().is_empty(),"queued press must not bind to a replacement");
    g.edge(TARGET,true);
    assert!(g.draw().is_empty());
    g.edge([5,0],false);
    g.move_to(TARGET);
    assert!(g.draw().is_empty(),"moving back after release cannot place the item");

    g.edge(TARGET,true);
    let ui=g.app.ui.as_mut().unwrap();
    let [x,y]=ui.cursor;
    ui.cursor_moved([f64::from(x)+1.,f64::from(y)+1.]);
    ui.left_button(false);
    assert!(matches!(g.draw().as_slice(),[Action::PlaceBagCursor(_)]),"movement inside the cell preserves the click");
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_local_carry_coalesced_release_and_same_birth_restore() {
    let mut g=BagGame::new();
    assert!(g.click(SOURCE).is_empty());
    g.edge(TARGET,true);
    g.edge([5,0],false);
    assert!(g.draw().is_empty(),"a coalesced release over another cell cannot start the bag pickup");

    assert_eq!(g.app.ui.as_ref().unwrap().bag_pick.map(|birth| birth.id),Some(ID));
    let actions=g.click(TARGET);
    let [action @ Action::MoveBagItem { free_bag:true,.. }]=actions.as_slice() else { panic!("{actions:?}"); };
    let pick=g.dispatch(*action).send.unwrap();
    g.inv.bag_pickup_written(pick);
    let put=g.server(lift()).send.unwrap();
    g.inv.bag_drop_written(put);
    let rejected=g.inv.on_event_message(14,&g.items,2);
    let restore=rejected.send.unwrap();
    assert_eq!(wire(restore),[0x18,29,0,0,0,1,0,0,0,0,0,0,0,0,0,0,0]);
    g.inv.bag_drop_written(restore);
    let step=g.server(bag_item(ID,SOURCE,b"sst "));
    assert_eq!(g.items.get(ID).unwrap().place,Place::Bag {x:1,y:0});
    assert_eq!(g.inv.cursor(),Cursor::Empty);
    assert_eq!(step.send,None);
    assert_eq!(step.cue,Some(SoundCue::Place));
    assert_eq!(step.report.unwrap().ended,Ended::Done);
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_occupied_target_keeps_ordinary_swap() {
    let mut g=BagGame::new();
    g.direct();
    let _=g.server(bag_item(99,TARGET,b"hp3 "));
    g.publish();
    let actions=g.click(TARGET);
    let [action @ Action::PlaceBagTarget { item_id:ID,column:9,row:0 }]=actions.as_slice() else { panic!("{actions:?}"); };
    assert!(matches!(g.dispatch(*action).send,Some(ItemCommand::SwapCursorWithStored {
        cursor:ItemGuid(ID), stored:ItemGuid(99),..
    })));
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_compact_backend_fixture_keeps_unknown_footprint_unresolved() {
    use d2_gs::item_commands::{GridCell, ItemEvent, ItemInteraction, Outcome, StoragePage};
    let compact_id=0x5566_7788;
    let held=tape("9d0519108877665500010000001000a0006510248217a70702");
    let stored=tape("9c041410887766551000a0006500468217a70702");
    let mut g=BagGame::new();
    let _=g.server(held.clone());
    g.publish();
    assert_eq!(g.inv.cursor(),Cursor::Holding(ItemGuid(compact_id)));
    let item=g.items.get(compact_id).unwrap();
    assert_eq!(item.code.as_ref().unwrap().as_str(),"xqz");
    assert_eq!(g.app.ui.as_ref().unwrap().snapshot.cursor_item.as_ref().unwrap().size,None);
    // The older backend used synthetic item data. Its checked cell and wire exchange
    // are meaningful independently from the installed client's display footprint.
    let mut guard=ItemInteraction::new();
    guard.set_player(PLAYER);
    assert_eq!(guard.on_item_event(&ItemEvent::from_packet(&held)),None);
    let command=ItemCommand::PlaceCursorItem {item:ItemGuid(compact_id),cell:GridCell{x:3,y:2},page:StoragePage::Inventory};
    assert_eq!(guard.request(command,1),Ok(command));
    assert_eq!(wire(command),[0x18,0x88,0x77,0x66,0x55,3,0,0,0,2,0,0,0,0,0,0,0]);
    assert_eq!(guard.on_item_event(&ItemEvent::from_packet(&stored)).unwrap().outcome,Outcome::Confirmed);
    assert_eq!(guard.on_item_event(&ItemEvent::from_packet(&stored)),None);
    let _=g.server(stored);
    assert_eq!(g.items.get(compact_id).unwrap().place,Place::Bag {x:3,y:2});
}

#[test]
#[ignore = "requires the installed English inventory profile and item tables"]
fn displayed_bag_selection_can_still_request_an_empty_equipment_slot() {
    let mut g=BagGame::new();
    assert!(g.click(SOURCE).is_empty());
    let ui=g.app.ui.as_mut().unwrap();
    let l=ui.layout.as_ref().unwrap();
    let slot=l.slots.iter().find(|s| s.body_loc==body_loc::RIGHT_ARM).unwrap();
    let point=l.transform(EXTENT).rect(slot.rect).center();
    ui.cursor_moved(point.map(f64::from));
    ui.left_button(true);
    assert!(g.draw().is_empty());
    g.app.ui.as_mut().unwrap().left_button(false);
    let actions=g.draw();
    let [action @ Action::MoveBagItem { request,.. }]=actions.as_slice() else { panic!("{actions:?}"); };
    assert_eq!(request.to,Location::Equipment(body_loc::RIGHT_ARM));
    assert!(matches!(g.dispatch(*action).send,Some(ItemCommand::PickUpStoredItem {item:ItemGuid(ID)})));
}
