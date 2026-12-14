//! One GPU launch that dumps the referenced skill UI states at 1920x1080 (test only, with
//! `SKILLUI_GPU_DUMP=<dir>`; skipped without it).
//!
//! Frames, each drawn with the window's overlay (`window::configured_overlay`) and the window's renderer
//! (`d2r_ui::gpu::Renderer::composite_rgba`) on a headless device over flat grey:
//! - `skillui_24_swap` shows weapon set II with the pointer on the first swap tab.
//! - `skillui_25_tree_sorceress` shows Cold Spells (+2 to all) with Blizzard hovered.
//! - `skillui_25_tree_paladin`: the Paladin tab that holds Holy Bolt, Holy Bolt hovered (the second class);
//! - `skillui_25_tree_low`: a level 12 Sorceress with 2 points, Frost Nova hovered: the classic "cannot take a
//!   point" dim for missing prerequisites and too low a level (no capture);
//! - `skillui_25_tree_low_plain`: the same tree with the pointer off the panel (no tooltip over the icons);
//! - `skillui_25_tree_spent`: the same Sorceress with no unspent points: only the skills she owns are normal;
//! - `skillui_25_tree_granted`: Lightning Spells with Teleport and Thunder Storm only from gear (blue icons and
//!   counters) and Charged Bolt 20 + 5.
//! - `skillui_25_tree_granted_hover`: the same with Teleport hovered (the hover tint replaces the blue);
//! - `skillui_25_tree_granted_spent`: no points left (no blue icons) and Charged Bolt 20 at a total of 17 (red);
//! - `skillui_27_bar` shows the right skill picker with Blizzard hovered.
//! - `skillui_28_tome` shows a Tome of Identify (2 uses) hovered in the same picker.
//! - `skillui_28_charge` shows the charged Lower Resist tile (75 charges) hovered.
//! - `skillui_28_bind`: the Tome picker with the bind help under it ("F1-F8" gold).
//! - `skillui_37_warmth`, `_61_fire_mastery`, `_63_lightning_mastery`, `_65_cold_mastery`: the Sorceress passives
//!   at 19 + 1 hovered in their trees (sorc-skills2, CL1.skill-37 / 61 / 63 / 65; no capture);
//! - `skillui_30_quests`: the Act I quest log with Den of Evil, Search for Cain and Sisters to the Slaughter
//!   completed in grey, Tools of the Trade selected.
//!
//! Tree frames show dimmed maxed skills and wrap the installed `@SkillCategory*` names in the tab rectangles.
//!
//! Each frame is drawn twice: a probe pass finds the hover point (tile rects, tree node, swap focus), the second pass
//! draws with the pointer there. The inputs are synthetic confirmed views (no server).

use std::sync::Arc;

use d2r_ui::assets::{Files, GameReader};
use d2r_ui::bindings::game_keys::{GameCommand as G, GameKeys};
use d2r_ui::draw::Rect;
use d2r_ui::inventory::{Inventory, InventoryPanel, PanelFrame, PanelInput, WeaponSet};
use d2r_ui::inventory_layout::{InventoryLayout, Variant};
use d2r_ui::options::store::{MemBackend, Store};
use d2r_ui::playtest_hud::{Side, SkillSelect};
use d2r_ui::quest_log_panel::{self, progress, LogQuest, QuestFlag, QuestLogLayout, QuestLogPanel, QuestLogView, QuestNames, QuestRecord};
use d2r_ui::skill_tree_panel::{tab_of_page, SkillTreeLayout, SkillTreePanel};
use d2r_ui::ui::Input;
use d2_gs::skill_packets::{LocalSkills, SkillEntry, SkillPacket};

use super::super::skill_desc::SkillDescInputs;
use super::super::tables::Tables;
use super::super::{model, window, SelectableSkill, SkillsView, Snapshot};

const W: u32 = 1920;
const H: u32 = 1080;

