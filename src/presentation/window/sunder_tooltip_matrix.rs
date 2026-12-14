//! Full 18-charm Sunder tooltip matrix (item level off and on) for installed D2R 95032 assets.
//!
//! Renders every Original, Latent, and Renewed Sunder Charm from installed `uniqueitems.txt` and
//! `itemstatcost.txt` tables, checking both `show_item_level = false` and `show_item_level = true`
//! on CPU and in isolated Windows DX12 GPU readback (`D2R_UI_DUMP_DIR` or `SUNDER_TOOLTIP_GPU_DUMP`).
use super::{EXTENT, Point, Tables, build_item_tooltip_lines, open_inventory, point_rect, tooltip_private::Bits};
use crate::inventory_actions::{BagBirth, ItemRules, PlayerStats};
use crate::item_requirements::RequirementViews;
use crate::live_items::LiveItems;
use crate::merchant_price_view::PriceWire;
use crate::presentation::{Snapshot, WeaponSet};
use crate::server_stats::ServerColumns;
use crate::world::PlayerHud;
use d2_items::item_stats::{StatDefs, parse_itemstatcost};
use d2_items::items::{ItemFlags, ItemPacket, decode_item_packet};
use d2_tables::table::Table;
use d2r_assets::item_catalog::{CatalogFiles, ITEMSTATCOST, ItemCatalog, STRING_FILES, UNIQUEITEMS};
use d2r_ui::advanced_stats_panel::{ITEM_MODIFIERS, format_value, strings_en};
use d2r_ui::item_tooltip::{self, Tint};
use std::collections::BTreeSet;
use std::sync::Arc;

type Property = (u16, i32, &'static str);

/// Element family of Sunder Charms: Original, Latent, and Renewed rows in `uniqueitems.txt`.
#[derive(Clone, Copy, Debug)]
struct Family {
    element: &'static str,
    rows: [u16; 3],
    rolls: [i32; 3],
    effect: Property,
    penalty_stat: u16,
    penalty_key: &'static str,
    pierce: Property,
}

const FAMILIES: [Family; 6] = [
    Family {
        element: "cold",
        rows: [401, 426, 427],
        rolls: [-80, -71, -70],
        effect: (187, 300, "ModItemMonColdSunder"),
        penalty_stat: 43,
        penalty_key: "ModStr1k",
        pierce: (335, 8, "Moditemenrescoldsk"),
    },
    Family {
        element: "fire",
        rows: [402, 428, 433],
        rolls: [-90, -71, -70],
        effect: (189, 300, "ModItemMonFireSunder"),
        penalty_stat: 39,
        penalty_key: "ModStr1j",
        pierce: (333, 8, "Moditemenresfiresk"),
    },
    Family {
        element: "lightning",
        rows: [403, 429, 434],
        rolls: [-89, -70, -70],
        effect: (190, 300, "ModItemMonLightSunder"),
        penalty_stat: 41,
        penalty_key: "ModStr1l",
        pierce: (334, 8, "Moditemenresltngsk"),
    },
    Family {
        element: "poison",
        rows: [404, 430, 435],
        rolls: [-88, -72, -70],
        effect: (191, 300, "ModItemMonPoisonSunder"),
        penalty_stat: 45,
        penalty_key: "ModStr1n",
        pierce: (336, 8, "Moditemenrespoissk"),
    },
    Family {
        element: "physical",
        rows: [405, 431, 436],
        rolls: [-20, -11, -10],
        effect: (192, 300, "ModItemMonPhysicalSunder"),
        penalty_stat: 36,
        penalty_key: "ModStr2uPercentNegative",
        pierce: (366, 8, "ModStrDamPierce"),
    },
    Family {
        element: "magic",
        rows: [406, 432, 437],
        rolls: [-50, -46, -45],
        effect: (193, 300, "ModItemMonMagicSunder"),
        penalty_stat: 37,
        penalty_key: "ModStr1m",
        pierce: (358, 8, "ModStrMagPierce"),
    },
];

const TIER_NAMES: [&str; 3] = ["original", "latent", "renewed"];

#[derive(Clone, Debug)]
struct CharmSpec {
    element: &'static str,
    tier: &'static str,
    row: u16,
    roll: i32,
    renewed: bool,
    properties: Vec<Property>,
}

fn all_charm_specs() -> Vec<CharmSpec> {
    let mut out = Vec::with_capacity(18);
    for family in FAMILIES {
        for (tier_idx, (row, roll)) in family.rows.into_iter().zip(family.rolls).enumerate() {
            let renewed = tier_idx == 2;
            let cost = (family.penalty_stat, roll, family.penalty_key);
            let properties = if renewed {
                let reduction = (34, 10, "ModStr2u");
                let [a, b] = if family.penalty_stat == 36 { [reduction, cost] } else { [cost, reduction] };
                vec![
                    family.effect,
                    (99, 24, "ModStr4p"),
                    family.pierce,
                    (9, 49, "ModStr1e"),
                    a,
                    b,
                    (80, 19, "ModStr1x"),
                ]
            } else {
                vec![family.effect, cost]
            };
            out.push(CharmSpec {
                element: family.element,
                tier: TIER_NAMES[tier_idx],
                row,
                roll,
                renewed,
                properties,
            });
        }
    }
    out
}

struct CompiledStatFiles<'a> {
    files: &'a dyn CatalogFiles,
    stats: String,
}

