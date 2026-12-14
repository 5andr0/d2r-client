//! panels: GPU frame dumps of the panels, one launch for every referenced state. Only the test
//! `panels_gpu_dump` uses it, and only with `PANELS_GPU_DUMP=<dir>`; without the variable it is skipped.
//!
//! - **Drawn.** Each frame draws one panel state with the window's overlay (`window::configured_overlay`) and the
//!   window's renderer (`d2r_ui::gpu::Renderer::composite_rgba`) on a headless device, 1920x1080, over a flat
//!   grey background. The world and the inventory panel are not drawn; the belt frame draws the lower HUD (its
//!   bottom belt row and hotkey labels) under the popped rows, as the window does.
//! - **Inputs.** The states are synthetic (items, gold amounts,
//!   waypoint states and counts are chosen for the picture, not received from a server). The capability states go
//!   through `crate::server_caps::set`, the same path a server capability would take.
//! - **Frames.** `18_stash_deposit`, `19_belt_popped`, `20_shared_page2of5`, `21_gems`, `22_materials`, `23_runes`,
//!   `29_waypoint_act2_114d`, `29_waypoint_act2_terror_preview`, `30_quest_dialogue`. Each is written as
//!   `<dir>/panels_<frame>_1920x1080.rgba` (RGBA8).

use std::collections::HashMap;

use d2r_ui::belt_panel::{BeltItem, BeltPanel, BeltState};
use d2r_ui::inventory::gold_drop::{GoldDropDialog, GoldDropFrame, GoldDropKeys, GoldDropLayout};
use d2r_ui::inventory::{Inventory, Item, Location};
use d2r_ui::inventory_layout::Variant as InvVariant;
use d2r_ui::quest_log_panel::{self, LogQuest, QuestLogLayout, QuestLogPanel, QuestLogView, QuestNames, DEFAULT_LANGUAGE};
use d2r_ui::quest_speech_panel::{self, QuestSpeechLayout};
use d2r_ui::stash_panel::{GoldTransfer, StashFrame, StashLayout, StashPanel};
use d2r_ui::stash_tabs::{StashTabsLayout, SHARED};
use d2r_ui::waypoints_panel::{self, Destinations, WaypointNames, WaypointState, WaypointsLayout, WaypointsPanel, WaypointsView};

use crate::server_caps::{self, ServerCaps};

/// (icon sprite, footprint) of an installed item code.
fn item_art(catalog: Option<&d2r_assets::item_catalog::ItemCatalog>, code: &str) -> (Option<String>, [u8; 2]) {
    let size = catalog
        .and_then(|c| c.resolve(&d2r_assets::item_catalog::ItemCode::new(code)?).and_then(|e| e.inv_size))
        .map_or([1, 1], |(w, h)| [w, h]);
    (super::item_icon(code), size)
}

