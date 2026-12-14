use super::{character_catchers, configured_overlay, occlusion::Occlusion, with_character_pointer};
use d2r_ui::advanced_stats_panel::{AdvancedStatsAction, AdvancedStatsLayout, AdvancedStatsPanel, StatDescriptions};
use d2r_ui::assets::GameReader;
use d2r_ui::character_panel::{CharacterPanel, CharacterPanelLayout, CharacterSheet, PanelAction};
use d2r_ui::draw::{Rect, Tex};
use d2r_ui::options::store::{self, MemBackend, Store};
use d2r_ui::overlay::Overlay;
use d2r_ui::text::em_px;
use d2r_ui::ui::{Input, Ui};
use std::sync::{Arc, RwLock};

fn overlay(large: bool) -> Overlay {
    d2r_assets::gamefiles::require();
    let reader = GameReader::new().unwrap_or_else(|e| panic!("the installed game files: {e}"));
    let mut backend = MemBackend::default();
    backend.docs.insert(store::DOC.into(), serde_json::json!({
        "format": store::FORMAT, "version": store::CURRENT,
        "options": {"gameplay.large_font": large},
    }).to_string());
    let settings = Arc::new(RwLock::new(Store::load(Box::new(backend), |_| None)));
    configured_overlay(Box::new(reader), settings).unwrap()
}

fn press(cursor: [f32; 2]) -> Input {
    Input { cursor, pressed: true, down: true, ..Input::default() }
}

fn release(cursor: [f32; 2]) -> Input {
    Input { cursor, released: true, ..Input::default() }
}