impl CatalogFiles for CompiledStatFiles<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        if path == ITEMSTATCOST {
            Ok(self.stats.as_bytes().to_vec())
        } else {
            self.files.read(path)
        }
    }

    fn contains(&self, path: &str) -> bool {
        self.files.contains(path)
    }
}

impl d2r_ui::assets::Files for CompiledStatFiles<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        CatalogFiles::read(self, path)
    }
}

fn read_table(files: &dyn CatalogFiles, path: &str) -> Table {
    let bytes = files.read(path).unwrap();
    Table::parse(path, bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
}

fn compiled_stats(files: &dyn CatalogFiles) -> String {
    let table = read_table(files, ITEMSTATCOST);
    let id_col = table.col("*ID").unwrap();
    let mut text = table.header.join("\t");
    for (index, record) in table.records().into_iter().enumerate() {
        let mut cells = record.to_vec();
        cells[id_col] = index.to_string();
        text.push('\n');
        text.push_str(&cells.join("\t"));
    }
    text
}

fn build_charm_packet(defs: &StatDefs, row: u16, code: &[u8; 4], properties: &[Property]) -> ItemPacket {
    let mut bits = Bits::default();
    let flags = ItemFlags::ITEM | ItemFlags::IDENTIFIED | ItemFlags::JUST_SAVED;
    for (value, width) in [
        (flags, 32),
        (101, 10),
        (0, 15),
        (1, 3),
        (u32::from_le_bytes(*code), 32),
        (0, 3),
        (83, 7),
        (7, 4),
        (1, 1),
        (2, 3),
        (0, 1),
        (row.into(), 12),
    ] {
        bits.push(value, width);
    }
    let mut stats = properties.to_vec();
    stats.sort_unstable_by_key(|s| s.0);
    for (id, value, _) in stats {
        bits.push(id.into(), 9);
        bits.value(defs, id, value.into());
    }
    bits.push(511, 9);
    let mut bytes = vec![0x9c, 4, (8 + bits.bytes.len()).try_into().unwrap(), 0];
    bytes.extend(u32::from(row).to_le_bytes());
    bytes.extend(bits.bytes);
    let (packet, used) = decode_item_packet(&bytes).unwrap().unwrap();
    assert_eq!(used, bytes.len());
    packet
}

fn dump_dir_from_env() -> std::path::PathBuf {
    let raw = std::env::var_os("D2R_UI_DUMP_DIR")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("SUNDER_TOOLTIP_GPU_DUMP").filter(|v| !v.is_empty()))
        .expect("set D2R_UI_DUMP_DIR or SUNDER_TOOLTIP_GPU_DUMP");
    let dir = std::path::PathBuf::from(raw);
    assert!(dir.is_absolute(), "dump directory must be absolute: {}", dir.display());
    dir
}

