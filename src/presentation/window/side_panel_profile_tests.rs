use super::configured_overlay;
use d2r_ui::assets::GameReader;
use d2r_ui::character_panel::{CharacterPanel, CharacterPanelLayout, CharacterSheet, PanelAction};
use d2r_ui::draw::{Rect, Tex};
use d2r_ui::hireling_panel::{HirelingEvent, HirelingLayout, HirelingPanel, HirelingSheet};
use d2r_ui::options::store::{self, MemBackend, Store};
use d2r_ui::overlay::Overlay;
use d2r_ui::panel_slots::borders::PanelBorders;
use d2r_ui::party_panel::{PartyEvent, PartyFrame, PartyLayout, PartyPanel};
use d2r_ui::quest_log_panel::{QuestLogAction, QuestLogLayout, QuestLogPanel, QuestLogView, QuestNames, Variant};
use d2r_ui::skill_tree_panel::{SkillTreeEvent, SkillTreeLayout, SkillTreePanel, SkillTreeState, SkillTreeTable};
use d2r_ui::text::em_px;
use d2r_ui::ui::{Input, Ui};
use std::fmt::Debug;
use std::sync::{Arc, RwLock};

struct ProfileCase {
    extent: [u32; 2],
    large: bool,
}

impl ProfileCase {
    fn holders(&self, overlay: &mut Overlay, borders: &PanelBorders) {
        let [width, height] = self.extent;
        let s = height as f32 / 2160.;
        let w = width as f32;
        let h = height as f32;
        let left = if self.large {
            Rect::new(0., 1744. * s, 1162. * 1.16 * s, h - 1744. * s)
        } else {
            Rect::new(0., 0., 954. * s, h)
        };
        let right = if self.large {
            Rect::new(w - 1348. * s, left.y, left.w, left.h)
        } else {
            Rect::new(w - 732. * s, 0., 732. * s, h)
        };
        let input = Input::default();
        for open in [[false, false], [true, false], [false, true], [true, true]] {
            let frame = overlay.custom(&input, width, height, |ui| {
                let actual = borders.draw(ui, open);
                for (i, rect) in [left, right].into_iter().enumerate() {
                    if open[i] {
                        let hit = actual[i].expect("installed holder catcher");
                        for (a, b) in hit.arr().into_iter().zip(rect.arr()) {
                            assert!((a - b).abs() < 0.015, "holder {hit:?} vs {rect:?}");
                        }
                        assert!(!hit.contains([w * 0.5, h * 0.5]));
                    } else {
                        assert!(actual[i].is_none());
                    }
                }
            });
            let expected_count = open.into_iter().filter(|open| *open).count();
            assert_eq!(frame.list.quads.len(), expected_count);
            if self.large {
                for quad in &frame.list.quads {
                    let Tex::Sheet(art) = &quad.tex else { panic!("expected holder art"); };
                    assert!(art.name.ends_with("/sidepanel_lv.sprite"), "{}", art.name);
                    assert!((quad.dst[1] - 1744. * s).abs() < 0.015);
                    assert!((quad.dst[2] - art.frame_w as f32 * 1.16 * s).abs() < 0.015);
                }
            }
        }
    }

