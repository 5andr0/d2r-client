//! Exercise the real read-only preflight and retry through the rule editor.
use super::{Assets, Browser, Fonts, GameReader, Mode, Panel, Rule, Scratch, UiState, click, store};
use std::{fs, path::PathBuf};

// Operate only on a file written by this test in Scratch's exclusive directory.
// Keep no open handle during Save, so a sharing violation cannot mask the result.
struct ReadOnly {
    path: PathBuf,
    original: fs::Permissions,
}

impl ReadOnly {
    fn protect(scratch: &Scratch, leaf: &str) -> Self {
        assert!(matches!(leaf, "loot.fltr" | "loot-settings.json"));
        let path = scratch.0.join(leaf);
        let meta = fs::symlink_metadata(&path).unwrap();
        assert!(meta.is_file() && !meta.permissions().readonly());
        let original = meta.permissions();
        let mut protected = original.clone();
        protected.set_readonly(true);
        fs::set_permissions(&path, protected).unwrap();
        Self { path, original }
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        // Restore the original Windows attributes even if a UI assertion unwinds.
        let _ = fs::set_permissions(&self.path, self.original.clone());
    }
}

#[test]
#[ignore = "requires installed 95032 English assets and a dedicated Windows NTFS scratch process"]
fn installed_read_only_save_preserves_editor_changes_and_retries_without_reload() {
    let scratch = Scratch::new();
    d2r_assets::gamefiles::require();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let fonts = Fonts::new(&assets).unwrap();
    let mut seed = store::load().unwrap();
    seed.native.name = "Gear".into();
    seed.native.rules.push(Rule::for_code("Ring", "rin", false, true).unwrap());
    store::save(&seed).unwrap();
    let mut b = Browser {
        assets,
        fonts,
        settings: store::load().unwrap(),
        panel: Panel::default(),
        state: UiState::default(),
    };
    b.panel.open();
    let center = |sprite: &str, x: f32, y: f32| {
        let sheet = b.assets.sheet(&format!(r"PANEL\Loot_Filter\{sprite}")).unwrap();
        [
            960. + (x - 865.) * 0.5 + sheet.frame_w as f32 * 0.25,
            (279. + y) * 0.5 + sheet.h as f32 * 0.25,
        ]
    };
    let back = center("Btn_Back", 10., 14.);
    let toggle = center("LootFilter_Large_List_Btn_Checkbox", 30., 1325.);
    let save = center("Btn_Dis_Ennable", 1374., 1310.);
    let mut expected = seed.native.clone();
    for (leaf, suffix, enabled) in [("loot.fltr", "A", true), ("loot-settings.json", "B", false)] {
        let before = scratch.pair();
        assert!(!b.panel.dirty);
        click(&mut b, [820., 305.], false);
        assert!(matches!(b.panel.mode, Mode::Edit { index: Some(0), .. }));
        click(&mut b, [1104., 162.5], false);
        b.panel.text(suffix);
        assert_eq!(b.settings.native, expected);
        click(&mut b, back, true);
        expected.rules[0].name.push_str(suffix);
        assert!(matches!(b.panel.mode, Mode::List));
        assert_eq!(b.settings.native, expected);
        click(&mut b, toggle, true);
        assert_eq!(b.settings.enabled, enabled);
        assert!(b.panel.dirty);

        let path = d2r_ui::options::store::file::settings_dir().unwrap().join(leaf);
        {
            let _guard = ReadOnly::protect(&scratch, leaf);
            click(&mut b, save, false);
            assert_eq!(b.panel.status, format!("Read-only loot file: {}", path.display()));
            assert!(fs::metadata(&path).unwrap().permissions().readonly());
            assert!(b.panel.dirty && matches!(b.panel.mode, Mode::List));
            assert_eq!(b.settings.native, expected);
            assert_eq!(b.settings.enabled, enabled);
            assert_eq!(scratch.pair(), before);
        }
        assert!(!fs::metadata(&path).unwrap().permissions().readonly());

        // No intervening reload, re-edit or baseline replacement.
        click(&mut b, save, false);
        assert_eq!(b.panel.status, "Saved");
        assert!(!b.panel.dirty);
        let reopened = store::load().unwrap();
        assert_eq!(reopened.native, expected);
        assert_eq!(reopened.enabled, enabled);
        assert!(!reopened.advanced_enabled);
        let after = scratch.pair();
        assert_ne!(before[0], after[0]);
        assert_ne!(before[1], after[1]);
    }
}
