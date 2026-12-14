//! Installed merchant button audio through the same frame sender and network queue as Play.

use d2r_ui::assets::{Assets, GameReader};
use d2r_ui::text::Fonts;
use d2r_ui::ui::{Input, LAYOUT_HEIGHT, Ui, UiState};
use d2r_ui::vendor_panel::{
    SERVER_GRID, VendorAction, VendorFrame, VendorInput, VendorLayout, VendorMode, VendorPanel,
};

#[test]
fn ui_sounds_installed_vendor_button_cues() {
    let reader = GameReader::new().expect("the installed game files");
    let assets = Assets::load(Box::new(reader)).unwrap();
    let layout = VendorLayout::load(&assets).expect("installed merchant layout");
    let mut fonts = Fonts::new(&assets).unwrap();
    let (tx, mut rx) = super::channel_with(false);
    let (w, h) = (1920, 1080);
    let scale = h as f32 / LAYOUT_HEIGHT;
    let mut widgets = UiState::default();

    let mut frame = |panel: &mut VendorPanel, mode, input: Input| {
        let data = VendorFrame {
            mode,
            title: None,
            store: &[],
            grid: SERVER_GRID,
            gold_bank: None,
            available: None,
            repair_all_cost: None,
            inventory: None,
        };
        let mut ui = Ui::new(&assets, &mut fonts, &input, &mut widgets, w, h);
        let action = panel.draw(&mut ui, &layout, &data, VendorInput::default());
        let (_, sound_keys, _) = ui.finish();
        tx.frame(&sound_keys);
        (action, rx.drain())
    };
    let quiet = || (None, Vec::<String>::new());
    for (mode, button, action, key, row) in [
        (
            VendorMode::Repair, &layout.repair, VendorAction::Repair,
            "pass", "cursor_pass",
        ),
        (
            VendorMode::Repair, &layout.repair_all, VendorAction::RepairAll,
            "pass", "cursor_pass",
        ),
        (
            VendorMode::Gamble, &layout.refresh, VendorAction::Refresh,
            "cursor_gamble_refresh_hd", "cursor_gamble_refresh_hd",
        ),
        (
            VendorMode::Trade, &layout.close, VendorAction::Close,
            "cursor_close_window_hd", "cursor_close_window_hd",
        ),
    ] {
        let button = button.as_ref().expect("installed merchant button");
        assert_eq!(button.sound.as_deref(), Some(key), "{action:?}");
        let cursor = [
            layout.anchor[0] * w as f32 + (layout.rect.x + button.at[0] + 10.) * scale,
            layout.anchor[1] * h as f32 + (layout.rect.y + button.at[1] + 10.) * scale,
        ];
        let press = || Input { cursor, down: true, pressed: true, ..Default::default() };
        let release = |cursor| Input { cursor, released: true, ..Default::default() };
        let idle = || Input { cursor: [-1., -1.], ..Default::default() };
        let mut panel = VendorPanel::default();

        panel.set_open(true);
        assert_eq!(frame(&mut panel, mode, idle()), quiet(), "{action:?}: open");
        // A modal over the store owns the press and release.
        panel.block_input(true);
        assert_eq!(frame(&mut panel, mode, press()), quiet(), "{action:?}: blocked press");
        assert_eq!(frame(&mut panel, mode, release(cursor)), quiet(), "{action:?}: blocked release");
        panel.block_input(false);

        assert_eq!(frame(&mut panel, mode, press()), quiet(), "{action:?}: cancelled press");
        assert_eq!(frame(&mut panel, mode, release([-1., -1.])), quiet(), "{action:?}: release outside");
        assert_eq!(frame(&mut panel, mode, press()), quiet(), "{action:?}: accepted press");
        assert_eq!(
            frame(&mut panel, mode, release(cursor)),
            (Some(action), vec![row.to_owned()]),
            "{action:?}: one layout cue on click"
        );
        assert_eq!(frame(&mut panel, mode, idle()), quiet(), "{action:?}: following frame");
        panel.set_open(false);
        assert_eq!(frame(&mut panel, mode, press()), quiet(), "{action:?}: closed press");
        assert_eq!(frame(&mut panel, mode, release(cursor)), quiet(), "{action:?}: closed release");
    }
}
