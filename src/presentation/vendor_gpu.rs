use super::*;
use crate::presentation::VendorMode;
use d2r_ui::{assets::GameReader, draw::Tex, gpu::Renderer, text::Fonts, ui::UiState};
use std::{fs, path::PathBuf};

const W: u32 = 1920;
const H: u32 = 1080;

#[test]
#[ignore = "Windows GPU, installed build 95032 and a fresh VENDOR_DISMISS_GPU_DUMP directory"]
fn installed_refusal_dismiss_pixels() {
    let dir =
        PathBuf::from(std::env::var_os("VENDOR_DISMISS_GPU_DUMP").expect("explicit output path"));
    assert!(dir.is_absolute());
    fs::create_dir(&dir).expect("use a new directory under an existing parent");
    let files = d2r_assets::gamefiles::require();
    let marker = files
        .read("data/global/dataversionbuild.txt")
        .expect("installed build");
    let build = std::str::from_utf8(&marker)
        .unwrap()
        .trim_start_matches('\u{feff}')
        .trim();
    assert_eq!(build, "95032");
    let mut assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let mut presenter = VendorPresenter::load(&assets);
    let mut shop = VendorView {
        npc: 31,
        opened: 1,
        ..VendorView::empty(VendorMode::Trade)
    };
    assert!(presenter.follow(Some(&shop)));
    let notice = TradeNotice::Refused {
        code: 12,
        text: "@TransactionResults10",
        serial: 1,
    };
    shop.notice = Some(notice);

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
    assert!(matches!(
        info.device_type,
        wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu
    ));
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("vendor dismissal"),
        ..Default::default()
    }))
    .unwrap();
    let background: Vec<u8> = std::iter::repeat_n([40, 40, 40, 255], (W * H) as usize)
        .flatten()
        .collect();
    let idle = Input {
        cursor: [-1., -1.],
        ..Default::default()
    };
    let mut failures = Vec::new();
    for (name, large) in [("normal", false), ("large", true)] {
        if large {
            assets.set_large_font(true);
            presenter.reload_layouts(&assets);
        }
        assert_eq!(assets.large_font(), large);
        let key = ["strOk", "ok"]
            .into_iter()
            .find(|k| assets.strings.get(*k).is_some_and(|s| !s.trim().is_empty()))
            .expect("installed acknowledgement");
        let label = &assets.strings[key];
        let prompt = assets.text(notice.text());
        let layout = ConfirmLayout::load(&assets).expect("installed confirmation layout");
        let b = &layout.dismiss;
        let style = b.style.clone().align(HAlign::Center, VAlign::Center);

        // Independent atlases and renderers prevent stale GPU uploads masking missing glyphs.
        let render = |list: d2r_ui::draw::DrawList, fonts: &Fonts| {
            let mut renderer = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
            Renderer::composite_rgba_with(&device, &queue, &background, W, H, |enc, target| {
                renderer.encode(&device, &queue, enc, target, &list, &fonts.atlas, W, H);
            })
            .expect("GPU readback")
        };
        let reference = |with_label: bool| {
            let mut fonts = Fonts::new(&assets).unwrap();
            let mut state = UiState::default();
            let mut ui = Ui::new(&assets, &mut fonts, &idle, &mut state, W, H);
            let origin = ui.anchored(layout.anchor, layout.frame.at);
            ui.image(&layout.frame.sheet, layout.frame.frame, origin, [1.; 4]);
            layout.draw_prompt(&mut ui, origin, &prompt);
            assert!(ui.list.quads.iter().any(|q| matches!(q.tex, Tex::Glyphs)));
            let at = [origin[0] + ui.px(b.at[0]), origin[1] + ui.px(b.at[1])];
            let [w, h] = ui.sheet_px(&b.sheet);
            let button = Rect::new(at[0], at[1], w, h);
            // Keep the idle button art in both controls. Only the expected frame adds text.
            ui.button(
                "vendor_notice/dismiss",
                &b.sheet,
                b.frames,
                at,
                "",
                &style,
                true,
                false,
                None,
            );
            let start = ui.list.quads.len();
            if with_label {
                ui.text(label, &style, button);
            }
            let glyphs = ui.list.quads[start..]
                .iter()
                .filter(|q| matches!(q.tex, Tex::Glyphs) && q.tint[3] > 0.)
                .map(|q| q.dst)
                .collect::<Vec<_>>();
            (render(ui.finish().0, &fonts), button, glyphs)
        };
        let (control, button, _) = reference(false);
        let (expected, rect, glyphs) = reference(true);
        assert_eq!(button, rect);
        let mut fonts = Fonts::new(&assets).unwrap();
        let mut state = UiState::default();
        let mut ui = Ui::new(&assets, &mut fonts, &idle, &mut state, W, H);
        presenter.draw_notice(&mut ui, Some(&shop));
        let actual = render(ui.finish().0, &fonts);
        for (kind, rgba) in [
            ("prompt", &control),
            ("expected", &expected),
            ("actual", &actual),
        ] {
            assert_eq!(rgba.len(), background.len());
            fs::write(dir.join(format!("{name}_{kind}.rgba")), rgba).unwrap();
        }

        let mut mismatches = 0usize;
        let mut outside = 0usize;
        let mut hits = vec![0usize; glyphs.len()];
        let mut changed = 0usize;
        for (i, pixel) in actual.chunks_exact(4).enumerate() {
            let off = i * 4;
            if pixel != &expected[off..off + 4] {
                mismatches += 1;
            }
            if pixel[..3] == control[off..off + 3] {
                continue;
            }
            changed += 1;
            let point = [(i as u32 % W) as f32 + 0.5, (i as u32 / W) as f32 + 0.5];
            let mut covered = false;
            for (hit, &[x, y, w, h]) in hits.iter_mut().zip(&glyphs) {
                if Rect::new(x, y, w, h).contains(point) {
                    *hit += 1;
                    covered = true;
                }
            }
            if !button.contains(point) || !covered {
                outside += 1;
            }
        }
        let passed = mismatches == 0
            && outside == 0
            && changed > 0
            && !hits.is_empty()
            && hits.iter().all(|n| *n > 0)
            && presenter.notice_modal(Some(&shop))
            && presenter.take_requests().is_empty();
        let data = serde_json::json!({
            "build":build,"adapter":info.name,"driver":info.driver_info,"backend":format!("{:?}",info.backend),
            "size":[W,H],"format":"Rgba8Unorm","large_font":large,"notice":notice.text(),"prompt":prompt,
            "key":key,"label":label,"button_xywh":button.arr(),"glyphs_xywh":glyphs,
            "changed_rgb":changed,"changed_per_glyph":hits,"outside_button_or_glyph":outside,
            "actual_expected_rgba_mismatches":mismatches,"passed":passed
        });
        fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&data).unwrap(),
        )
        .unwrap();
        eprintln!("{name}: {data}");
        if !passed {
            failures.push(name);
        }
    }
    assert!(
        failures.is_empty(),
        "vendor dismissal failures: {failures:?}"
    );
}
