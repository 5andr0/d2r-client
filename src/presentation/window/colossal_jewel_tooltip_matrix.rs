//! Six-jewel Colossal Jewel tooltip matrix (unidentified, item level off, and item level on).
//!
//! Renders all six Colossal Jewels (`cjw`, `uniqueitems.txt` rows 420..=425) from installed
//! tables, checking unidentified presentation and identified tooltips with `show_item_level`
//! both off and on on CPU and in isolated Windows DX12 GPU readback (`D2R_UI_DUMP_DIR`).
use super::{EXTENT, Point, Tables, build_item_tooltip_lines, open_inventory, point_rect, tooltip_private::Bits};
use crate::inventory_actions::{BagBirth, ItemRules, PlayerStats};
use crate::item_requirements::RequirementViews;
use crate::live_items::LiveItems;
use crate::merchant_price_view::PriceWire;
use crate::presentation::{Snapshot, WeaponSet};
use crate::server_stats::ServerColumns;
use crate::world::PlayerHud;
use d2_items::items::{ItemFlags, ItemPacket, decode_item_packet};
use d2_tables::table::Table;
use d2r_assets::item_catalog::{CatalogFiles, ITEMSTATCOST, ItemCatalog, UNIQUEITEMS};
use d2r_ui::advanced_stats_panel::strings_en;
use d2r_ui::item_tooltip::{self, Tint};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
struct ColossalSpec {
    row: u16,
    title: &'static str,
    element: &'static str,
    proc_skill: u32,
    proc_level: u32,
    proc_spell: &'static str,
    mastery_stat: u16,
    pierce_stat: u16,
    damage_line: &'static str,
}

const COLOSSAL_SPECS: [ColossalSpec; 6] = [
    ColossalSpec {
        row: 420,
        title: "Defender's Bile",
        element: "Poison",
        proc_skill: 68,
        proc_level: 25,
        proc_spell: "Bone Armor",
        mastery_stat: 332,
        pierce_stat: 336,
        damage_line: "+95 poison damage over 1 second",
    },
    ColossalSpec {
        row: 421,
        title: "Guardian's Thunder",
        element: "Lightning",
        proc_skill: 235,
        proc_level: 25,
        proc_spell: "Cyclone Armor",
        mastery_stat: 330,
        pierce_stat: 334,
        damage_line: "Adds 1-75 lightning damage",
    },
    ColossalSpec {
        row: 422,
        title: "Protector's Frost",
        element: "Cold",
        proc_skill: 40,
        proc_level: 25,
        proc_spell: "Frozen Armor",
        mastery_stat: 331,
        pierce_stat: 335,
        damage_line: "Adds 10-30 cold damage",
    },
    ColossalSpec {
        row: 423,
        title: "Defender's Fire",
        element: "Fire",
        proc_skill: 46,
        proc_level: 25,
        proc_spell: "Blaze",
        mastery_stat: 329,
        pierce_stat: 333,
        damage_line: "Adds 20-60 fire damage",
    },
    ColossalSpec {
        row: 424,
        title: "Protector's Stone",
        element: "Physical",
        proc_skill: 267,
        proc_level: 15,
        proc_spell: "Fade",
        mastery_stat: 17,
        pierce_stat: 366,
        damage_line: "Adds 10-30 damage",
    },
    ColossalSpec {
        row: 425,
        title: "Guardian's Light",
        element: "Magic",
        proc_skill: 387,
        proc_level: 25,
        proc_spell: "Psychic Ward",
        mastery_stat: 357,
        pierce_stat: 358,
        damage_line: "Adds 15-35 magic damage",
    },
];

const JEWEL_ILVL: u32 = 110;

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

