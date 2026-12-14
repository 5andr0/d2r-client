//! Shared cube close fixture (sound, 2026-11-27). It prints SKIP without an installed game.
//!
//! The ui Horadric Cube panel with the installed `horadriccubelayouthd.json` is clicked through `Ui` frames at
//! 1920x1080, as the window draws it. Each frame's sounds go through the shared sender (window.rs `tx.frame`) and
//! are drained as the network side does (play.rs `ui_sound_rx`).
//! - The close button plays its installed layout `sound` (`cursor_close_window_hd`) once, on the click.
//! - The host's close gate (`d2_gs::cube_commands::CubeGuard`, play.rs `Action::CloseCube`) adds no sound.
//!   This holds whether it sends client 0x4F 23 or refuses it (no server open any more).
//! - A click on the closed panel, and the server's own end (0x77 12, `CubeSession`), add nothing.
//!
//! HOST POLICY, as for the waypoint close: the click plays the cue, not the server's answer.

use super::*;
use d2r_ui::assets::{Assets, GameReader};
use d2r_ui::horadric_cube_panel::{CubeEvent, CubeFrame, CubeLayout, CubePanel, SERVER_GRID};
use d2r_ui::inventory::Inventory;
use d2r_ui::text::Fonts;
use d2r_ui::ui::{Input, Ui, UiState, LAYOUT_HEIGHT};
use d2_gs::cube_commands::{CubeCommand, CubeFacts, CubeGuard, CubeSession, UPDATEUI_CLOSETRADE, UPDATEUI_OPENCUBE};

#[test]
fn ui_sounds_installed_cube_close() {
    let reader = GameReader::new().expect("the installed game files");
    let assets = Assets::load(Box::new(reader)).unwrap();
    let mut fonts = Fonts::new(&assets).unwrap();
    let layout = CubeLayout::load(&assets).expect("installed cube layout");
    let close = layout.close.as_ref().expect("installed close button");
    assert_eq!(close.sound.as_deref(), Some("cursor_close_window_hd"));
    assert!(layout.transmute.as_ref().expect("installed Transmute button").sound.is_none());
    let (w, h) = (1920, 1080);
    let scale = h as f32 / LAYOUT_HEIGHT;
    let origin = [layout.anchor[0] * w as f32 + layout.rect.x * scale, layout.anchor[1] * h as f32 + layout.rect.y * scale];
    let inside = [origin[0] + (close.at[0] + 10.) * scale, origin[1] + (close.at[1] + 10.) * scale];
    let cube = Inventory { size: SERVER_GRID, equipment: &[], items: &[] };
    let frame = CubeFrame { cube: &cube, carried: None, inventory: None };
    let mut state = UiState::default();
    let (tx, mut rx) = channel_with(false);
    let mut click = |panel: &mut CubePanel| {
        let mut out = None;
        for input in [Input { cursor: inside, down: true, pressed: true, ..Default::default() }, Input { cursor: inside, released: true, ..Default::default() }] {
            let mut ui = Ui::new(&assets, &mut fonts, &input, &mut state, w, h);
            out = out.or(panel.draw(&mut ui, &layout, &frame));
            let (_, frame_sounds, _) = ui.finish();
            tx.frame(&frame_sounds);
        }
        out
    };
    let none: Vec<String> = Vec::new();
    let mut session = CubeSession::default();
    let mut guard = CubeGuard::default();

    // the server's open shows the panel: silent
    session.on_trade_ui(UPDATEUI_OPENCUBE);
    let mut panel = CubePanel::default();
    panel.set_open(true);
    assert_eq!(rx.drain(), none);

    // the close button: one cue on the click; the host's accepted close (0x4F 23) adds nothing
    assert_eq!(click(&mut panel), Some(CubeEvent::Close));
    assert_eq!(rx.drain(), vec!["cursor_close_window_hd".to_owned()], "one close cue");
    let facts = CubeFacts { open: session.is_open(), trading: false, item_pending: false, items: None };
    assert_eq!(guard.close(&facts), Ok(CubeCommand::Close));
    session.close();
    assert_eq!(click(&mut panel), None, "the closed panel has no close button");
    assert_eq!(rx.drain(), none, "nothing after the close");

    // the server's own end (0x77 12): silent
    session.on_trade_ui(UPDATEUI_OPENCUBE);
    panel.set_open(true);
    session.on_trade_ui(UPDATEUI_CLOSETRADE);
    assert!(!session.is_open());
    assert_eq!(rx.drain(), none);

    // a close the host refuses (the panel still drawn after the server's end, before the snapshot drops it): the
    // click's one cue, nothing from the refusal
    assert_eq!(click(&mut panel), Some(CubeEvent::Close));
    let facts = CubeFacts { open: session.is_open(), trading: false, item_pending: false, items: None };
    assert!(guard.close(&facts).is_err());
    assert_eq!(rx.drain(), vec!["cursor_close_window_hd".to_owned()], "one cue, the refused close adds none");
}
