//! A GPU frame dump of the window HUD pieces (the message log, the trade panel and the chat
//! box). Only the test `wire_hud_gpu_dump` uses it, and only with `WIRE_GPU_DUMP=<dir>`; without the variable
//! the test is skipped.
//!
//! - **What is drawn.** One overlay frame in the window's order: the message lines first, the trade panel with the
//!   left panels, the chat box over the panels (`super::window` HOOKs). It uses the window's overlay
//!   (`window::configured_overlay`) and the window's renderer (`d2r_ui::gpu::Renderer`, `composite_rgba`, the
//!   same passes as the present) on a headless device.
//! - **Not drawn.** The world, the lower HUD and the other panels. The background is flat grey.
//! - **Inputs.** Synthetic views: a trade in state 5 with the partner accepted, three message lines, and an open
//!   chat box with typed text.
//! - **Output.** `<dir>/wire_hud_gpu_1920x1080.rgba` (RGBA8), plus the CPU raster of the same draw list for
//!   comparison (`..._cpu_...rgba`). The test prints the adapter and the count of pixels that differ.
//! - **Item slot window.** `wire_item_slot_gpu_dump` draws the open item slot window (`super::imbue`, state
//!   Empty, no item) the same way into `<dir>/wire_item_slot_gpu_1920x1080.rgba` (and `..._cpu_...`).

#[cfg(test)]
mod tests {
    use crate::wire::chat_view::{LineKind, MessageLine};
    use crate::wire::player_trade::TradeView;

    use super::super::chat_box::{ChatBox, ChatKey};
    use super::super::message_log::MessageLogPresenter;
    use super::super::trade::TradePresenter;

    #[test]
    fn wire_hud_gpu_dump() {
        let Some(dir) = std::env::var_os("WIRE_GPU_DUMP").map(std::path::PathBuf::from) else {
            eprintln!("wire_hud_gpu_dump: WIRE_GPU_DUMP not set, skipped");
            return;
        };
        use d2r_ui::assets::GameReader;
        use d2r_ui::options::store::{MemBackend, Store};
        let reader = GameReader::new().expect("installed game files (D2R_GAME_FILES)");
        let settings = std::sync::Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
        let mut overlay = super::super::window::configured_overlay(Box::new(reader), settings).expect("overlay");
        let mut log = MessageLogPresenter::load(&overlay.assets);
        let mut trade = TradePresenter::load(&overlay.assets);
        let mut chat = ChatBox::load(&overlay.assets);
        let _ = chat.key(ChatKey::Enter, &[]);
        let _ = chat.key(ChatKey::Text("hello from the connected client".into()), &[]);
        let line = |seq, text: &str, color| MessageLine { text: text.into(), color, kind: LineKind::Event, at_ms: 0, seq };
        let lines = vec![
            line(1, "CapDuoB(Amazon) joined our world. Diablo's minions grow stronger.", 4),
            line(2, "CapDuoB: ready to trade", 0),
            line(3, "ÿc1red part ÿc0and white part", 0),
        ];
        let view = TradeView {
            window_state: 5,
            partner_name: Some("CapDuoB".into()),
            gold_amount: Some(5000),
            partner_gold: Some(1200),
            partner_accepted: true,
            ..Default::default()
        };
        let (w, h) = (1920u32, 1080u32);
        let out = overlay.custom(&d2r_ui::ui::Input::default(), w, h, |u| {
            log.draw_at(u, &lines, 0);
            let _ = trade.draw(u, Some(&view), None, "CapDuoA");
            chat.draw(u);
        });
        assert!(!out.list.quads.is_empty());
        let background: Vec<u8> = std::iter::repeat_n([40u8, 40, 40, 255], (w * h) as usize).flatten().collect();

        let (gpu, cpu, adapter) = composite(&out.list, overlay.glyphs(), &background, w, h);
        let differ = gpu.chunks(4).zip(cpu.chunks(4)).filter(|(g, c)| g.iter().zip(c.iter()).any(|(a, b)| a.abs_diff(*b) > 8)).count();
        let inked = gpu.chunks(4).filter(|p| p[..3] != [40, 40, 40]).count();
        std::fs::create_dir_all(&dir).expect("dump dir");
        std::fs::write(dir.join("wire_hud_gpu_1920x1080.rgba"), &gpu).expect("gpu dump");
        std::fs::write(dir.join("wire_hud_cpu_1920x1080.rgba"), &cpu).expect("cpu dump");
        eprintln!(
            "wire_hud_gpu_dump: adapter {adapter}, {} quads, {inked} GPU pixels inked, {differ} pixels differ from the CPU raster by more than 8",
            out.list.quads.len()
        );
        assert!(inked > 100_000, "the GPU frame shows the panels ({inked} pixels)");
    }