fn build_jewel_packet(spec: &ColossalSpec, identified: bool) -> ItemPacket {
    let mut bits = Bits::default();
    let base_flags = ItemFlags::ITEM | ItemFlags::JUST_SAVED;
    let flags = if identified { base_flags | ItemFlags::IDENTIFIED } else { base_flags };
    for (value, width) in [
        (flags, 32),
        (101, 10),
        (0, 15),
        (1, 3),
        (u32::from_le_bytes(*b"cjw "), 32),
        (0, 3),
        (JEWEL_ILVL, 7),
        (7, 4),
        (0, 2),
    ] {
        bits.push(value, width);
    }
    if identified {
        let param = (spec.proc_skill << 6) | spec.proc_level;
        bits.push(u32::from(spec.row), 12);
        match spec.row {
            420 => {
                bits.push(57, 9);
                bits.push(975, 10);
                bits.push(975, 10);
                bits.push(25, 9);
            }
            421 => {
                bits.push(50, 9);
                bits.push(1, 6);
                bits.push(75, 10);
            }
            422 => {
                bits.push(54, 9);
                bits.push(10, 8);
                bits.push(30, 9);
                bits.push(125, 8);
            }
            423 => {
                bits.push(48, 9);
                bits.push(20, 8);
                bits.push(60, 9);
            }
            424 => {
                bits.push(17, 9);
                bits.push(41, 9);
                bits.push(41, 9);
                bits.push(21, 9);
                bits.push(10, 6);
                bits.push(22, 9);
                bits.push(30, 7);
            }
            425 => {
                bits.push(52, 9);
                bits.push(15, 8);
                bits.push(35, 9);
            }
            _ => unreachable!(),
        }
        // Gold find +37%, Magic find +23%, Experience +4% (with SaveAdd offsets in native itemstatcost).
        bits.push(79, 9);
        bits.push(137, 9);
        bits.push(80, 9);
        bits.push(123, 8);
        bits.push(85, 9);
        bits.push(54, 9);
        // 1% chance to cast proc skill when struck.
        bits.push(201, 9);
        bits.push(param, 16);
        bits.push(1, 7);
        if spec.mastery_stat != 17 {
            bits.push(u32::from(spec.mastery_stat), 9);
            bits.push(57, 9);
        }
        bits.push(u32::from(spec.pierce_stat), 9);
        bits.push(9, 8);
        bits.push(511, 9);
    }
    let mut bytes = vec![0x9c, 4, (8 + bits.bytes.len()).try_into().unwrap(), 0];
    let item_id = if identified { u32::from(spec.row) } else { u32::from(spec.row) + 1000 };
    bytes.extend(item_id.to_le_bytes());
    bytes.extend(bits.bytes);
    let (packet, used) = decode_item_packet(&bytes).unwrap().unwrap();
    assert_eq!(used, bytes.len());
    packet
}

fn dump_dir_from_env() -> std::path::PathBuf {
    let raw = std::env::var_os("D2R_UI_DUMP_DIR")
        .filter(|v| !v.is_empty())
        .expect("set D2R_UI_DUMP_DIR");
    let dir = std::path::PathBuf::from(raw);
    assert!(dir.is_absolute(), "dump directory must be absolute: {}", dir.display());
    dir
}

fn verify_identified_body(spec: &ColossalSpec, lines: &[(String, Tint)], show_item_level: bool, caption: &str) {
    assert_eq!(lines[0], (spec.title.to_owned(), Tint::Unique), "row {} title", spec.row);
    assert_eq!(lines[1], ("Jewel".to_owned(), Tint::Unique), "row {} base name", spec.row);
    let has_ilvl = lines.iter().any(|(text, _)| text == &format!("{caption}: {JEWEL_ILVL}"));
    assert_eq!(has_ilvl, show_item_level, "row {} ilvl visibility={show_item_level}", spec.row);
    assert!(lines.iter().any(|(text, _)| text == "Required Level: 75"), "row {} req level: {lines:?}", spec.row);
    let proc_line = format!("1% Chance to cast level {} {} when struck", spec.proc_level, spec.proc_spell);
    assert!(lines.iter().any(|(text, _)| text == &proc_line), "row {} proc: {lines:?}", spec.row);
    let has_damage = lines
        .iter()
        .any(|(text, _)| text == spec.damage_line || (spec.row == 420 && text.strip_suffix('s') == Some(spec.damage_line)));
    assert!(has_damage, "row {} damage: {lines:?}", spec.row);
    let (bonus, resist) = if spec.row == 424 {
        ("+41% Enhanced Damage".to_owned(), "Physical Damage")
    } else {
        (format!("+7% to {} Skill Damage", spec.element), spec.element)
    };
    assert!(lines.iter().any(|(text, _)| text == &bonus), "row {} bonus: {lines:?}", spec.row);
    let pierce_line = format!("-9% to Enemy {resist} Resistance");
    assert!(lines.iter().any(|(text, _)| text == &pierce_line), "row {} pierce: {lines:?}", spec.row);
    for common in [
        "+4% to Experience Gained",
        "37% Extra Gold from Monsters",
        "23% Better Chance of Getting Magic Items",
    ] {
        assert!(lines.iter().any(|(text, _)| text == common), "row {} missing {common}: {lines:?}", spec.row);
    }
}