#[test]
fn panels_gpu_dump() {
    let Some(dir) = std::env::var_os("PANELS_GPU_DUMP").map(std::path::PathBuf::from) else {
        eprintln!("panels_gpu_dump: PANELS_GPU_DUMP not set, skipped");
        return;
    };
    use d2r_ui::assets::{Files, GameReader};
    use d2r_ui::options::store::{MemBackend, Store};
    d2r_assets::gamefiles::require();
    let reader = GameReader::new().expect("installed game files (D2R_GAME_FILES)");
    let files = GameReader::new().expect("installed game files");
    let read = |p: &str| files.read(p);
    let catalog = d2r_assets::item_catalog::ItemCatalog::from_active(super::TEXT_LANGUAGE);
    let settings = std::sync::Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
    let mut overlay = super::super::window::configured_overlay(Box::new(reader), settings).expect("overlay");
    let (w, h) = (1920u32, 1080u32);
    let input = d2r_ui::ui::Input::default();

    // ---- stash (18, 20-23): a few installed items on the personal page, the bank gold, the deposit dialog
    let stash_layout = StashLayout::load(&overlay.assets, InvVariant::Expansion).expect("stash layout");
    let tabs_layout =
        StashTabsLayout::from_tree(&d2r_ui::inventory_layout::merged(&overlay.assets, d2r_ui::stash_panel::layout_file(InvVariant::Expansion), 0), &overlay.assets.profile)
            .expect("stash tabs layout");
    let codes = [("hlm", 0, 0), ("lea", 2, 0), ("lsd", 4, 0), ("kit", 0, 3), ("gth", 2, 4), ("mpi", 5, 4)];
    let arts: Vec<(Option<String>, [u8; 2])> = codes.iter().map(|(c, ..)| item_art(catalog.as_ref(), c)).collect();
    let items: Vec<Item<'_>> = codes
        .iter()
        .zip(&arts)
        .enumerate()
        .map(|(i, ((code, column, row), (icon, size)))| Item {
            id: 100 + i as u32,
            label: code,
            size: *size,
            location: Location::Bag { column: *column, row: *row },
            icon: icon.as_deref(),
        })
        .collect();
    let stash_inv = Inventory { size: d2r_ui::stash_panel::SERVER_GRID_EXPANSION, equipment: &[], items: &items };
    let gold_layout = GoldDropLayout::load(&overlay.assets).expect("gold layout");
    let mut deposit_layout = gold_layout.clone();
    if let Some(t) = deposit_layout.title.as_mut() {
        t.text = GoldTransfer::Deposit.title().to_string();
    }
    let advanced: Vec<(String, u32)> =
        (2..=4).flat_map(|t| tabs_layout.slots(t).iter().enumerate().map(|(i, s)| (s.code.clone(), [0, 1, 3, 12, 7, 2, 25][i % 7]))).collect();

    let mut frames: Vec<(&str, d2r_ui::overlay::FrameOut)> = Vec::new();
    let stash_frame = |overlay: &mut d2r_ui::overlay::Overlay, caps: ServerCaps, tab: usize, page: u8, deposit: bool| {
        server_caps::set(caps);
        let mut stash = StashPanel::default();
        stash.set_open(true);
        stash.tabs.set_caps(super::stash_caps());
        assert!(stash.tabs.select(tab) || tab == 0, "tab {tab} enabled by the capability");
        stash.tabs.set_page(page);
        let mut gold = GoldDropDialog::default();
        gold.open_transfer(Some(9322));
        overlay.custom(&input, w, h, |u| {
            let frame = StashFrame { stash: &stash_inv, gold_bank: Some(137_574), carried: None, inventory: None };
            let _ = stash.draw(u, &stash_layout, &frame);
            if deposit {
                let _ = gold.draw(u, &deposit_layout, &GoldDropFrame { max: Some(9322) }, GoldDropKeys::NONE);
            }
        })
    };
    frames.push(("18_stash_deposit", stash_frame(&mut overlay, ServerCaps::default(), 0, 0, true)));
    let full = ServerCaps { shared_stash_pages: 5, advanced_stash: Some(advanced.clone()), shared_stash_gold: Some(234_348), advanced_cube: true, ..Default::default() };
    frames.push(("20_shared_page2of5", stash_frame(&mut overlay, full.clone(), SHARED, 1, false)));
    frames.push(("21_gems", stash_frame(&mut overlay, full.clone(), 2, 0, false)));
    frames.push(("22_materials", stash_frame(&mut overlay, full.clone(), 3, 0, false)));
    frames.push(("23_runes", stash_frame(&mut overlay, full, 4, 0, false)));
    server_caps::set(ServerCaps::default());

    // ---- belt (19): a 12-box belt popped, reference potions (row 0 = the bottom row)
    let belt_codes = ["rvl", "mp5", "mp5", "mp5", "rvs", "mp5", "mp5", "mp5", "", "mp5", "mp5", "mp5"];
    let belt_icons: Vec<Option<String>> = belt_codes.iter().map(|c| (!c.is_empty()).then(|| super::item_icon(c)).flatten()).collect();
    let belt_items: Vec<BeltItem<'_>> = belt_codes
        .iter()
        .zip(&belt_icons)
        .enumerate()
        .filter(|(_, (c, _))| !c.is_empty())
        .map(|(slot, (c, icon))| BeltItem { id: 200 + slot as u32, slot: slot as u8, icon: icon.as_deref(), label: c })
        .collect();
    // The bottom row and its hotkey labels belong to the lower HUD (`playtest_hud::draw_lower`, as the window draws
    // it): row 0's pictures and the installed names of the default `CfgBelt1`..`CfgBelt4` keys (`model::belt_labels`).
    let keys = d2r_ui::bindings::game_keys::GameKeys::defaults();
    let belt_keys = super::super::model::belt_labels(&keys, &|k| overlay.assets.strings.get(k).cloned());
    let bottom: [Option<d2r_ui::playtest_hud::Icon<'_>>; 4] = std::array::from_fn(|column| {
        belt_items.iter().find(|i| usize::from(i.slot) == column).and_then(|i| i.icon).map(|sheet| d2r_ui::playtest_hud::Icon { sheet, frame: 0 })
    });
    let lower = d2r_ui::playtest_hud::LowerHud { belt: bottom, belt_hotkeys: belt_keys.each_ref().map(Option::as_deref), ..Default::default() };
    assert_eq!(lower.belt_hotkeys, [Some("1"), Some("2"), Some("3"), Some("4")], "installed default belt key names");
    let mut belt = BeltPanel { open: true };
    frames.push(("19_belt_popped", overlay.custom(&input, w, h, |u| {
        let _ = d2r_ui::playtest_hud::draw_lower(u, &lower);
        let _ = belt.draw(u, &BeltState { boxes: Some(12), items: &belt_items });
    })));

    // ---- waypoints (29): act II like the reference, without and with the terror capability
    let destinations = Destinations::load(read).expect("levels.txt");
    let names = WaypointNames::load(read, DEFAULT_LANGUAGE).expect("waypoint names");
    let wp_layout = WaypointsLayout::load(&overlay.assets, waypoints_panel::Variant::Expansion).expect("waypoint layout");
    let mut states = vec![WaypointState::Locked; destinations.waypoint_count().max(64)];
    let mut terror = vec![false; states.len()];
    let pattern = [true, false, false, false, true, false, false, true, true];
    for (d, unlocked) in destinations.act(1).iter().zip(pattern) {
        states[usize::from(d.waypoint)] = if unlocked { WaypointState::Unlocked } else { WaypointState::Locked };
    }
    states[usize::from(destinations.act(1)[0].waypoint)] = WaypointState::Current;
    for d in destinations.act(1).iter().skip(6).take(2) {
        terror[usize::from(d.waypoint)] = true;
    }
    for (name, caps_terror) in [("29_waypoint_act2_114d", vec![]), ("29_waypoint_act2_terror_preview", terror.clone())] {
        server_caps::set(ServerCaps { terror_zones: caps_terror, ..Default::default() });
        let shown = server_caps::caps().terror_zones;
        let view = WaypointsView { states: &states, terror: &shown };
        let mut panel = WaypointsPanel::default();
        panel.open_at(&destinations, &view);
        panel.set_tab(1);
        frames.push((name, overlay.custom(&input, w, h, |u| {
            let _ = panel.draw(u, &wp_layout, &destinations, &names, &view);
        })));
    }
    server_caps::set(ServerCaps::default());

    // ---- quest log (30): Tools of the Trade with the replay of the installed speech, frozen mid-scroll
    let quest_layout = QuestLogLayout::load(&overlay.assets, quest_log_panel::Variant::Expansion).expect("quest layout");
    let quest_names = QuestNames::load(read, DEFAULT_LANGUAGE).expect("quest names");
    let speech_layout = QuestSpeechLayout::load(&overlay.assets).expect("speech layout");
    let texts = super::parse_raw(&read(super::VO_STRINGS).expect("vo.json")).expect("vo.json parse");
    let key = "A1Q3SuccessfulCharsi";
    let rate = quest_speech_panel::line_rate(texts.get(key).expect("installed speech")).0;
    let quest = (0..=40u8).filter_map(LogQuest::from_log_index).find(|q| q.record == 3).expect("A1Q3");
    let mut log = QuestLogPanel::default();
    log.set_open(true);
    log.select(&quest_layout, quest.log_index);
    let mut dialogue = super::QuestDialogue::default();
    dialogue.preview(texts.clone());
    dialogue.follow(&log);
    dialogue.play(quest, key);
    let frozen = quest_speech_panel::auto_ms(speech_layout.text_y * 0.55, rate, speech_layout.scroll_rate);
    dialogue.freeze_at(frozen);
    super::quest_voice::request(super::QuestVoice::Stop);
    frames.push(("30_quest_dialogue", overlay.custom(&input, w, h, |u| {
        let view = QuestLogView { dialogue_available: true, icon_frames: &[], progress: None, hide_description: dialogue.is_playing(), ..QuestLogView::default() };
        let _ = log.draw(u, &quest_layout, &quest_names, &view);
        dialogue.draw(u, &log, &quest_layout);
    })));
    let voice = crate::npc_menu_view::talk::installed().and_then(|t| t.line(key)).and_then(|l| l.voice.clone());
    eprintln!("panels_gpu_dump: {key} rate {rate}, frozen at {frozen} ms, voice {voice:?}");
    assert!(voice.is_some(), "the installed voice of {key}");

    // ---- one device, every frame
    let instance = wgpu::Instance::new(crate::presentation::ui_instance_descriptor());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .expect("graphics adapter");
    let info = adapter.get_info();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: Some("panels dump"), ..Default::default() })).expect("graphics device");
    let mut renderer = d2r_ui::gpu::Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
    let background: Vec<u8> = std::iter::repeat_n([40u8, 40, 40, 255], (w * h) as usize).flatten().collect();
    std::fs::create_dir_all(&dir).expect("dump dir");
    eprintln!("panels_gpu_dump: adapter {} ({:?}, driver {})", info.name, info.backend, info.driver_info);
    let mut summary: HashMap<&str, usize> = HashMap::new();
    for (name, out) in &frames {
        let gpu = renderer.composite_rgba(&device, &queue, &background, w, h, &out.list, overlay.glyphs()).expect("composite");
        let mut cpu = background.clone();
        d2r_ui::draw::raster(&out.list, overlay.glyphs(), &mut cpu, w, h);
        let differ = gpu.chunks(4).zip(cpu.chunks(4)).filter(|(g, c)| g.iter().zip(c.iter()).any(|(a, b)| a.abs_diff(*b) > 8)).count();
        let inked = gpu.chunks(4).filter(|p| p[..3] != [40, 40, 40]).count();
        std::fs::write(dir.join(format!("panels_{name}_1920x1080.rgba")), &gpu).expect("gpu dump");
        eprintln!("panels_gpu_dump: {name}: {} quads, {inked} pixels inked, {differ} differ from the CPU raster by > 8", out.list.quads.len());
        summary.insert(name, inked);
    }
    for (name, inked) in summary {
        assert!(inked > 20_000, "{name} shows its panel ({inked} pixels)");
    }
}