fn run_matrix(geometry: bool, mut capture: impl FnMut(&mut super::App, &CharmSpec, bool, &[(String, Tint)])) {
    use d2r_ui::options::store::gameplay::ids::SHOW_ITEM_LEVEL;

    let files = d2r_assets::gamefiles::require();
    assert_eq!(crate::native_profile::installed_profile().unwrap().build, 95032);
    assert!(super::item_tooltip_parity());
    let source = CompiledStatFiles { files, stats: compiled_stats(files) };
    let defs = parse_itemstatcost(&source.stats).unwrap();
    let catalog = Arc::new(ItemCatalog::load(&source, "enUS"));
    let tables = Tables::load(&source);
    let rules = ItemRules::load(&source);
    let mut requirements = RequirementViews::load();
    let strings = |path| strings_en(&String::from_utf8(source.read(path).unwrap()).unwrap()).unwrap();
    let names = strings(STRING_FILES[0]);
    let modifiers = strings(ITEM_MODIFIERS);
    let ui = strings("data/local/lng/strings/ui.json");
    let unique = read_table(files, UNIQUEITEMS);
    let records = unique.records();
    let required = item_tooltip::fill(&modifiers["ItemStats1p"], &[75]);
    let caption = ui.get("ClientItemLevel").map_or("Item Level", String::as_str);

    let mut items = LiveItems::with_server_columns(Some(catalog), &ServerColumns::Installed);
    items.set_player(1);
    let mut wire = PriceWire::default();
    let mut overlay: Option<(Box<super::App>, crate::presentation::Publisher, crate::presentation::Actions)> = None;
    let mut checked = BTreeSet::new();

    for spec in all_charm_specs() {
        let record = records[usize::from(spec.row)];
        let cell = |key| unique.get(record, key);
        assert_eq!(cell("*ID").parse::<u16>().unwrap(), spec.row);
        assert_eq!(cell("code"), if spec.renewed { "cs2" } else { "cm3" });
        assert_eq!(cell("lvl req"), "75");
        let code = if spec.renewed { b"cs2 " } else { b"cm3 " };
        let packet = build_charm_packet(&defs, spec.row, code, &spec.properties);
        items.apply(&packet);
        wire.on_item(&packet, &items);
        let bag = items.view();
        let [item] = bag.items.as_slice() else {
            panic!("expected one bag item for row {}", spec.row);
        };
        assert_eq!(item.hover.item_level, Some(83));
        let player = PlayerStats { class: Some(0), level: Some(75), strength: Some(50), dexterity: Some(50) };
        let view = requirements
            .publish(Some(&rules), &items, Some(1), player, &[(0, 50), (2, 50)], Some(true), None, &|i| wire.header(i))
            .unwrap();
        let mut base_expected = vec![
            (names[cell("index")].clone(), Tint::Unique),
            (names["cm3"].clone(), Tint::Unique),
            (modifiers["Charmdes"].clone(), Tint::Default),
            (required.clone(), Tint::Default),
        ];
        base_expected.extend(spec.properties.iter().map(|&(id, value, key)| {
            let displayed = if id == 36 { -value } else { value };
            (format_value(&modifiers[key], displayed).unwrap(), Tint::Magic)
        }));
        if geometry {
            let birth = BagBirth::read(1, items.get(item.id).unwrap()).unwrap();
            let scene = Snapshot {
                hud: PlayerHud {
                    character_name: "Tooltip".into(),
                    class: Some(0),
                    attributes: [(0, 50), (2, 50), (12, 75)].into(),
                    ..Default::default()
                },
                inventory: Some(bag.clone()),
                bag_move_births: Some(Arc::from([birth])),
                bag_belt_cursor_empty: true,
                belt: Some(items.belt_view()),
                item_requirements: Some(view.clone()),
                difficulty: Some(0),
                expansion: Some(true),
                weapon_set: Some(WeaponSet::One),
                stat_totals: vec![(0, 50), (2, 50)],
                ..Default::default()
            };
            if let Some((app, publisher, _)) = overlay.as_mut() {
                publisher.publish(scene);
                app.ui.as_mut().unwrap().accept_snapshot(app.shared.take_latest().unwrap());
            } else {
                let (mut app, publisher, actions) = open_inventory(scene);
                app.ui.as_mut().unwrap().tables = Tables::load(&source);
                overlay = Some((Box::new(app), publisher, actions));
            }
        }
        for show_item_level in [false, true] {
            let lines = build_item_tooltip_lines(
                item,
                false,
                show_item_level,
                Some(&bag),
                &tables,
                Some(0),
                Some(75),
                tables.class_table_name(0),
                Some(0),
                Some(&view),
                &ui,
                &|key| tables.item_modifier(key),
            );
            let mut body = base_expected.clone();
            if show_item_level {
                body.insert(2, (format!("{caption}: 83"), Tint::Default));
            }
            let actual: Vec<_> = item_tooltip::rows(&lines).into_iter().map(|(s, t)| (s.to_owned(), t)).collect();
            assert_eq!(actual, body, "row {} show_item_level={show_item_level}", spec.row);
            if let Some((app, _, actions)) = overlay.as_mut() {
                let state = app.ui.as_mut().unwrap();
                let cursor = point_rect(state, Point::Bag(item.id)).unwrap().center();
                state.cursor_moved(cursor.map(f64::from));
                let store = &state.overlay.options.store;
                store.write().unwrap().set(SHOW_ITEM_LEVEL, show_item_level.into());
                assert_eq!(super::item_level_enabled(store), show_item_level);
                let _ = super::combined_panel_preview::frame(app);
                let state = app.ui.as_ref().unwrap();
                assert_eq!(state.panel.hovered_item(), Some(item.id));
                let [card] = state.quick.drawn.as_slice() else {
                    panic!("expected one card for row {} show_item_level={show_item_level}", spec.row);
                };
                assert_eq!(card.body, body.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>());
                let r = card.rect;
                assert!(r.w > 0. && r.h > 0. && r.x >= 0. && r.y >= 0. && r.x + r.w <= EXTENT[0] && r.y + r.h <= EXTENT[1]);
                capture(app, &spec, show_item_level, &body);
                while let Some(action) = actions.try_recv() {
                    assert!(matches!(action, super::Action::Wire(crate::wire::commands::WireCommand::TradeUiFacts(_))));
                }
            }
            assert!(checked.insert((spec.row, show_item_level)));
        }
        items.remove(item.id);
    }
    assert_eq!(checked.len(), 36);
}