fn hero(class: u8, hard: &[(u16, u8)], bonus: u8, remaining: u32, extra: &[SelectableSkill]) -> Snapshot {
    let mut skills = LocalSkills::new();
    skills.set_player(7, 1);
    skills.on_packet(&SkillPacket::List { unit_id: 7, entries: hard.iter().map(|&(skill, hard)| SkillEntry { skill, hard }).collect() });
    for &(skill, hard) in hard {
        skills.on_packet(&SkillPacket::Update { unit_type: 0, unit_id: 7, skill, hard, bonus, remove: false });
    }
    let desc_inputs = SkillDescInputs::confirmed(&skills, [Some(0); 4], Some(99));
    let mut selectable: Vec<_> = hard.iter().filter(|h| h.1 > 0).map(|&(id, _)| SelectableSkill { id, quantity: None, source: None, charge_rank: None }).collect();
    selectable.extend_from_slice(extra);
    let view = SkillsView {
        ranks: hard.to_vec(),
        remaining: Some(remaining),
        requests: false,
        effective_ranks: hard.iter().map(|&(id, h)| (id, u16::from(h) + u16::from(bonus))).collect(),
        desc_inputs,
        selectable,
        ..Default::default()
    };
    let mut snapshot = Snapshot { weapon_set: Some(WeaponSet::One), gold: Some(0), skills: Some(Arc::new(view)), ..Default::default() };
    snapshot.hud.class = Some(class);
    snapshot.hud.right_skill = Some(hard[0].0);
    snapshot
}

fn centre(r: Rect) -> [f32; 2] {
    [r.x + r.w / 2., r.y + r.h / 2.]
}

