//! Native CPU frames with a synthetic profile. Exercise the draft without saving it.
#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/loot_filter/draw_tests/_hook_draw_tests.rs"));
mod gpu;
mod persist;
use super::{Mode, Panel, Rule, Settings, catalog};
use d2r_ui::{
    assets::{Assets, GameReader},
    draw::{self, DrawList, Rect, Tex},
    text::Fonts,
    ui::{Input, Ui, UiState, id},
};

const W: u32 = 1920;
const H: u32 = 1080;

struct Browser {
    assets: Assets,
    fonts: Fonts,
    state: UiState,
    panel: Panel,
    settings: Settings,
}

impl Browser {
    fn draw(&mut self, input: Input) -> DrawList {
        let mut ui = Ui::new(&self.assets, &mut self.fonts, &input, &mut self.state, W, H);
        assert!(
            !self.panel.draw(&mut ui, &mut self.settings),
            "unexpected live edit"
        );
        let (list, _, _) = ui.finish();
        assert!(self.panel.is_open());
        list
    }

    fn click(&mut self, cursor: [f32; 2]) {
        for down in [true, false] {
            self.draw(Input {
                cursor,
                pressed: down,
                down,
                released: !down,
                ..Default::default()
            });
        }
    }

    fn frame(&mut self, name: &str) -> (DrawList, Vec<u8>) {
        let list = self.draw(Input::default());
        let mut pixels = vec![0; (W * H * 4) as usize];
        draw::raster(&list, &self.fonts.atlas, &mut pixels, W, H);
        #[cfg(d2r_private_overlay)]
        include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/loot_filter/draw_tests/_hook_draw_tests_stmt.rs"));
        assert!(
            pixels.chunks_exact(4).any(|p| p[0] > 100),
            "{name}: dark frame"
        );
        (list, pixels)
    }

    // The branch buttons are right aligned. Scroll the category into view, then
    // scroll again after expansion because the old content height limited travel.
    fn expand(&mut self, group: &catalog::Group, code: &str, root_y: f32) {
        let index = group.children.iter().position(|c| c.code == code).unwrap();
        let key = if group.equipment {
            "loot-equipment"
        } else {
            "loot-items"
        };
        let row_y = root_y + (index + 1) as f32 * 50.;
        self.click([1342., root_y]);
        let wheel = |n| Input {
            cursor: [960., 600.],
            wheel: n,
            ..Default::default()
        };
        self.draw(wheel(-((row_y - 385.) / 50.).floor() as i32));
        let offset = self.state.scroll[&id(&[key])];
        let y = row_y - offset;
        assert!(
            (340.0..825.0).contains(&y),
            "{code}: category outside viewport at {y}"
        );
        self.click([1342., y]);
        self.draw(wheel(-((y - 385.) / 50.).floor() as i32));
    }

    fn columns(&mut self, name: &str) {
        let (list, _) = self.frame(name);
        let slot = self
            .assets
            .sheet(r"PANEL\Loot_Filter\Slot_Colap_3")
            .unwrap();
        let mut counts = [0; 3];
        for q in &list.quads {
            if !matches!(&q.tex, Tex::Sheet(s) if std::sync::Arc::ptr_eq(s, &slot)) {
                continue;
            }
            let [x, y, _, h] = q.dst;
            if h < 40. {
                continue;
            }
            let col = [611., 865., 1119.]
                .iter()
                .position(|left| (x - left).abs() < 3.)
                .unwrap_or_else(|| panic!("{name}: misplaced item at {x},{y}"));
            assert!(
                glyphs(&list, Rect::new(x + 55., y, 190., 48.)) > 0,
                "{name}: empty cell at {x},{y}"
            );
            counts[col] += 1;
        }
        assert_eq!(counts, [5; 3], "{name}: labelled item rows");
    }
}

fn glyphs(list: &DrawList, area: Rect) -> usize {
    list.quads
        .iter()
        .filter(|q| {
            let [x, y, w, h] = q.dst;
            matches!(q.tex, Tex::Glyphs) && area.contains(Rect::new(x, y, w, h).center())
        })
        .count()
}

