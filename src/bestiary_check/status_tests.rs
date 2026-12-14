//! Device-free comparisons against the installed page's own status draws.
use super::{GameReader, H, Input, Overlay, Screen, W, stage_picker};
use d2r_bestiary_view::ui::PreviewStatus;
use d2r_ui::draw::{DrawList, Rect};

const LOADING: &str = "Loading animation effects...";

fn page() -> Overlay {
    d2r_assets::gamefiles::require();
    let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
    overlay.open(Screen::Bestiary);
    overlay.bestiary.wait_loaded().unwrap();
    overlay.bestiary.view_attached = true;
    assert!(overlay.bestiary.select_by_name("duriel"));
    assert!(overlay.bestiary.pick_anim("DT"));
    overlay
}

fn layout(overlay: &mut Overlay) -> DrawList {
    let idle = Input {
        cursor: [-1., -1.],
        ..Default::default()
    };
    let menu = overlay.frame(&idle, W, H);
    let mut list = DrawList::new();
    // HUD before the page, popup above it, including a quad over the label.
    list.rect(Rect::new(0., 0., 10., 10.), [1.; 4]);
    overlay.bestiary.offset_quads_from(list.quads.len());
    list.quads.extend(menu.list.quads);
    list.rect(Rect::new(920., 520., 80., 30.), [1.; 4]);
    list
}

fn same_list(actual: &DrawList, expected: &DrawList) {
    assert_eq!(actual.quads.len(), expected.quads.len());
    for (i, (a, b)) in actual.quads.iter().zip(&expected.quads).enumerate() {
        assert_eq!(
            (a.tex.key(), a.src, a.dst, a.tint, a.hsv),
            (b.tex.key(), b.src, b.dst, b.tint, b.hsv),
            "quad {i}"
        );
    }
}

#[test]
fn installed_first_ready_act2_and_stone_remove_only_the_loader() {
    let mut overlay = page();
    for stage in ["act2", "stone"] {
        stage_picker::pick(super::parse_stage_name(stage).unwrap(), |input| {
            let menu = overlay.frame(&input, W, H);
            stage_picker::Page::read(&overlay, &menu.list)
        })
        .unwrap();
        overlay.bestiary.view_drawn = false;
        overlay.bestiary.view_error = Some(LOADING.into());
        let mut list = layout(&mut overlay);
        let pending = PreviewStatus::from_page(&overlay);
        let request = overlay.bestiary.preview_request().unwrap().clone();
        assert_eq!(overlay.bestiary.view().unwrap().mode, "DT");
        let before = list.quads.len();
        overlay.bestiary.view_drawn = true;
        overlay.bestiary.view_error = None;
        assert_eq!(pending.refresh(&mut overlay, &mut list), Ok(None));
        assert!(list.quads.len() < before);
        assert_eq!(overlay.bestiary.preview_request(), Some(&request));
        // Independent, already-ready page as the reference for both UI passes.
        same_list(&list, &layout(&mut overlay));
    }
}

#[test]
fn installed_current_loading_and_failure_use_the_page_font_and_placement() {
    let mut overlay = page();
    let _ = layout(&mut overlay);
    for (drawn, message) in [
        (false, LOADING),
        (false, LOADING),
        (true, LOADING),
        (true, "Stone floor unavailable. See the viewer log."),
        (false, "Render view: the load thread stopped"),
    ] {
        let mut list = layout(&mut overlay);
        let before = list.quads.len();
        let new_notice = overlay.bestiary.view_error.is_none();
        let previous = PreviewStatus::from_page(&overlay);
        overlay.bestiary.view_drawn = drawn;
        overlay.bestiary.view_error = Some(message.into());
        assert_eq!(
            previous.refresh(&mut overlay, &mut list),
            Ok(Some(message.into()))
        );
        assert_eq!(overlay.bestiary.view_error.as_deref(), Some(message));
        if new_notice {
            // A newly inserted label goes below all chrome. Move it to the
            // page's usual position before the popup for the comparison.
            let count = list.quads.len() - before;
            assert!(count > 0);
            let start = overlay.bestiary.cinematic_viewport().unwrap().quads_from;
            let popup = list.quads.len() - 1;
            list.quads[start..popup].rotate_left(count);
        }
        same_list(&list, &layout(&mut overlay));
    }
}

#[test]
fn installed_unmatched_status_does_not_discard_other_quads() {
    let mut overlay = page();
    overlay.bestiary.view_error = Some(LOADING.into());
    let mut list = layout(&mut overlay);
    let pending = PreviewStatus::from_page(&overlay);
    overlay.bestiary.view_error = None;
    list.quads
        .truncate(overlay.bestiary.cinematic_viewport().unwrap().quads_from);
    let before = list.quads.len();
    assert!(pending.refresh(&mut overlay, &mut list).is_err());
    assert_eq!(list.quads.len(), before);
}

#[test]
fn installed_act_switch_after_recovery_failure_retires_stale_status() {
    use crate::presentation::bestiary_input::PreviewPointer;
    use std::time::Instant;

    d2r_assets::gamefiles::require();
    let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
    overlay.open(Screen::Bestiary);
    overlay.bestiary.wait_loaded().unwrap();
    overlay.bestiary.view_attached = true;
    assert!(overlay.bestiary.select_by_name("tyrael1"));
    assert!(overlay.bestiary.pick_anim("NU"));
    let serial = overlay.bestiary.preview_serial();
    let mut pointer = PreviewPointer::default();

    // Inject only renderer replies. Drive the real dropdown, including the
    // first input frame on which its backdrop changes under a visible error.
    let failed = "Act 2 scenery unavailable: incomplete scene";
    let loading = "Loading character-select scene...";
    for (name, reply) in [("act2", failed), ("act1", loading), ("act2", loading)] {
        let target = super::parse_stage_name(name).unwrap();
        let expected = stage_picker::STAGES[target].1;
        let mut changed = false;
        stage_picker::pick(target, |mut input| {
            pointer.route(&mut overlay, &mut input, [W, H], Instant::now());
            let mut menu = overlay.frame(&input, W, H);
            if !changed && overlay.bestiary.cinematic_viewport().unwrap().backdrop == expected {
                changed = true;
                let previous = PreviewStatus::from_page(&overlay);
                overlay.bestiary.view_drawn = false;
                overlay.bestiary.view_error = Some(reply.into());
                let submitted = previous.refresh(&mut overlay, &mut menu.list).unwrap().unwrap();
                assert_eq!(submitted.split_whitespace().collect::<Vec<_>>().join(" "), reply);
            }
            stage_picker::Page::read(&overlay, &menu.list)
        }).unwrap();
        assert!(changed);
        let view = overlay.bestiary.view().unwrap();
        assert_eq!(view.cinematic_scene, expected.act());
        assert_eq!(view.serial, serial);
        assert!(view.monstats_id.eq_ignore_ascii_case("tyrael1"));
        assert_eq!(view.mode, "NU");
        let mut list = layout(&mut overlay);
        let previous = PreviewStatus::from_page(&overlay);
        if reply == failed {
            // Leave this notice up during the next dropdown interaction.
            let submitted = previous.refresh(&mut overlay, &mut list).unwrap().unwrap();
            assert_eq!(submitted.split_whitespace().collect::<Vec<_>>().join(" "), failed);
            continue;
        }
        let count = list.quads.len();
        overlay.bestiary.view_drawn = true;
        overlay.bestiary.view_error = None;
        assert_eq!(previous.refresh(&mut overlay, &mut list), Ok(None));
        assert!(list.quads.len() < count);
        same_list(&list, &layout(&mut overlay));
    }
}