fn frame<T>(overlay: &mut Overlay, [w, h]: [u32; 2], input: Input, f: impl FnOnce(&mut Ui<'_>) -> T) -> T {
    let mut result = None;
    overlay.custom(&input, w, h, |ui| result = Some(f(ui)));
    result.unwrap()
}

fn layout_rect(origin: [f32; 2], local: d2r_ui::jsonc::LRect, scale: f32) -> Rect {
    Rect::new(origin[0] + local.x * scale, origin[1] + local.y * scale, local.w * scale, local.h * scale)
}

fn character_button(overlay: &Overlay, layout: &CharacterPanelLayout, name: &str, extent: [u32; 2]) -> Rect {
    let w = layout.widget(name).unwrap();
    let art = overlay.assets.sheet(w.fields["filename"].as_str().unwrap()).unwrap();
    let [ox, oy] = character_origin(overlay.assets.large_font(), extent);
    let scale = output_scale(extent) * layout.panel_scale;
    Rect::new(ox + w.rect.x * scale, oy + w.rect.y * scale, art.frame_w as f32 * scale, art.h as f32 * scale)
}

fn advanced_button(overlay: &Overlay, layout: &AdvancedStatsLayout, extent: [u32; 2]) -> Rect {
    let button = layout.close.as_ref().unwrap();
    let art = overlay.assets.sheet(&button.file).unwrap();
    let [ox, oy] = advanced_origin(extent);
    let scale = output_scale(extent);
    Rect::new(ox + button.at[0] * scale, oy + button.at[1] * scale, art.frame_w as f32 * scale, art.h as f32 * scale)
}

fn output_scale([_, h]: [u32; 2]) -> f32 {
    h as f32 / 2160.
}

fn character_origin(large: bool, extent: [u32; 2]) -> [f32; 2] {
    let scale = output_scale(extent);
    let [x, y] = if large { [0., -856.] } else { [236., -651.] };
    [x * scale, extent[1] as f32 * 0.397 + y * scale]
}

fn advanced_origin(extent: [u32; 2]) -> [f32; 2] {
    let scale = output_scale(extent);
    [1398. * scale, extent[1] as f32 * 0.397 - 651. * scale]
}

fn assert_tip(ui: &mut Ui<'_>, key: &str, target: Rect, large: bool) {
    let q = ui.top.quads.iter().find(|q| matches!(q.tex, Tex::White)).unwrap_or_else(|| panic!("missing {key} at {target:?}"));
    let text = ui.assets.text(key);
    assert!(!text.is_empty() && text != key && !text.starts_with('@'));
    let style = d2r_ui::options::tip_style(ui, &serde_json::Value::Null);
    let max_width = text.lines().map(|line| ui.text_width(line, &style.font)).fold(0., f32::max);
    let height = ui.fonts.line_height(style.font.face, em_px(style.font.size, ui.scale)) * text.lines().count() as f32 + ui.scale * (style.padding[1] + style.padding[3]);
    let width = max_width + ui.scale * (style.padding[0] + style.padding[2]);
    let x = (target.center()[0] - width / 2.).clamp(0., (ui.w - width).max(0.));
    let y = (target.y - height).clamp(0., (ui.h - height).max(0.));
    assert_eq!(style.font.size, if large { 40. } else { 36. });
    assert_eq!(q.tint[3], if large { 0.95 } else { 0.75 });
    for (actual, expected) in q.dst.into_iter().zip([x, y, width, height]) {
        assert!((actual - expected).abs() < 0.03, "{key} {:?} expected {:?}", q.dst, [x, y, width, height]);
    }
}

#[test]
fn installed_character_advanced_pointer_drops_closed_and_resized_gestures() {
    let mut overlay = overlay(false);
    let character_layout = CharacterPanelLayout::load(&overlay.assets).unwrap();
    let advanced_layout = AdvancedStatsLayout::load(&overlay.assets).unwrap();
    let sheet = CharacterSheet::default();
    let descs = StatDescriptions::default();
    let mut character = CharacterPanel::default();
    let mut advanced = AdvancedStatsPanel::default();
    let hd = [1920, 1080];
    let small = [1440, 810];
    let p = character_button(&overlay, &character_layout, "CloseButton", hd).center();
    character.set_open(true);
    frame(&mut overlay, hd, press(p), |ui| {
        assert_eq!(character.draw(ui, &character_layout, &sheet), None);
        assert!(ui.st.active.is_some() && ui.st.tip.is_some());
    });
    character.set_open(false);
    let retained = frame(&mut overlay, hd, Input { cursor: p, down: true, ..Input::default() }, |ui| {
        assert_eq!(character.draw(ui, &character_layout, &sheet), None);
        (ui.st.active.is_some(), ui.st.tip.is_some())
    });
    character.set_open(true);
    let parent_release = frame(&mut overlay, hd, release(p), |ui| character.draw(ui, &character_layout, &sheet));
    advanced.set_open(true);
    let before = advanced_button(&overlay, &advanced_layout, hd).center();
    let after = advanced_button(&overlay, &advanced_layout, small).center();
    frame(&mut overlay, hd, press(before), |ui| {
        assert_eq!(advanced.draw(ui, &advanced_layout, &descs, &[]), None);
    });
    let resized_release = frame(&mut overlay, small, release(after), |ui| advanced.draw(ui, &advanced_layout, &descs, &[]));
    eprintln!("closed pointer {retained:?}, parent release {parent_release:?}, resized child release {resized_release:?}");
    assert_eq!((retained, parent_release, resized_release), ((false, false), None::<PanelAction>, None::<AdvancedStatsAction>));

    frame(&mut overlay, small, press(after), |ui| {
        assert_eq!(advanced.draw(ui, &advanced_layout, &descs, &[]), None);
    });
    overlay.assets.set_large_font(true);
    let refreshed = AdvancedStatsLayout::load(&overlay.assets).unwrap();
    let new_button = advanced_button(&overlay, &refreshed, small);
    assert_eq!(new_button.center(), after);
    frame(&mut overlay, small, release(after), |ui| {
        assert_eq!(advanced.draw(ui, &refreshed, &descs, &[]), None, "a new profile invalidates a held button with an unchanged rect");
        assert_tip(ui, "@strClose", new_button, true);
    });
    frame(&mut overlay, small, press(after), |ui| {
        assert_eq!(advanced.draw(ui, &refreshed, &descs, &[]), None);
    });
    frame(&mut overlay, small, release(after), |ui| {
        assert_eq!(advanced.draw(ui, &refreshed, &descs, &[]), Some(AdvancedStatsAction::Close));
    });
}

#[test]
fn installed_character_advanced_declared_help_follows_both_profiles() {
    for large in [false, true] {
        let mut overlay = overlay(large);
        let character_layout = CharacterPanelLayout::load(&overlay.assets).unwrap();
        let advanced_layout = AdvancedStatsLayout::load(&overlay.assets).unwrap();
        let mut character = CharacterPanel::default();
        let mut advanced = AdvancedStatsPanel::default();
        let sheet = CharacterSheet { stat_points: Some(1), ..CharacterSheet::default() };
        let descs = StatDescriptions::default();
        character.set_open(true);
        advanced.set_open(true);
        for extent in [[1920, 1080], [1440, 810]] {
            let origin = character_origin(large, extent);
            let scale = output_scale(extent) * if large { 1.16 } else { 1. };
            let help: Vec<_> = character_layout.widgets.iter().filter_map(|w| {
                let key = w.fields["tooltipString"].as_str()?;
                let target = if w.kind == "FocusableWidget" {
                    layout_rect(origin, w.rect, scale)
                } else {
                    character_button(&overlay, &character_layout, &w.path, extent)
                };
                Some((key, target))
            }).collect();
            assert_eq!(help.len(), 23);
            assert_eq!(overlay.assets.text("@CharacterStatsTooltipStrength"),
                "Increases attack damage and allows\nyou to equip more weapons and armor.");
            for (key, target) in help {
                frame(&mut overlay, extent, Input { cursor: target.center(), ..Input::default() }, |ui| {
                    assert_eq!(character.draw(ui, &character_layout, &sheet), None);
                    assert_tip(ui, key, target, large);
                });
            }
            let close = advanced_button(&overlay, &advanced_layout, extent);
            frame(&mut overlay, extent, Input { cursor: close.center(), ..Input::default() }, |ui| {
                assert_eq!(advanced.draw(ui, &advanced_layout, &descs, &[]), None);
                assert_tip(ui, "@strClose", close, large);
            });
            frame(&mut overlay, extent, Input { cursor: [close.right(), close.center()[1]], ..Input::default() }, |ui| {
                assert_eq!(advanced.draw(ui, &advanced_layout, &descs, &[]), None);
                assert!(ui.top.quads.is_empty(), "the child close hit is half-open");
            });
        }
    }
}


#[test]
fn installed_character_advanced_routes_covered_input_to_inventory() {
    use crate::presentation::model::InventoryParts;
    use d2r_ui::inventory::{InventoryLayout, InventoryPanel, PanelFrame, Variant, panel_rect};
    use d2r_ui::ui::id;

    // Give the installed view enough rows to scroll, independent of character equipment.
    let descs = StatDescriptions::parse(
        "Stat\tdescfunc\tdescpriority\tdescstrpos\tdescstrneg\nsample\t19\t1\tvalue\tvalue",
        &[("value".to_owned(), "%d".to_owned())].into(),
    ).unwrap();
    let parts = InventoryParts::new(None);
    let inv = parts.inventory();
    let published = PanelFrame { inventory: &inv, gold: None, weapon_set: None };
    for large in [false, true] {
        let mut overlay = overlay(large);
        let layout = AdvancedStatsLayout::load(&overlay.assets).unwrap();
        let bag = InventoryLayout::load(&overlay.assets, Variant::Expansion).unwrap();
        let rows = vec![(0, 1); (layout.list.h / layout.row_pitch()).ceil() as usize + 1];
        for extent in [[1600, 1080], [1680, 945]] {
            let close = advanced_button(&overlay, &layout, extent).center();
            let (view, inventory) = frame(&mut overlay, extent, Input::default(), |ui| {
                (layout_rect(AdvancedStatsPanel::origin(ui, &layout), layout.list, ui.scale), panel_rect(ui, &bag))
            });
            let joint = view.intersect(&inventory);
            let covered = joint.w > 0.;
            assert_eq!(covered, extent[0] == 1600);
            assert_eq!(inventory.contains(close), covered);
            let mut advanced = AdvancedStatsPanel::default();
            advanced.set_open(true);
            let mut panel = InventoryPanel::default();
            let mut draw = |open: bool, input: Input| {
                panel.set_open(open);
                frame(&mut overlay, extent, input, |ui| {
                    let catcher = panel.is_open().then_some(inventory);
                    let event = super::with_advanced_pointer(ui, catcher, &mut advanced, |ui, child| {
                        child.draw(ui, &layout, &descs, &rows)
                    });
                    let tip = !ui.top.quads.is_empty();
                    let offset = ui.st.scroll[&id(&["advanced_stats/scroll"])];
                    assert!(!ui.pointer_blocked());
                    let bag_press = open && ui.input.pressed && inventory.contains(ui.input.cursor);
                    if bag_press {
                        assert!(ui.st.active.is_none());
                    }
                    let _ = panel.draw(ui, &bag, &published);
                    if bag_press {
                        assert!(ui.st.active.is_some(), "inventory must still take the press");
                    }
                    (event, tip, offset)
                })
            };
            let wheel = |cursor, wheel| Input { cursor, wheel, ..Input::default() };
            let point = if covered { joint.center() } else { view.center() };
            draw(false, wheel(point, 1));
            let offset = draw(true, wheel(point, -1)).2;
            assert_eq!(offset > 0., !covered);
            if covered {
                let edge = [inventory.x.next_down(), point[1]];
                assert!(view.contains(edge));
                assert!(draw(true, wheel(edge, -1)).2 > 0.);
            }
            assert!(draw(false, press(close)).1);
            let (event, tip, _) = draw(true, release(close));
            assert_eq!(tip, !covered);
            assert_eq!(event, (!covered).then_some(AdvancedStatsAction::Close));
            if covered {
                draw(false, press(close));
                draw(true, Input { cursor: close, down: true, ..Input::default() });
                assert_eq!(draw(false, release(close)).0, None, "coverage must retire the old press");
                assert!(!draw(true, press(close)).1);
                assert_eq!(draw(false, release(close)).0, None);
                assert!(draw(false, press(close)).1);
                assert_eq!(draw(false, release(close)).0, Some(AdvancedStatsAction::Close));
            }
        }
    }
}

#[test]
fn installed_character_advanced_client_masks_modal_and_stale_child_coverage() {
    for large in [false, true] {
        let mut overlay = overlay(large);
        let layout = CharacterPanelLayout::load(&overlay.assets).unwrap();
        let advanced_layout = AdvancedStatsLayout::load(&overlay.assets).unwrap();
        let mut character = CharacterPanel::default();
        let mut advanced = AdvancedStatsPanel::default();
        let sheet = CharacterSheet::default();
        let descs = StatDescriptions::default();
        for extent in [[1920, 1080], [1440, 810]] {
            character.set_open(true);
            advanced.set_open(true);
            let [char_area, child_area] = frame(&mut overlay, extent, Input::default(), |ui| {
                let areas = character_catchers(ui, &character, Some(&layout), &advanced, Some(&advanced_layout));
                assert_eq!(character_catchers(ui, &character, Some(&layout), &advanced, None), [areas[0], None]);
                areas.map(Option::unwrap)
            });
            let size = extent.map(|value| value as f32);
            let world = Occlusion { covered: vec![char_area, child_area], ..Default::default() };
            assert_eq!(world.world_cursor([child_area.right().next_down(), child_area.center()[1]], size), None);
            let world_pixel = [child_area.right(), child_area.center()[1]];
            assert_eq!(world.world_cursor(world_pixel, size), Some(world_pixel));
            let y = char_area.center()[1];
            let x = char_area.right();
            assert_eq!(world.world_cursor([x.next_down(), y], size), None);
            if large {
                assert_eq!(world.world_cursor([x, y], size), Some([x, y]));
            } else {
                assert_eq!(x, child_area.x);
                assert_eq!(world.world_cursor([x, y], size), None);
            }
            let toggle = character_button(&overlay, &layout, "AdvancedStats", extent);
            let close = advanced_button(&overlay, &advanced_layout, extent);
            for (point, is_parent) in [(toggle.center(), true), (close.center(), false)] {
                frame(&mut overlay, extent, press(point), |ui| {
                    let action = if is_parent {
                        character.draw(ui, &layout, &sheet).map(|_| ())
                    } else {
                        advanced.draw(ui, &advanced_layout, &descs, &[]).map(|_| ())
                    };
                    assert!(action.is_none());
                });
                for input in [Input { cursor: point, down: true, ..Input::default() }, release(point)] {
                    frame(&mut overlay, extent, input, |ui| {
                        with_character_pointer(ui, true, &mut character, &mut advanced, |ui, character, advanced| {
                            assert_eq!(character.draw(ui, &layout, &sheet), None);
                            assert_eq!(advanced.draw(ui, &advanced_layout, &descs, &[]), None);
                            assert!(ui.top.quads.is_empty() && ui.st.active.is_none());
                            assert!(!ui.list.quads.is_empty(), "visible panel paint survives the modal");
                        });
                    });
                }
                frame(&mut overlay, extent, release(point), |ui| {
                    assert_eq!(character.draw(ui, &layout, &sheet), None);
                    assert_eq!(advanced.draw(ui, &advanced_layout, &descs, &[]), None);
                    assert_tip(ui, if is_parent { "@AdvancedStats" } else { "@strClose" },
                        if is_parent { toggle } else { close }, large);
                });
            }
            character.set_open(false);
            frame(&mut overlay, extent, Input::default(), |ui| {
                assert!(advanced.is_open(), "coverage is sampled before the child's follow draw");
                let covered = character_catchers(ui, &character, Some(&layout), &advanced, Some(&advanced_layout)).into_iter().flatten().collect();
                let world = Occlusion { covered, ..Default::default() };
                assert_eq!(world.world_cursor(child_area.center(), size), Some(child_area.center()));
            });
        }
    }
}

include!("populated_drawer.rs");