#[test]
#[ignore = "requires installed 95032 English GameFiles for CPU menu input and glyphs"]
fn installed_rejected_back_retains_typed_draft_and_returns_to_unsaved_list() {
    d2r_assets::gamefiles::require();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let fonts = Fonts::new(&assets).unwrap();
    let mut settings = Settings::default();
    settings.native.name = "Draft".into();
    settings.native.rules = vec![Rule::for_code("Ring", "rin", true, false).unwrap(); 1024];
    let original = settings.native.clone();
    original.encode().unwrap();
    let mut browser = Browser { assets, fonts, settings, panel: Panel::default(), state: UiState::default() };
    browser.panel.open();
    // Simulate storage results only. All editor input and validation go through draw.
    browser.panel.changed(true);
    browser.panel.saved(Err("stale".into()));
    let center = |sprite: &str, x: f32, y: f32| {
        let sheet = browser.assets.sheet(&format!(r"PANEL\Loot_Filter\{sprite}")).unwrap();
        [960. + (x - 865.) * 0.5 + sheet.frame_w as f32 * 0.25,
         (279. + y) * 0.5 + sheet.h as f32 * 0.25]
    };
    let new_rule = center("Btn_New_Rule", 30., 140.);
    let back = center("Btn_Back", 10., 14.);
    let reload = center("Btn_Dis_Ennable", 1010., 1310.);
    browser.click(new_rule);
    assert!(matches!(browser.panel.mode, Mode::Edit { index: None, .. }));
    let name = Rect::new(819., 137., 570., 51.);
    let before = glyphs(&browser.draw(Input::default()), name);
    browser.click(name.center());
    browser.panel.text("XYZ");
    browser.click(back);
    assert!(matches!(&browser.panel.mode, Mode::Edit { error, .. } if !error.is_empty()));
    let (rejected, _) = browser.frame("typed-rejected");
    assert_eq!(glyphs(&rejected, name), before + 3);
    let border = Rect::new(542.5, 844.5, 835., 27.5);
    let tabs = browser.assets.sheet(r"PANEL\Loot_Filter\Tab_main_2").unwrap();
    let top = (279. + 259. + (tabs.h as f32).max(92.)) * 0.5;
    assert!(glyphs(&rejected, Rect::new(542.5, top, 835., 340. - top)) > 0);
    assert_eq!(glyphs(&rejected, border), 0);
    assert_eq!(browser.settings.native, original);

    browser.panel.close();
    assert!(matches!(browser.panel.mode, Mode::List));
    assert!(browser.panel.dirty);
    assert_eq!(browser.panel.status, "stale");
    let (unsaved, _) = browser.frame("unsaved-list");
    // All eight rows are occupied. The message must fit above the scroll
    // viewport even here, with the original first-row and Reload hits below.
    let band = list_status_band(&browser.assets);
    assert!(glyphs(&unsaved, band) >= "Unsavedstale".len());
    assert_eq!(glyphs(&unsaved, border), 0);
    browser.click(reload);
    assert!(matches!(&browser.panel.mode, Mode::Prompt { action: super::Action::Reload, error, .. }
        if error.is_empty()));
    browser.click([1244., 425.]);
    assert!(matches!(browser.panel.mode, Mode::List));
    assert_eq!(browser.panel.status, "stale");
    assert!(!browser.panel.reload(&mut browser.settings, Err("unavailable".into())));
    assert_eq!(browser.panel.status, "unavailable");
    assert!(browser.panel.dirty);
    assert_eq!(browser.settings.native, original);
    browser.click([820., 305.]);
    assert!(matches!(browser.panel.mode, Mode::Edit { index: Some(0), .. }));
}

fn list_status_band(assets: &Assets) -> Rect {
    let height = |name: &str| assets.sheet(&format!(r"PANEL\Loot_Filter\{name}")).unwrap().h as f32;
    let top = (279. + 140. + height("Btn_New_Rule").max(height("Btn_Dis_Ennable"))) * 0.5;
    let first_row = (279. + 270.) * 0.5;
    assert!(top < first_row);
    Rect::new(542.5, top, 835., first_row - top)
}

#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/loot_filter/draw_tests/_hook_draw_tests_b.rs"));