    fn close<E: Debug + PartialEq>(
        &self,
        overlay: &mut Overlay,
        right: bool,
        at: [f32; 2],
        sprite: &str,
        bounds: impl Fn(&Ui<'_>) -> Rect,
        mut draw: impl FnMut(&mut Ui<'_>) -> Option<E>,
        event: E,
    ) {
        let [width, height] = self.extent;
        let output_scale = height as f32 / 2160.;
        let scale = if self.large { 1.16 } else { 1. } * output_scale;
        let x = match (right, self.large) {
            (false, false) => 236. * output_scale,
            (false, true) => 0.,
            (true, false) => width as f32 - 1394. * output_scale,
            (true, true) => width as f32 - 1346. * output_scale,
        };
        let y = 0.397 * height as f32 - if self.large { 856. } else { 651. } * output_scale;
        let art = overlay.assets.sheet(sprite).unwrap();
        let w = art.frame_w as f32;
        let h = art.h as f32;
        let button = Rect::new(x + at[0] * scale, y + at[1] * scale, w * scale, h * scale);
        let expected = Rect::new(x, y, 1162. * scale, 1507. * scale);
        let tip_face = d2r_ui::item_tooltip::Look::from_assets(&overlay.assets).font.face;
        let tip_line = overlay.fonts.line_height(tip_face, em_px(if self.large { 40. } else { 36. }, output_scale));
        let mut frame = |input: Input| {
            let mut tip = None;
            let mut actual = None;
            let out = overlay.custom(&input, width, height, |ui| {
                let area = bounds(ui);
                for (a, b) in area.arr().into_iter().zip(expected.arr()) {
                    assert!((a - b).abs() < 0.015, "{sprite} bounds {area:?} vs {expected:?}");
                }
                assert!(area.contains([area.right() - 0.05, area.bottom() - 0.05]));
                assert!(!area.contains([area.right(), area.bottom() - 0.05]));
                actual = draw(ui);
                assert_eq!(ui.scale, output_scale, "panel scale must not leak to the next draw");
                tip = ui.top.quads.iter().find_map(|q| matches!(q.tex, Tex::White).then_some((q.dst[3], q.tint[3])));
            });
            (actual, tip, out)
        };

        let cursor = button.center();
        let (action, tip, painted) = frame(Input { cursor, ..Default::default() });
        assert_eq!(action, None);
        let (height, alpha) = tip.expect("the installed Close help is under the scaled button");
        let opacity = if self.large { 0.95 } else { 0.75 };
        assert_eq!(alpha, opacity);
        assert!((height - (tip_line + 24. * output_scale)).abs() < 0.015);
        assert!(painted.list.quads.iter().any(|quad| {
            matches!(&quad.tex, Tex::Sheet(s) if Arc::ptr_eq(s, &art))
                && quad.dst.into_iter().zip(button.arr()).all(|(a, b)| (a - b).abs() < 0.015)
        }), "{sprite} and its input have the same scaled rectangle");

        let outside = [button.right() + 0.05, cursor[1]];
        assert!(frame(Input { cursor: outside, ..Default::default() }).1.is_none());
        assert!(frame(Input { cursor, down: true, pressed: true, ..Default::default() }).0.is_none());
        assert_eq!(frame(Input { cursor, released: true, ..Default::default() }).0, Some(event));
        assert!(frame(Input { cursor, ..Default::default() }).2.list.quads.is_empty(), "the panel stays closed");
    }
}

#[test]
fn installed_side_panels_match_profile_draw_and_pointer_extents() {
    let reader = GameReader::new().expect("the installed game files");
    let mut reader = Some(reader);
    for large in [false, true] {
        let reader = reader.take().map_or_else(GameReader::new, Ok).unwrap();
        let mut backend = MemBackend::default();
        backend.docs.insert(store::DOC.into(), serde_json::json!({
            "format": store::FORMAT,
            "version": store::CURRENT,
            "options": {"gameplay.large_font": large},
        }).to_string());
        let settings = Arc::new(RwLock::new(Store::load(Box::new(backend), |_| None)));
        let mut overlay = configured_overlay(Box::new(reader), settings).unwrap();
        assert_eq!(overlay.assets.large_font(), large);
        assert_eq!(overlay.assets.text("@strClose"), "Close");
        let character = CharacterPanelLayout::load(&overlay.assets).unwrap();
        let hireling = HirelingLayout::load(&overlay.assets).unwrap();
        let party = PartyLayout::load(&overlay.assets).unwrap();
        let tree = SkillTreeLayout::load(&overlay.assets).unwrap();
        let borders = PanelBorders::load(&overlay.assets).unwrap();
        let quests = [Variant::Original, Variant::Expansion].map(|variant| QuestLogLayout::load(&overlay.assets, variant).unwrap());

        for extent in [[1920, 1080], [1440, 810]] {
            let case = ProfileCase { extent, large };
            case.holders(&mut overlay, &borders);
            let w = character.widget("CloseButton").unwrap();
            let mut panel = CharacterPanel::default();
            panel.set_open(true);
            case.close(&mut overlay, false, [w.rect.x, w.rect.y], w.fields["filename"].as_str().unwrap(),
                |u| CharacterPanel::bounds(u, &character),
                |u| panel.draw(u, &character, &CharacterSheet::default()), PanelAction::Close);

            let w = hireling.widget("CloseButton").unwrap();
            let mut panel = HirelingPanel::default();
            panel.set_open(true);
            case.close(&mut overlay, false, [w.rect.x, w.rect.y], w.fields["filename"].as_str().unwrap(),
                |u| HirelingPanel::bounds(u, &hireling),
                |u| panel.draw(u, &hireling, &HirelingSheet::default()), HirelingEvent::Close);

            let w = party.widgets.iter().find(|w| w.fields["tooltipString"] == "@strClose").unwrap();
            let mut panel = PartyPanel::default();
            panel.set_open(true);
            case.close(&mut overlay, false, [w.rect.x, w.rect.y], w.fields["filename"].as_str().unwrap(),
                |u| PartyPanel::bounds(u, &party),
                |u| panel.draw(u, &party, &PartyFrame::default()), PartyEvent::Close);

            for quest in &quests {
                let w = quest.cancel.as_ref().unwrap();
                let mut panel = QuestLogPanel::default();
                panel.set_open(true);
                case.close(&mut overlay, false, w.at, &w.file, |u| QuestLogPanel::bounds(u, quest),
                    |u| panel.draw(u, quest, &QuestNames::default(), &QuestLogView::default()), QuestLogAction::Close);
            }

            let w = tree.cancel.as_ref().unwrap();
            let mut panel = SkillTreePanel::default();
            panel.open = true;
            let state = SkillTreeState { class_code: "ama", class_index: 0, ranks: &[], effective: &[], remaining: None, requests: false, level: None, ranks_complete: false };
            case.close(&mut overlay, true, w.at, &w.file, |u| SkillTreePanel::bounds(u, &tree),
                |u| panel.draw(u, &tree, &SkillTreeTable::default(), &state), SkillTreeEvent::Close);
        }
    }
}