#[test]
fn sunder_tooltip_matrix_spec_covers_all_eighteen_charms() {
    let specs = all_charm_specs();
    assert_eq!(specs.len(), 18);
    let unique_rows: BTreeSet<u16> = specs.iter().map(|s| s.row).collect();
    assert_eq!(unique_rows.len(), 18);
    let renewed_count = specs.iter().filter(|s| s.renewed).count();
    assert_eq!(renewed_count, 6);
    for spec in &specs {
        let expected_props = if spec.renewed { 7 } else { 2 };
        assert_eq!(spec.properties.len(), expected_props, "row {}", spec.row);
        assert!(spec.roll < 0, "row {} penalty roll must be negative", spec.row);
    }
}

#[test]
#[ignore = "requires installed D2R 95032 tables (D2R_GAME_FILES)"]
fn installed_sunder_tooltip_matrix_off_and_on() {
    run_matrix(false, |_, _, _, _| {});
}

#[cfg(all(windows, feature = "world"))]
#[test]
#[ignore = "requires installed D2R 95032 tables, Windows DX12, and D2R_UI_DUMP_DIR"]
fn installed_sunder_tooltip_matrix_dx12() {
    use serde_json::json;
    use std::fs;

    const W: u32 = 1920;
    const H: u32 = 1080;
    assert_eq!(EXTENT, [W as f32, H as f32]);
    let dir = dump_dir_from_env();
    fs::create_dir_all(&dir).expect("create dump directory");
    d2r_assets::gamefiles::require();
    assert_eq!(crate::native_profile::installed_profile().unwrap().build, 95032);

    let instance = wgpu::Instance::new(crate::presentation::ui_instance_descriptor());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .expect("DX12 adapter");
    let info = adapter.get_info();
    assert_eq!(info.backend, wgpu::Backend::Dx12);
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
    eprintln!("sunder tooltip matrix DX12 adapter {} driver {}", info.name, info.driver);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("sunder tooltip matrix"),
        ..Default::default()
    }))
    .expect("DX12 device");
    let mut renderer = d2r_ui::gpu::Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
    let background = [40u8, 40, 40, 255].repeat((W * H) as usize);
    let mut captures = Vec::new();
    let rgb = |color: [f32; 4]| [0, 1, 2].map(|i| (color[i] * 255.).round() as u8);

    run_matrix(true, |app, spec, show_item_level, expected| {
        let state = app.ui.as_mut().unwrap();
        let rect = state.quick.drawn[0].rect;
        let look = item_tooltip::Look::from_assets(&state.overlay.assets);
        let border = rgb(look.border.expect("installed tooltip border"));
        let (mut line_h, mut pad) = (0f32, [0f32; 4]);
        let _ = state.overlay.custom(&d2r_ui::ui::Input::default(), W, H, |u| {
            line_h = u.line_h(&look.font);
            pad = look.padding.map(|p| u.px(p));
        });
        let body_h = item_tooltip::block_h(expected.len(), line_h, pad);
        let divider_y = (rect.y + body_h).round() as u32;
        let [x, y, w, h] = rect.arr().map(f64::from);
        let (left, top, right, bottom) = (x.ceil() as u32, y.ceil() as u32, (x + w).floor() as u32, (y + h).floor() as u32);
        let tag = if show_item_level { "on" } else { "off" };
        let mut previous: Option<Vec<u8>> = None;
        for frame_idx in 0..2 {
            let out = super::combined_panel_preview::frame(app);
            let ui = app.ui.as_ref().unwrap();
            assert_eq!(super::item_level_enabled(&ui.overlay.options.store), show_item_level);
            let [card] = ui.quick.drawn.as_slice() else {
                panic!("expected one tooltip card for row {} ({tag})", spec.row);
            };
            assert!(card.body.iter().eq(expected.iter().map(|(text, _)| text)));
            let rgba = renderer
                .composite_rgba(&device, &queue, &background, W, H, &out.list, ui.overlay.glyphs())
                .expect("read back tooltip overlay");
            let offset = |px: u32, py: u32| ((py * W + px) * 4) as usize;
            let near = |px: u32, py: u32, want: [u8; 3], tolerance: u8| {
                let at = offset(px, py);
                (0..3).all(|c| rgba[at + c].abs_diff(want[c]) <= tolerance)
            };
            let (mx, my) = ((x + w / 2.) as u32, (y + h / 2.) as u32);
            for (px, py) in [
                ((x + 0.5) as u32, my),
                ((x + w - 0.5) as u32, my),
                (mx, (y + 0.5) as u32),
                (mx, (y + h - 0.5) as u32),
                (mx, divider_y),
            ] {
                assert!(near(px, py, border, 8), "missing border or divider on row {} ({tag}) at {px},{py}", spec.row);
            }
            let mut ink = Vec::new();
            for (i, tint) in expected.iter().map(|(_, t)| *t).chain([Tint::Substring]).enumerate() {
                let start = rect.y + pad[1] + if i == expected.len() { body_h } else { line_h * i as f32 };
                let (x0, x1) = (left + 3, right - 3);
                let (y0, y1) = (start.ceil() as u32, (start + line_h).floor() as u32);
                let color = rgb(look.color(tint));
                let count: usize = (y0..y1).map(|py| (x0..x1).filter(|&px| near(px, py, color, 3)).count()).sum();
                assert!(count >= 20, "row {} ({tag}) frame {frame_idx} line {i}: {count} foreground pixels", spec.row);
                ink.push(count);
            }
            let crop: Vec<u8> = (top..bottom).flat_map(|py| rgba[offset(left, py)..offset(right, py)].iter().copied()).collect();
            if let Some(first) = previous.replace(crop) {
                assert!(previous.as_ref() == Some(&first), "unstable tooltip pixels for row {} ({tag})", spec.row);
            } else {
                let file = format!("sunder_{}_{tag}_1920x1080.rgba", spec.row);
                fs::write(dir.join(&file), &rgba).unwrap();
                captures.push(json!({
                    "row": spec.row,
                    "element": spec.element,
                    "tier": spec.tier,
                    "show_item_level": show_item_level,
                    "file": file,
                    "body": card.body,
                    "hints": card.hints,
                    "rect": [x, y, w, h],
                    "ink": ink,
                    "border": border,
                    "divider_y": divider_y,
                }));
            }
        }
    });
    assert_eq!(captures.len(), 36);
    let report = json!({
        "build": 95032,
        "backend": "Dx12",
        "width": W,
        "height": H,
        "level": 75,
        "charm_count": 18,
        "modes": ["off", "on"],
        "large_font": true,
        "captures": captures,
    });
    fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&report).unwrap()).unwrap();
}
