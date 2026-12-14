//! Native window UI passes on an offscreen target. All profiles and drops are synthetic.
use super::*;
use crate::loot::{Facts, bh};
use d2r_ui::{
    gpu::Renderer,
    ground_labels::{self, GroundLabel, LabelLook},
    item_tooltip::Tint,
};

fn labels(browser: &mut Browser) -> (DrawList, Rect) {
    let filter = bh::Filter::parse(b"ItemDisplay[rin]: %RED%%NAME% %GREEN%[%CODE%]").unwrap();
    let item = Facts {
        code: "rin".into(),
        name: "Ring".into(),
        ..Default::default()
    };
    let text = filter.evaluate(&item).unwrap().name.unwrap();
    let ring = GroundLabel {
        key: 1,
        text,
        tint: Tint::Default,
        bounds: Rect::new(940., 510., 40., 30.),
        depth: 0.,
    };
    let gold = GroundLabel {
        key: 2,
        text: "12,500 Gold".into(),
        tint: Tint::Unique,
        bounds: Rect::new(940., 590., 40., 30.),
        depth: 0.,
    };
    let shown = [&ring, &gold];
    let input = Input::default();
    let mut state = UiState::default();
    let mut ui = Ui::new(&browser.assets, &mut browser.fonts, &input, &mut state, W, H);
    let look = LabelLook::from_assets(ui.assets);
    let placed = ground_labels::layout(&ui, &look, &shown);
    ground_labels::paint(&mut ui, &look, &shown, &placed, None, 0);
    let (list, _, _) = ui.finish();
    assert_eq!(placed.len(), shown.len());
    for label in &placed {
        assert!(glyphs(&list, label.rect) >= 4);
    }
    (list, placed.iter().find(|p| p.key == ring.key).unwrap().rect)
}

#[test]
#[ignore = "installed GameFiles and hardware GPU under gpu_run, writes D2R_UI_DUMP_DIR"]
fn installed_95032_loot_filter_gpu() {
    let dir = std::env::var_os("D2R_UI_DUMP_DIR")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .expect("set D2R_UI_DUMP_DIR");
    std::fs::create_dir_all(&dir).unwrap();
    d2r_assets::gamefiles::require();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let groups = catalog::load(&assets).unwrap();
    let weapons = groups.iter().find(|g| g.code == "weap").unwrap();
    let mut settings = Settings::default();
    settings.enabled = true;
    settings.native.name = "Treasure".into();
    let mut first = Rule::for_code("Amazon and supplies", "am1", true, true).unwrap();
    first.item_code.push("rvl".into());
    first.gold_filter_value = Some(12500);
    settings.native.rules = vec![
        first,
        Rule::for_code("Monarch", "uit", true, true).unwrap(),
        Rule::for_code("Minor healing", "hp1", false, false).unwrap(),
        Rule::for_code("Rings", "rin", false, true).unwrap(),
    ];
    settings.native.rules[3].enabled = false;
    let original = settings.native.clone();
    original.encode().unwrap();
    let mut browser = Browser {
        fonts: Fonts::new(&assets).unwrap(),
        assets,
        state: UiState::default(),
        panel: Panel::default(),
        settings,
    };
    browser.panel.open();

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .expect("headless graphics adapter");
    let info = adapter.get_info();
    eprintln!("{} {:?} {}", info.name, info.backend, info.driver_info);
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
    let backdrop = [32u8, 30, 28, 255].repeat((W * H) as usize);
    let mut dump_at = |name: &str, list: &DrawList, fonts: &Fonts, width: u32| {
        let bg = &backdrop[..(width * H * 4) as usize];
        let rgba = renderer
            .composite_rgba(&device, &queue, bg, width, H, list, &fonts.atlas)
            .expect("loot filter GPU readback");
        let file = std::fs::File::create(dir.join(format!("loot-gpu-{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, H);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&rgba).unwrap();
        writer.finish().unwrap();
        assert!(rgba.chunks_exact(4).any(|p| p[0] > 100), "{name}: dark frame");
        rgba
    };

    let mut dump = |name: &str, list: &DrawList, fonts: &Fonts| dump_at(name, list, fonts, W);
    let rules = browser.draw(Input::default());
    let clean = dump("rules", &rules, &browser.fonts);
    for i in 0..4 {
        assert!(glyphs(&rules, Rect::new(680., 275. + i as f32 * 65., 497., 60.)) >= 4);
    }
    browser.click([820., 305.]);
    assert!(matches!(browser.panel.mode, Mode::Edit { index: Some(0), .. }));
    let equipment = browser.draw(Input::default());
    dump("equipment", &equipment, &browser.fonts);
    assert!(glyphs(&equipment, Rect::new(525., 340., 830., 310.)) > 30);
    browser.expand(weapons, "amazo", 740.);
    let amazon = browser.draw(Input::default());
    dump("amazon", &amazon, &browser.fonts);

    browser.click([1175., 292.]);
    let checked = browser.draw(Input::default());
    let on = dump("items-gold", &checked, &browser.fonts);
    browser.click([539., 390.]);
    let disabled = browser.draw(Input::default());
    let off = dump("items-gold-disabled", &disabled, &browser.fonts);
    let gold = Rect::new(522., 370., 844., 50.);
    assert!(glyphs(&checked, gold) >= glyphs(&disabled, gold) + 5);
    assert!((370..420).any(|y| {
        let start = (y * W as usize + 522) * 4;
        let row = start..start + 844 * 4;
        on[row.clone()] != off[row]
    }), "gold row unchanged on GPU");
    assert_eq!(browser.settings.native, original);

    let (list, ring) = labels(&mut browser);
    let pixels = dump("labels", &list, &browser.fonts);
    // Verify both inline runs survived atlas sampling and compositing.
    for (channel, other) in [(0usize, 1usize), (1, 0)] {
        let count = pixels
            .chunks_exact(4)
            .enumerate()
            .filter_map(|(i, p)| {
                let x = i % W as usize;
                let y = i / W as usize;
                ring.contains([x as f32, y as f32]).then_some(p)
            })
            .filter(|p| p[channel] > 100 && p[channel].saturating_sub(p[other]) > 60)
            .count();
        assert!(count >= 8, "missing label color channel {channel}: {count} pixels");
    }

    #[cfg(d2r_private_overlay)]
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/loot_filter/draw_tests/_hook_gpu_stmt.rs"));
}

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/loot_filter/draw_tests/_hook_gpu.rs"));