#[test]
fn skillui_gpu_dump() {
    let Some(dir) = std::env::var_os("SKILLUI_GPU_DUMP").map(std::path::PathBuf::from) else {
        eprintln!("skillui_gpu_dump: SKILLUI_GPU_DUMP not set, skipped");
        return;
    };
    let reader = GameReader::new().expect("installed game files (D2R_GAME_FILES)");
    let mut tables = Tables::load(&reader as &dyn Files);
    let quest_names = QuestNames::load(|p| reader.read(p), quest_log_panel::DEFAULT_LANGUAGE).expect("quest names");
    let settings = Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
    let mut overlay = window::configured_overlay(Box::new(reader), settings).expect("overlay");
    tables.localize_classes(&overlay.assets.strings);
    assert!(!tables.skill_desc.is_empty(), "installed skill descriptions");
    let inv_layout = InventoryLayout::load(&overlay.assets, Variant::Expansion).expect("inventory layout");
    let tree_layout = SkillTreeLayout::load(&overlay.assets).expect("skill tree layout");
    let tree_table = tables.skill_tree().expect("skill tree table").clone();
    let keys = GameKeys::defaults();
    let swap_key = keys.label(G::SwapWeapons, &|k| overlay.assets.strings.get(k).cloned());
    let skill_keys: [Option<String>; 16] = std::array::from_fn(|_| None);

    // Sorceress with Ice Bolt 20, Frozen Armor 1, Frost Nova 1, Ice Blast 20, Glacial Spike 19, Blizzard 20,
    // Cold Mastery 6, every skill +2, 1 point left; Blizzard first (the right hand).
    let sorc_hard = [(59u16, 20u8), (39, 20), (40, 1), (44, 1), (45, 20), (55, 19), (65, 6)];
    // Lower Resist (skill 91) uses IconCel 50 on the Necromancer sheet and has 75 charges here.
    // Town Portal (220) uses its own installed icon.
    let books = [
        SelectableSkill { id: 91, quantity: Some(75), source: Some(0x44), charge_rank: Some(7) },
        SelectableSkill { id: 218, quantity: Some(2), source: None, charge_rank: None },
        SelectableSkill { id: 220, quantity: Some(20), source: None, charge_rank: None },
    ];
    let mut sorc = hero(1, &sorc_hard, 2, 1, &books);
    sorc.hud.attributes.insert(12, 99);
    // A level 12 Sorceress with 2 points (no capture): Shiver Armor and Glacial Spike lack Ice Blast, Blizzard, Frozen
    // Orb and Chilling Armor their prerequisites too; Ice Blast (6) can take a point; Cold Mastery needs level 30.
    let mut low = hero(1, &[(39u16, 6u8), (40, 1), (44, 1)], 0, 2, &[]);
    low.hud.attributes.insert(12, 12);
    // The same Sorceress with no points: the classic zero-points pass dims every skill she does not own.
    let mut spent = hero(1, &[(39u16, 6u8), (40, 1), (44, 1)], 0, 0, &[]);
    spent.hud.attributes.insert(12, 12);
    // Gear grants Teleport and Thunder Storm at hard rank 0. Apply +5 to both and to Charged Bolt at rank 20.
    let mut granted = hero(1, &[(38u16, 20u8), (54, 0), (57, 0)], 5, 235, &[]);
    granted.hud.attributes.insert(12, 30);
    // The same tree with no points left (bonus-only icons drawn normally, STATIC) and a negative bonus on Charged Bolt
    // (20 hard, 17 total: the counter in `lockedColor`, STATIC); no capture.
    let mut granted_spent = hero(1, &[(38u16, 20u8), (54, 0), (57, 0)], 5, 0, &[]);
    granted_spent.hud.attributes.insert(12, 30);
    let mut view = granted_spent.skills.as_deref().cloned().expect("skills view");
    view.effective_ranks = vec![(38, 17), (54, 5), (57, 5)];
    granted_spent.skills = Some(Arc::new(view));
    // sorc-skills2 (CL1.skill-37 / 61 / 63 / 65): the passives at hard 19 (+1) so the Next Level block shows too.
    let mut passives = hero(1, &[(36u16, 20u8), (37, 19), (61, 19), (63, 19), (65, 19)], 1, 0, &[]);
    passives.hud.attributes.insert(12, 99);
    let pala_hard = [(101u16, 20u8), (96, 1), (97, 1), (106, 1), (112, 20), (117, 20), (121, 20)];
    let pala = hero(3, &pala_hard, 3, 0, &[]);

    let instance = wgpu::Instance::new(crate::presentation::ui_instance_descriptor());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .expect("graphics adapter");
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: Some("skillui dump"), ..Default::default() }))
        .expect("graphics device");
    let mut renderer = d2r_ui::gpu::Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
    let background: Vec<u8> = std::iter::repeat_n([40u8, 40, 40, 255], (W * H) as usize).flatten().collect();
    std::fs::create_dir_all(&dir).expect("dump dir");
    eprintln!("skillui_gpu_dump: adapter {} ({:?}, driver {})", info.name, info.backend, info.driver_info);

    let mut report = Vec::new();
    let mut write = |name: &str, out: &d2r_ui::overlay::FrameOut, glyphs: &d2r_ui::text::Atlas, tip: Option<Rect>| {
        let gpu = renderer.composite_rgba(&device, &queue, &background, W, H, &out.list, glyphs).expect("composite");
        std::fs::write(dir.join(format!("{name}_{W}x{H}.rgba")), &gpu).expect("write dump");
        let inked = gpu.chunks(4).filter(|p| p[..3] != [40, 40, 40]).count();
        eprintln!("skillui_gpu_dump: {name}: {} quads, {inked} pixels inked, tooltip {tip:?}", out.list.quads.len());
        report.push((name.to_owned(), tip.is_some(), inked));
    };

    // Hover the swap tab.
    {
        let tab = inv_layout.swap.as_ref().expect("expansion swap tabs").tabs[0].focus;
        let cursor = centre(inv_layout.transform([W as f32, H as f32]).rect(tab));
        let inventory = Inventory { size: [10, 4], equipment: &[], items: &[] };
        let frame = PanelFrame { inventory: &inventory, gold: Some(0), weapon_set: Some(WeaponSet::Two) };
        let mut panel = InventoryPanel::default();
        panel.set_open(true);
        let mut tip = None;
        let input = Input { cursor, ..Default::default() };
        let out = overlay.custom(&input, W, H, |u| {
            let usable = |_: u32| false;
            let _ = panel.draw_with_input(u, &inv_layout, &frame, PanelInput { secondary_pressed: false, usable: &usable });
            if let Some(tab) = panel.hovered_swap_tab() {
                tip = super::swap_tip(u, tab, swap_key.as_deref());
            }
        });
        write("skillui_24_swap", &out, overlay.glyphs(), tip);
    }

    // Check Blizzard on the Sorceress tree and Holy Bolt on the Paladin tree.
    for (name, snapshot, hovered, pointer) in [
        ("skillui_25_tree_sorceress", &sorc, 59u16, true),
        ("skillui_25_tree_paladin", &pala, 101, true),
        ("skillui_25_tree_low", &low, 44, true),
        ("skillui_25_tree_low_plain", &low, 44, false),
        ("skillui_25_tree_spent", &spent, 44, false),
        ("skillui_25_tree_granted", &granted, 54, false),
        ("skillui_25_tree_granted_hover", &granted, 54, true),
        ("skillui_25_tree_granted_spent", &granted_spent, 54, false),
        ("skillui_37_warmth", &passives, 37, true),
        ("skillui_61_fire_mastery", &passives, 61, true),
        ("skillui_63_lightning_mastery", &passives, 63, true),
        ("skillui_65_cold_mastery", &passives, 65, true),
    ] {
        let state = model::skill_tree_state(snapshot, &tables).expect("tree state");
        let mut tree = SkillTreePanel::default();
        tree.open = true;
        tree.tab = tab_of_page(tables.skill_page(hovered).expect("skill page")).expect("tree tab");
        let node = tree_table.nodes.iter().find(|n| n.skill_id == hovered).expect("tree node");
        let at = tree_layout.node_at(node).expect("node place");
        let mut cursor = [0.; 2];
        let _ = overlay.custom(&Input::default(), W, H, |u| {
            let o = SkillTreePanel::origin(u, &tree_layout);
            let s = u.scale * tree_layout.panel_scale;
            cursor = [o[0] + (at[0] + 40.) * s, o[1] + (at[1] + 40.) * s];
        });
        if !pointer {
            cursor = [0.; 2];
        }
        let mut tip = None;
        let input = Input { cursor, ..Default::default() };
        let out = overlay.custom(&input, W, H, |u| {
            let (_, target) = tree.draw_with_hover(u, &tree_layout, &tree_table, &state);
            if let Some(target) = target {
                tip = super::tree_tip(u, &tables.skill_desc, snapshot, target);
            }
        });
        write(name, &out, overlay.glyphs(), tip);
    }

    // Check the right picker, the unusable skill's red tooltip in town and the gold F1-F8 hint under the Tome.
    for (name, hovered, red, bind) in [
        ("skillui_27_bar", (59u16, None), false, None),
        ("skillui_27_bar_red", (59, None), true, None),
        ("skillui_28_tome", (218, None), false, None),
        ("skillui_28_charge", (91, Some(0x44)), false, None),
        ("skillui_28_bind", (218, None), false, Some(("F1", "F8"))),
    ] {
        let choices = model::skill_choices(&sorc, &tables, Side::Right, &skill_keys);
        let mut picker = SkillSelect::default();
        picker.open = Some(Side::Right);
        let mut cursor = [0.; 2];
        let _ = overlay.custom(&Input::default(), W, H, |u| {
            let rect = picker.tile_rects(u, &choices).into_iter().find(|(k, _)| *k == hovered).map(|(_, r)| r);
            cursor = centre(rect.expect("picker tile"));
        });
        let mut tip = None;
        let input = Input { cursor, ..Default::default() };
        let out = overlay.custom(&input, W, H, |u| {
            let pick = picker.draw(u, &choices, Some((59, None)), WeaponSet::One, bind);
            tip = super::picker_tip(u, &tables.skill_desc, &sorc, &pick, red);
        });
        write(name, &out, overlay.glyphs(), tip);
    }

    // Completed quests (records 1, 4, 6) use the grey end of the fade. Quests 2 and 3 started, 5 untouched.
    {
        let quest_layout = QuestLogLayout::load(&overlay.assets, quest_log_panel::Variant::Expansion).expect("quest layout");
        let mut bytes = [0u8; quest_log_panel::QUEST_RECORD_BYTES];
        for r in [1usize, 4, 6] {
            bytes[r * 2] = 1 << QuestFlag::RewardGranted as u8;
        }
        for r in [2usize, 3] {
            bytes[r * 2] = 1 << QuestFlag::Started as u8;
        }
        let player = QuestRecord::from_bytes(&bytes).expect("record");
        let client = progress::QuestLogClient::default();
        let quest = (0..=40u8).filter_map(LogQuest::from_log_index).find(|q| q.record == 3).expect("A1Q3");
        let mut log = QuestLogPanel::default();
        log.set_open(true);
        log.select(&quest_layout, quest.log_index);
        let out = overlay.custom(&Input::default(), W, H, |u| {
            let progress = progress::QuestProgress { player: &player, game: None, client: &client, multiplayer: Some(true), stale: &[] };
            let view = QuestLogView { progress: Some(progress), ..QuestLogView::default() };
            let _ = log.draw(u, &quest_layout, &quest_names, &view);
        });
        write("skillui_30_quests", &out, overlay.glyphs(), None);
    }

    let missing: Vec<_> = report.iter().filter(|r| !r.1 && !["skillui_30_quests", "skillui_25_tree_low_plain", "skillui_25_tree_spent", "skillui_25_tree_granted", "skillui_25_tree_granted_spent"].contains(&r.0.as_str())).map(|r| r.0.as_str()).collect();
    assert!(missing.is_empty(), "frames without a tooltip: {missing:?}");
}