fn run_matrix(
    geometry: bool,
    mut capture: impl FnMut(&mut super::App, &ColossalSpec, bool, bool, &[(String, Tint)]),
) {
    use d2r_ui::options::store::gameplay::ids::SHOW_ITEM_LEVEL;

    let files = d2r_assets::gamefiles::require();
    let source = CompiledStatFiles { files, stats: compiled_stats(files) };
    let catalog = Arc::new(ItemCatalog::load(&source, "enUS"));
    let tables = Tables::load(&source);
    let rules = ItemRules::load(&source);
    let mut requirements = RequirementViews::load();
    let ui = strings_en(&String::from_utf8(source.read("data/local/lng/strings/ui.json").unwrap()).unwrap()).unwrap();
    let unique = read_table(files, UNIQUEITEMS);
    let records = unique.records();
    let caption = ui.get("ClientItemLevel").map_or("Item Level", String::as_str);

    let mut items = LiveItems::with_server_columns(Some(catalog), &ServerColumns::Installed);
    items.set_player(1);
    let mut wire = PriceWire::default();
    let mut overlay: Option<(Box<super::App>, crate::presentation::Publisher, crate::presentation::Actions)> = None;
    let mut checked = BTreeSet::new();

    for spec in COLOSSAL_SPECS {
        let record = records[usize::from(spec.row)];
        assert_eq!(unique.int(record, "*ID"), i64::from(spec.row));
        assert_eq!(unique.get(record, "index"), spec.title);
        assert_eq!(unique.get(record, "code"), "cjw");
        assert_eq!(unique.get(record, "lvl req"), "75");

        let cases: [(bool, bool); 3] = if spec.row == 420 {
            [(false, false), (true, false), (true, true)]
        } else {
            [(true, false), (true, true), (false, false)]
        };
        let selected_cases: &[(bool, bool)] = if spec.row == 420 { &cases[..3] } else { &cases[..2] };

        for &(identified, show_item_level) in selected_cases {
            let packet = build_jewel_packet(&spec, identified);
            items.apply(&packet);
            wire.on_item(&packet, &items);
            let bag = items.view();
            let [item] = bag.items.as_slice() else {
                panic!("expected one bag item for row {}", spec.row);
            };
            assert_eq!(item.hover.item_level, Some(JEWEL_ILVL as u8));
            if identified {
                let expected_art = format!("data/hd/global/ui/items/misc/body_part/fragment_{}.sprite", spec.element.to_ascii_lowercase());
                assert_eq!(item.art.as_deref(), Some(expected_art.as_str()), "row {} art", spec.row);
            } else {
                assert!(!item.art.as_deref().is_some_and(|p| p.contains("/fragment_")));
            }
            let player = PlayerStats { class: Some(1), level: Some(99), strength: Some(100), dexterity: Some(100) };
            let view = requirements
                .publish(Some(&rules), &items, Some(1), player, &[(0, 100), (2, 100)], Some(true), None, &|i| wire.header(i))
                .unwrap();
            let lines = build_item_tooltip_lines(
                item,
                false,
                show_item_level,
                Some(&bag),
                &tables,
                Some(2),
                Some(99),
                tables.class_table_name(1),
                Some(1),
                Some(&view),
                &ui,
                &|key| tables.item_modifier(key),
            );
            let body: Vec<(String, Tint)> = item_tooltip::rows(&lines).into_iter().map(|(s, t)| (s.to_owned(), t)).collect();
            if identified {
                verify_identified_body(&spec, &body, show_item_level, caption);
            } else {
                assert_eq!(body[0], ("Jewel".to_owned(), Tint::Unique));
                assert!(body.iter().any(|(text, tint)| text == "Unidentified" && *tint == Tint::Red), "unidentified body: {body:?}");
            }
            if geometry {
                let birth = BagBirth::read(1, items.get(item.id).unwrap()).unwrap();
                let scene = Snapshot {
                    hud: PlayerHud {
                        character_name: "SummitHero".into(),
                        class: Some(1),
                        attributes: [(0, 100), (2, 100), (12, 99)].into(),
                        ..Default::default()
                    },
                    inventory: Some(bag.clone()),
                    bag_move_births: Some(Arc::from([birth])),
                    bag_belt_cursor_empty: true,
                    belt: Some(items.belt_view()),
                    item_requirements: Some(view.clone()),
                    difficulty: Some(2),
                    expansion: Some(true),
                    weapon_set: Some(WeaponSet::One),
                    stat_totals: vec![(0, 100), (2, 100)],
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
                let (app, _, actions) = overlay.as_mut().unwrap();
                let state = app.ui.as_mut().unwrap();
                let cursor = point_rect(state, Point::Bag(item.id)).unwrap().center();
                state.cursor_moved(cursor.map(f64::from));
                let store = &state.overlay.options.store;
                store.write().unwrap().set(SHOW_ITEM_LEVEL, show_item_level.into());
                let _ = super::combined_panel_preview::frame(app);
                let state = app.ui.as_ref().unwrap();
                assert_eq!(state.panel.hovered_item(), Some(item.id));
                let [card] = state.quick.drawn.as_slice() else {
                    panic!("expected one card for row {} identified={identified}", spec.row);
                };
                assert_eq!(card.body, body.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>());
                let r = card.rect;
                assert!(r.w > 0. && r.h > 0. && r.x >= 0. && r.y >= 0. && r.x + r.w <= EXTENT[0] && r.y + r.h <= EXTENT[1]);
                capture(app, &spec, identified, show_item_level, &body);
                while let Some(action) = actions.try_recv() {
                    assert!(matches!(action, super::Action::Wire(crate::wire::commands::WireCommand::TradeUiFacts(_))));
                }
            }
            items.remove(item.id);
            assert!(checked.insert((spec.row, identified, show_item_level)));
        }
    }
    assert_eq!(checked.len(), 13);
}

#[test]
fn colossal_jewel_tooltip_matrix_spec_covers_all_six_jewels() {
    assert_eq!(COLOSSAL_SPECS.len(), 6);
    let rows: BTreeSet<u16> = COLOSSAL_SPECS.iter().map(|s| s.row).collect();
    assert_eq!(rows, (420..=425).collect());
    let titles: BTreeSet<&str> = COLOSSAL_SPECS.iter().map(|s| s.title).collect();
    assert_eq!(titles.len(), 6);
}

#[test]
#[ignore = "requires installed game tables (D2R_GAME_FILES)"]
fn installed_colossal_jewel_tooltip_matrix_off_and_on() {
    run_matrix(false, |_, _, _, _, _| {});
}

#[cfg(all(windows, feature = "world"))]
#[test]
#[ignore = "requires installed game tables, Windows DX12, and D2R_UI_DUMP_DIR"]
fn installed_colossal_jewel_tooltip_matrix_dx12() {
    use serde_json::json;
    use std::fs;

    const W: u32 = 1920;
    const H: u32 = 1080;
    assert_eq!(EXTENT, [W as f32, H as f32]);
    let dir = dump_dir_from_env();
    fs::create_dir_all(&dir).expect("create dump directory");
    d2r_assets::gamefiles::require();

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
    eprintln!("colossal jewel tooltip matrix DX12 adapter {} driver {}", info.name, info.driver);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("colossal jewel tooltip matrix"),
        ..Default::default()
    }))
    .expect("DX12 device");
    let mut renderer = d2r_ui::gpu::Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
    let background = [40u8, 40, 40, 255].repeat((W * H) as usize);
    let mut captures = Vec::new();
    let rgb = |color: [f32; 4]| [0, 1, 2].map(|i| (color[i] * 255.).round() as u8);

    run_matrix(true, |app, spec, identified, show_item_level, expected| {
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
        let tag = if !identified {
            "unid"
        } else if show_item_level {
            "on"
        } else {
            "off"
        };
        let mut previous: Option<Vec<u8>> = None;
        for frame_idx in 0..2 {
            let out = super::combined_panel_preview::frame(app);
            let ui = app.ui.as_ref().unwrap();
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
                let file = format!("colossal_{}_{tag}_1920x1080.rgba", spec.row);
                fs::write(dir.join(&file), &rgba).unwrap();
                captures.push(json!({
                    "row": spec.row,
                    "title": spec.title,
                    "element": spec.element,
                    "identified": identified,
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
    assert_eq!(captures.len(), 13);
    let report = json!({
        "backend": "Dx12",
        "width": W,
        "height": H,
        "jewel_count": 6,
        "modes": ["unid", "off", "on"],
        "large_font": true,
        "captures": captures,
    });
    fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&report).unwrap()).unwrap();
}