    #[test]
    fn wire_item_slot_gpu_dump() {
        let Some(dir) = std::env::var_os("WIRE_GPU_DUMP").map(std::path::PathBuf::from) else {
            eprintln!("wire_item_slot_gpu_dump: WIRE_GPU_DUMP not set, skipped");
            return;
        };
        use crate::wire::item_slot::{ItemSlotView, SlotState};
        use d2r_ui::assets::GameReader;
        use d2r_ui::options::store::{MemBackend, Store};
        let reader = GameReader::new().expect("installed game files (D2R_GAME_FILES)");
        let settings = std::sync::Arc::new(std::sync::RwLock::new(Store::load(Box::new(MemBackend::default()), |_| None)));
        let mut overlay = super::super::window::configured_overlay(Box::new(reader), settings).expect("overlay");
        let mut slot = super::super::imbue::ImbuePresenter::default();
        let view = ItemSlotView { object: Some(7), state: SlotState::Empty, ..Default::default() };
        let (w, h) = (1920u32, 1080u32);
        let mut bounds = None;
        let out = overlay.custom(&d2r_ui::ui::Input::default(), w, h, |u| bounds = slot.draw(u, Some(&view), None));
        let bounds = bounds.expect("the open window is drawn");
        let background: Vec<u8> = std::iter::repeat_n([40u8, 40, 40, 255], (w * h) as usize).flatten().collect();
        let (gpu, cpu, adapter) = composite(&out.list, overlay.glyphs(), &background, w, h);
        let differ = gpu.chunks(4).zip(cpu.chunks(4)).filter(|(g, c)| g.iter().zip(c.iter()).any(|(a, b)| a.abs_diff(*b) > 8)).count();
        let inked = gpu.chunks(4).filter(|p| p[..3] != [40, 40, 40]).count();
        std::fs::create_dir_all(&dir).expect("dump dir");
        std::fs::write(dir.join("wire_item_slot_gpu_1920x1080.rgba"), &gpu).expect("gpu dump");
        std::fs::write(dir.join("wire_item_slot_cpu_1920x1080.rgba"), &cpu).expect("cpu dump");
        eprintln!(
            "wire_item_slot_gpu_dump: adapter {adapter}, window {bounds:?}, {} quads, {inked} GPU pixels inked, {differ} pixels differ from the CPU raster by more than 8",
            out.list.quads.len()
        );
        assert!(inked > 100_000, "the GPU frame shows the window ({inked} pixels)");
        // ui-critter: Charsi's Imbue mode, whose instruction wraps in `TopText`.
        d2r_assets::gamefiles::require();
        let imbue = ItemSlotView {
            service: Some(crate::wire::item_slot::NpcService { npc: 3, entry: d2_gs::npc_menu::MenuEntry::Imbue }),
            object: None,
            ..view
        };
        let mut imbue_bounds = None;
        let out = overlay.custom(&d2r_ui::ui::Input::default(), w, h, |u| imbue_bounds = slot.draw(u, Some(&imbue), None));
        let (gpu, cpu, _) = composite(&out.list, overlay.glyphs(), &background, w, h);
        let differ = gpu.chunks(4).zip(cpu.chunks(4)).filter(|(g, c)| g.iter().zip(c.iter()).any(|(a, b)| a.abs_diff(*b) > 8)).count();
        std::fs::write(dir.join("wire_item_slot_imbue_gpu_1920x1080.rgba"), &gpu).expect("gpu dump");
        std::fs::write(dir.join("wire_item_slot_imbue_cpu_1920x1080.rgba"), &cpu).expect("cpu dump");
        eprintln!("wire_item_slot_gpu_dump: imbue mode window {imbue_bounds:?}, {differ} pixels differ from the CPU raster by more than 8");
    }

    /// The window renderer's composite on a headless device, and the CPU raster of the same list.
    fn composite(list: &d2r_ui::draw::DrawList, glyphs: &d2r_ui::text::Atlas, background: &[u8], w: u32, h: u32) -> (Vec<u8>, Vec<u8>, String) {
        let instance = wgpu::Instance::new(crate::presentation::ui_instance_descriptor());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .expect("graphics adapter");
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("wire hud dump"),
            ..Default::default()
        }))
        .expect("graphics device");
        let mut renderer = d2r_ui::gpu::Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        let gpu = renderer.composite_rgba(&device, &queue, background, w, h, list, glyphs).expect("composite");
        let mut cpu = background.to_vec();
        d2r_ui::draw::raster(list, glyphs, &mut cpu, w, h);
        (gpu, cpu, format!("{} ({:?}, driver {})", info.name, info.backend, info.driver_info))
    }
}