#[test]
#[ignore = "requires installed 95032 GameFiles for CPU rule list input"]
fn installed_shrinking_rules_release_the_captured_thumb_before_regrowth() {
    d2r_assets::gamefiles::require();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let fonts = Fonts::new(&assets).unwrap();
    let thumb = assets.sheet(&super::scroll_parts().thumb).unwrap();
    let mut browser = Browser {
        assets, fonts, state: UiState::default(), panel: Panel::default(), settings: Settings::default(),
    };
    browser.panel.open();
    let rule = Rule::for_code("Ring", "rin", false, true).unwrap();
    browser.settings.native.rules.resize(12, rule.clone());
    let indicator = |list: &DrawList| {
        list.quads.iter().find_map(|q| {
            let [x, y, w, h] = q.dst;
            matches!(&q.tex, Tex::Sheet(s) if std::sync::Arc::ptr_eq(s, &thumb))
                .then_some(Rect::new(x, y, w, h))
        })
    };
    let top = indicator(&browser.draw(Input::default())).unwrap();
    let key = id(&["loot/rules"]);
    let capture = id(&["loot/rules", "thumb"]);
    browser.draw(Input { cursor: top.center(), pressed: true, down: true, ..Default::default() });
    assert_eq!(browser.state.active, Some(capture));
    let held = || Input { cursor: [top.center()[0], 808.], down: true, ..Default::default() };
    browser.draw(held());
    assert_eq!(browser.state.scroll[&key], 12. * 65. - 517.5);

    // Seven full rows fit. Keep the physical button down across both list changes.
    browser.settings.native.rules.truncate(7);
    let short = browser.draw(Input { cursor: [820., 305.], wheel: -1, ..held() });
    assert!(indicator(&short).is_none());
    assert!(!browser.state.scroll.contains_key(&key));
    assert_ne!(browser.state.active, Some(capture));
    browser.settings.native.rules.resize(12, rule);
    let restored = browser.draw(held());
    assert_eq!(browser.state.scroll[&key], 0.);
    assert_eq!(indicator(&restored).unwrap().y, top.y);
    browser.draw(Input { cursor: top.center(), released: true, ..Default::default() });
    browser.click([820., 305.]);
    assert!(matches!(browser.panel.mode, Mode::Edit { index: Some(0), .. }));
    assert!(!browser.panel.dirty);
}

#[test]
#[ignore = "requires installed 95032 GameFiles and CPU rasterization"]
fn installed_95032_loot_filter_frames() {
    d2r_assets::gamefiles::require();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let groups = catalog::load(&assets).unwrap();
    let group = |code: &str| groups.iter().find(|g| g.code == code).unwrap();
    let fonts = Fonts::new(&assets).unwrap();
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
        assets,
        fonts,
        state: UiState::default(),
        panel: Panel::default(),
        settings,
    };
    browser.panel.open();
    let (list, _) = browser.frame("rules");
    for i in 0..4 {
        assert!(
            glyphs(&list, Rect::new(680., 275. + i as f32 * 65., 497., 60.)) >= 4,
            "rule {i}"
        );
    }
    browser.click([820., 305.]);
    assert!(matches!(
        browser.panel.mode,
        Mode::Edit { index: Some(0), .. }
    ));
    let (editor, _) = browser.frame("editor");
    assert!(
        glyphs(&editor, Rect::new(525., 340., 830., 310.)) > 30,
        "equipment options"
    );
    browser.expand(group("weap"), "amazo", 740.);
    browser.columns("amazon");

    browser.click([1175., 292.]);
    let (checked, on) = browser.frame("gold-checked");
    browser.click([539., 390.]);
    let (disabled, off) = browser.frame("gold-disabled");
    let checkbox = browser
        .assets
        .sheet(r"PANEL\Loot_Filter\LootFilter_Large_List_Btn_Checkbox")
        .unwrap();
    for (list, frame) in [(&checked, 4), (&disabled, 0)] {
        assert!(
            list.quads.iter().any(|q| {
                let [x, y, w, h] = q.dst;
                matches!(&q.tex, Tex::Sheet(s) if std::sync::Arc::ptr_eq(s, &checkbox))
                    && Rect::new(x, y, w, h).contains([539., 390.])
                    && q.src[0] == checkbox.frame_rect(frame)[0] as f32
            }),
            "gold checkbox frame {frame}"
        );
    }
    let gold = Rect::new(522., 370., 844., 50.);
    assert!(
        glyphs(&checked, gold) >= glyphs(&disabled, gold) + 5,
        "gold threshold"
    );
    assert!(on != off, "gold toggle left pixels unchanged");
    browser.expand(group("misc"), "potis", 490.);
    browser.columns("potions");
    assert_eq!(browser.settings.native, original);
}
