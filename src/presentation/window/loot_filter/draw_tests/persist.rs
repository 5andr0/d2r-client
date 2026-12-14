//! Real panel clicks against a fresh, explicitly redirected settings directory.
use super::{Assets, Browser, Fonts, GameReader, H, Input, Mode, Panel, Rule, Ui, UiState, W};
use crate::loot::{native::Profile, store};
use std::{env, fs, path::PathBuf};

#[cfg(windows)]
mod readonly;
#[cfg(d2r_private_overlay)]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/.workspace/private/src/presentation/window/loot_filter/draw_tests/persist/_hook_persist.rs"));

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        // Never set process environment variables or use the default settings location.
        let temp = env::temp_dir();
        assert!(temp.is_absolute());
        let dir = temp.join("loot-panel-persistence");
        let explicit = env::var_os("D2R_SETTINGS_DIR").expect("explicit scratch override required");
        assert_eq!(PathBuf::from(explicit), dir);
        assert_eq!(d2r_ui::options::store::file::settings_dir().as_ref(), Some(&dir));
        fs::create_dir(&dir).expect("scratch must be new and exclusive");
        Self(dir)
    }

    fn pair(&self) -> [Vec<u8>; 2] {
        assert_eq!(fs::read_dir(&self.0).unwrap().count(), 2);
        ["loot.fltr", "loot-settings.json"].map(|name| fs::read(self.0.join(name)).unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for name in ["loot.fltr", "loot-settings.json"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

// Browser::click asserts that the live filter never changes. Here switches,
// profile selection and confirmed reload must each invalidate it exactly once.
fn click(b: &mut Browser, cursor: [f32; 2], changes: bool) {
    for down in [true, false] {
        let input = Input {
            cursor,
            pressed: down,
            down,
            released: !down,
            ..Default::default()
        };
        let mut ui = Ui::new(&b.assets, &mut b.fonts, &input, &mut b.state, W, H);
        let changed = b.panel.draw(&mut ui, &mut b.settings);
        let _ = ui.finish();
        assert_eq!(changed, !down && changes, "cursor {cursor:?}, down {down}");
        assert!(b.panel.is_open());
    }
}

#[test]
#[ignore = "requires installed 95032 English assets and a dedicated Windows NTFS scratch process"]
fn installed_stale_save_reload_and_retry_persist_profile_and_switches() {
    let scratch = Scratch::new();
    d2r_assets::gamefiles::require();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let fonts = Fonts::new(&assets).unwrap();
    let mut seed = store::load().unwrap();
    seed.native.name = "Gear".into();
    let mut spare = Profile::default();
    spare.name = "Spare".into();
    spare.rules.push(Rule::for_code("Ring", "rin", true, false).unwrap());
    seed.profiles.push(spare.clone());
    store::save(&seed).unwrap();

    let mut b = Browser {
        assets,
        fonts,
        settings: store::load().unwrap(),
        panel: Panel::default(),
        state: UiState::default(),
    };
    b.panel.open();
    assert!(!b.settings.enabled && !b.settings.advanced_enabled);
    let center = |sprite: &str, x: f32, y: f32| {
        let sheet = b.assets.sheet(&format!(r"PANEL\Loot_Filter\{sprite}")).unwrap();
        [x + sheet.frame_w as f32 * 0.25, y + sheet.h as f32 * 0.25]
    };
    let footer = |sprite: &str, x: f32, y: f32| {
        center(sprite, 960. + (x - 865.) * 0.5, (279. + y) * 0.5)
    };
    let native = footer("LootFilter_Large_List_Btn_Checkbox", 30., 1325.);
    let advanced = footer("LootFilter_Large_List_Btn_Checkbox", 480., 1325.);
    let reload = footer("Btn_Dis_Ennable", 1010., 1310.);
    let save = footer("Btn_Dis_Ennable", 1374., 1310.);
    let confirm = center(
        "Chronicle_Btn_Confirm",
        960. + (421. - 627.) * 0.5,
        540. + (527. - 275.) * 0.5,
    );

    click(&mut b, native, true);
    assert!(b.settings.enabled && !b.settings.advanced_enabled && b.panel.dirty);
    let mut other = store::load().unwrap();
    other.native.name = "External".into();
    store::save(&other).unwrap();
    let committed = scratch.pair();

    click(&mut b, save, false);
    assert_eq!(b.panel.status, "Loot files changed. Preserve edits before Reload.");
    assert!(b.panel.dirty && b.settings.enabled && !b.settings.advanced_enabled);
    assert_eq!(b.settings.native, seed.native);
    assert_eq!(scratch.pair(), committed);

    // A refused write cannot advance this session's baseline.
    click(&mut b, save, false);
    assert_eq!(b.panel.status, "Loot files changed. Preserve edits before Reload.");
    assert!(b.panel.dirty && b.settings.enabled);
    assert_eq!(scratch.pair(), committed);

    // Only confirmed Reload discards the stale draft. Reapply the intended changes.
    click(&mut b, reload, false);
    assert!(matches!(b.panel.mode, Mode::Prompt { action: super::super::Action::Reload, .. }));
    assert!(b.panel.dirty && b.settings.enabled);
    click(&mut b, confirm, true);
    assert!(matches!(b.panel.mode, Mode::List));
    assert_eq!(b.panel.status, "Reloaded");
    assert!(!b.panel.dirty && !b.settings.enabled && !b.settings.advanced_enabled);
    assert_eq!(b.settings.native, other.native);
    assert_eq!(scratch.pair(), committed);

    click(&mut b, native, true);
    click(&mut b, advanced, true);
    assert!(b.settings.enabled && b.settings.advanced_enabled);
    click(&mut b, [945., 163.], false);
    let Mode::Profiles { field } = &b.panel.mode else { panic!("profile list did not open") };
    let second = [field.center()[0], field.bottom() + 1.5 * field.h];
    click(&mut b, second, true);
    assert_eq!(b.settings.native, spare);
    assert!(b.panel.dirty);
    click(&mut b, save, false);
    assert_eq!(b.panel.status, "Saved");
    assert!(!b.panel.dirty);
    let first = store::load().unwrap();
    assert!(first.enabled && first.advanced_enabled);
    assert_eq!(first.native, spare);
    assert_eq!(first.profiles, vec![other.native.clone()]);
    let saved = scratch.pair();

    // A second Save must use the baseline from the first successful Save.
    // Opposite switch values expose accidental coupling.
    click(&mut b, native, true);
    assert!(!b.settings.enabled && b.settings.advanced_enabled && b.panel.dirty);
    click(&mut b, save, false);
    assert_eq!(b.panel.status, "Saved");
    assert!(!b.panel.dirty);
    let reopened = store::load().unwrap();
    assert!(!reopened.enabled && reopened.advanced_enabled);
    assert_eq!(reopened.native, spare);
    assert_eq!(reopened.profiles, vec![other.native]);
    let final_pair = scratch.pair();
    assert_eq!(final_pair[0], saved[0]);
    assert_ne!(final_pair[1], saved[1]);
}
