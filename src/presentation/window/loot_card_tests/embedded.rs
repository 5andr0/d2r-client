//! Opt-in installed label pass, independent of the editor and its capture gallery.
use super::*;
use d2r_ui::gpu::Renderer;

const W: u32 = 1920;
const H: u32 = 1080;

#[test]
#[ignore = "installed 95032 and hardware DX12 under gpu_run, writes D2R_UI_DUMP_DIR"]
fn installed_95032_embedded_ground_tints_gpu() {
    let dir = std::path::PathBuf::from(std::env::var_os("D2R_UI_DUMP_DIR").expect("private capture directory"));
    assert!(dir.is_absolute() && dir.read_dir().unwrap().next().is_none());
    d2r_assets::gamefiles::require();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let look = LabelLook::from_assets(&assets);
    let mut fonts = Fonts::new(&assets).unwrap();
    let items = [
        drop_view(1, "gld", "ÿc4Gold", GroundAmount::Gold(12500), ItemHover::default()),
        drop_view(2, "brs", "Stealth", GroundAmount::None, ItemHover {
            quality: Some(HoverQuality::Normal),
            runeword: Some(true),
            base_name: Some("Breast Plate".into()),
            ..Default::default()
        }),
    ];
    let drawn = ItemDrawnBounds::from([
        (items[0].key, Rect::new(600., 600., 40., 40.)),
        (items[1].key, Rect::new(1200., 600., 40., 40.)),
    ]);
    let facts = BTreeMap::from([
        (items[0].key, Facts { code: "gld".into(), name: "Gold".into(), gold: Some(12500), ..Default::default() }),
        (items[1].key, Facts { code: "brs".into(), name: "Stealth".into(), runeword: Some(true),
            base_name: Some("Breast Plate".into()), ..Default::default() }),
    ]);
    let mut runtime = Runtime::default();
    runtime.settings.enabled = false;
    runtime.settings.advanced = Script::parse(br#"{"rules":[{"when":{},"color":"green"}]}"#).unwrap();

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    })).expect("headless graphics adapter");
    let info = adapter.get_info();
    eprintln!("{} {:?} {}", info.name, info.backend, info.driver_info);
    assert_eq!(info.backend, wgpu::Backend::Dx12);
    assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let mut renderer = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
    let backdrop = [32u8, 30, 28, 255].repeat((W * H) as usize);
    let mut baseline: Option<Vec<u8>> = None;
    let mut bounds = None;

    for (case, on) in [("off", false), ("on", true), ("restored", false)] {
        runtime.settings.advanced_enabled = on;
        runtime.changed();
        runtime.update(&items, Some(&facts), Instant::now());
        assert!(runtime.take_sounds().is_empty() && runtime.alerts().next().is_none());
        let mut labels = ground_pick::labels_for_frame(&items, &drawn, &[], |h| ground_label_tint(h, None));
        assert_eq!(labels.len(), 2);
        for label in &mut labels {
            assert!(runtime.visible(label.key));
            super::super::style_ground_loot(&runtime, label.key, &mut label.text, || &look.tip);
        }
        assert_eq!(labels[0].text, if on { "ÿc212500 Gold" } else { "12500 ÿc4Gold" });
        assert_eq!(labels[1].text, if on { "ÿc2Breast Plate\nÿc2Stealth" } else { "ÿc5Breast Plate\nStealth" });
        let input = Input::default();
        let mut state = UiState::default();
        let mut ui = Ui::new(&assets, &mut fonts, &input, &mut state, W, H);
        let shown = [&labels[0], &labels[1]];
        let placed = ground_labels::layout(&ui, &look, &shown);
        let rects = [placed[0].rect.arr(), placed[1].rect.arr()];
        assert_eq!(*bounds.get_or_insert(rects), rects, "{case} changed label bounds");
        ground_labels::paint(&mut ui, &look, &shown, &placed, None, 0);

        // Independent expected text in screen order. No chat parser or filter in this pass.
        let mut expected = DrawList::new();
        let style = look.tip.font.align(HAlign::Left, VAlign::Center);
        let line = ui.line_h(&style);
        let [left, top, right, bottom] = look.padding.map(|v| ui.px(v));
        let mut regions = Vec::new();
        for (i, p) in placed.iter().enumerate() {
            let rect = p.rect;
            let rows = if i == 0 { 1 } else { 2 };
            assert!((rect.h - top - bottom - rows as f32 * line).abs() < 0.01);
            expected.rect(rect, look.background);
            for row in 0..rows {
                let runs: &[(&str, Tint)] = match (i, row, on) {
                    (0, _, false) => &[("12500 ", Tint::Default), ("Gold", Tint::Unique)],
                    (0, _, true) => &[("12500 Gold", Tint::Set)],
                    (_, 0, false) => &[("Stealth", Tint::Unique)],
                    (_, 0, true) => &[("Stealth", Tint::Set)],
                    (_, _, false) => &[("Breast Plate", Tint::Socketed)],
                    (_, _, true) => &[("Breast Plate", Tint::Set)],
                };
                let width: f32 = runs.iter().map(|(s, _)| ui.text_width(s, &style)).sum();
                let mut x = rect.x + left + (rect.w - left - right - width) * 0.5;
                let y = rect.y + top + row as f32 * line;
                for &(s, tint) in runs {
                    let w = ui.text_width(s, &style);
                    let mut colored = style;
                    colored.color = look.tip.color(tint);
                    ui.fonts.draw(&mut expected, s, &colored, Rect::new(x, y, w + 1., line), ui.scale);
                    x += w;
                }
                if i == 0 {
                    // Verify green pixels on both sides of the original inline switch.
                    let start = rect.x + left + (rect.w - left - right - width) * 0.5;
                    let prefix = ui.text_width("12500 ", &style);
                    regions.push(Rect::new(start, y, prefix, line));
                    regions.push(Rect::new(start + prefix, y, width - prefix, line));
                } else {
                    regions.push(Rect::new(rect.x, y, rect.w, line));
                }
            }
        }
        let (actual, sounds, _) = ui.finish();
        assert!(sounds.is_empty());
        let mut render = |list: &DrawList| renderer.composite_rgba(
            &device, &queue, &backdrop, W, H, list, &fonts.atlas,
        ).expect("ground label readback");
        let pixels = render(&actual);
        let reference = render(&expected);
        assert_eq!(pixels.len(), (W * H * 4) as usize);
        assert!(pixels == reference, "{case}: glyphs, row order or color differs from reference");
        for (row, area) in regions.iter().enumerate() {
            let mut ink = 0;
            for y in area.y.ceil() as usize..(area.y + area.h).floor() as usize {
                for x in area.x.ceil() as usize..(area.x + area.w).floor() as usize {
                    let k = (y * W as usize + x) * 4;
                    let rgb = &pixels[k..k + 3];
                    if on {
                        if rgb[1] > rgb[0] && rgb[1] > rgb[2] && &baseline.as_ref().unwrap()[k..k + 3] != rgb {
                            ink += 1;
                        }
                    } else if rgb.iter().any(|&v| v > 32) {
                        ink += 1;
                    }
                }
            }
            assert!(ink > 0, "{case}: missing row {row}");
            eprintln!("embedded {case} row={row} ink={ink} rect={area:?}");
        }
        if case == "restored" {
            assert!(baseline.as_ref() == Some(&pixels), "opt-out failed to restore original pixels");
        }
        let file = std::fs::File::create_new(dir.join(format!("embedded-{case}.png"))).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), W, H);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        if case == "off" { baseline = Some(pixels); }
    }
    // Let an external observer watch the actual test device across a module poll.
    // This is after every capture and assertion. No presentation timing is measured.
    if std::env::var("D2R_EMBEDDED_OBSERVE").as_deref() == Ok("1") {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert_eq!(adapter.get_info().backend, wgpu::Backend::Dx12);
        eprintln!("embedded-observation Dx12 1500 ms");
    }
}
