use super::*;
use crate::presentation::{Snapshot, SkillsView, model, skill_hover_damage::SkillHoverInputs, tables::Tables};
use d2r_ui::assets::GameReader;
use d2r_ui::draw::Tex;
use d2r_ui::overlay::Overlay;
use d2r_ui::skill_tree_panel::{SkillTreeLayout, SkillTreePanel, tab_of_page};
use d2r_ui::ui::Input;
use d2_gs::skill_packets::{LocalSkills, SkillEntry, SkillPacket};
use std::sync::Arc;

fn ice_bolt_snapshot(cold_percent: Option<i32>) -> Snapshot {
    let mut skills = LocalSkills::new();
    skills.set_player(7, 1);
    skills.on_packet(&SkillPacket::List {
        unit_id: 7,
        entries: vec![SkillEntry { skill: 39, hard: 1 }, SkillEntry { skill: 44, hard: 3 }],
    });
    skills.on_packet(&SkillPacket::Update { unit_type: 0, unit_id: 7, skill: 39, hard: 1, bonus: 1, remove: false });
    let mut snapshot = Snapshot::default();
    snapshot.hud.class = Some(1);
    snapshot.skills = Some(Arc::new(SkillsView {
        skill_hover_inputs: SkillHoverInputs::confirmed(&skills, || [None, None, cold_percent]),
        ..Default::default()
    }));
    snapshot
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.03, "{a} vs {b}");
}

#[test]
fn tree_tooltip_range_uses_only_supported_localized_templates() {
    assert_eq!(range_text("Cold Damage: %d-%d", [5, 9]).as_deref(), Some("Cold Damage: 5-9"));
    assert_eq!(range_text("Cold Damage: %d-%d", [0, 0]).as_deref(), Some("Cold Damage: 0-0"));
    assert_eq!(range_text("Cold Damage: %d-%d", [9, 5]), None);
    for invalid in ["%d", "%d/%s/%d", "%d-%d/%d", "%s", "%0.1f-%0.1f"] {
        assert_eq!(range_text(invalid, [5, 9]), None);
    }
}

#[test]
fn installed_connected_tree_tooltip_uses_same_frame_hover_and_confirmed_damage() {
    let reader = GameReader::new().expect("the installed game files");
    let tables = Tables::load(&reader);
    let mut overlay = Overlay::new(Box::new(reader), None).unwrap();
    let snapshot = ice_bolt_snapshot(Some(0));
    let unknown = ice_bolt_snapshot(None);
    let state = model::skill_tree_state(&snapshot, &tables).unwrap();
    let damage = model::skill_hover_damage(&snapshot, &tables, 39, None);
    assert_eq!(damage, Some(SkillHoverDamageRow { order: 2, key: "StrSkill6", bounds: [5, 9] }));
    assert!(model::skill_hover_damage(&unknown, &tables, 39, None).is_none());
    assert!(model::skill_hover_damage(&snapshot, &tables, 39, Some(77)).is_none());
    assert_eq!(
        tables.skill_tooltips.lines(39, damage).unwrap(),
        ["Ice Bolt", "creates a magical bolt of ice\nthat damages and slows your enemies", "Cold Damage: 5-9"],
    );
    assert_eq!(tables.skill_tooltips.lines(39, None).unwrap().len(), 2);
    assert!(tables.skill_tooltips.lines(37, None).unwrap()[0] == "Warmth");

    let table = tables.skill_tree().unwrap();
    let node = table.page(state.class_code, 3).find(|node| node.skill_id == 39).unwrap();
    let mut tree = SkillTreePanel::default();
    tree.tab = tab_of_page(node.page).unwrap();
    for large in [false, true] {
        overlay.assets.set_large_font(large);
        assert_eq!(overlay.assets.large_font(), large);
        let layout = SkillTreeLayout::load(&overlay.assets).unwrap();
        let [x, y] = layout.node_at(node).unwrap();
        let art = overlay.assets.sheet(&layout.button_files[state.class_index]).unwrap();
        for [w, h] in [[1920, 1080], [1440, 810]] {
            let output_scale = h as f32 / 2160.;
            let local_scale = output_scale * if large { 1.16 } else { 1. };
            let left = w as f32 - output_scale * if large { 1346. } else { 1394. };
            let top = h as f32 * 0.397 - output_scale * if large { 856. } else { 651. };
            let icon = Rect::new(left + x * local_scale, top + y * local_scale,
                art.frame_w as f32 * local_scale, art.h as f32 * local_scale);
            // Opening the tree from the keyboard does not move the pointer or pick a default node.
            tree.toggle();
            let mut sample = |tree: &mut SkillTreePanel, pos, covered, snapshot: &Snapshot| {
                let mut hover = None;
                let out = overlay.custom(&Input { cursor: pos, ..Input::default() }, w, h, |ui| {
                    let (event, target) = ui.with_pointer_blocked(covered, |ui| tree.draw_with_hover(ui, &layout, table, &state));
                    assert!(event.is_none());
                    hover = target;
                    if let Some(target) = target {
                        let damage = model::skill_hover_damage(snapshot, &tables, target.skill_id, None);
                        let rect = tables.skill_tooltips.draw(ui, target, damage).unwrap();
                        assert!(rect.x >= 0. && rect.y >= 0. && rect.right() <= ui.w && rect.bottom() <= ui.h);
                        let row_count = if damage.is_some() { 4. } else { 3. };
                        let font = if large { 40. } else { 36. };
                        let face = d2r_ui::item_tooltip::Look::from_assets(ui.assets).font.face;
                        close(rect.h, 24. * output_scale + ui.fonts.line_height(face, d2r_ui::text::em_px(font, output_scale)) * row_count);
                    }
                });
                (hover, out)
            };
            assert!(sample(&mut tree, [w as f32 * 0.5, 0.], false, &snapshot).0.is_none());
            let (target, out) = sample(&mut tree, icon.center(), false, &snapshot);
            let target = target.unwrap();
            assert_eq!(target.skill_id, 39);
            for (actual, expected) in target.icon.arr().into_iter().zip(icon.arr()) {
                close(actual, expected);
            }
            let paper = out.list.quads.iter().find(|q| matches!(q.tex, Tex::White)).unwrap();
            assert_eq!(paper.tint[3], if large { 0.95 } else { 0.75 });
            assert!(out.list.quads.iter().any(|q| matches!(&q.tex, Tex::Sheet(s) if Arc::ptr_eq(s, &art))
                && q.dst.into_iter().zip(icon.arr()).all(|(a, b)| (a - b).abs() < 0.03)));
            assert_eq!(sample(&mut tree, icon.center(), false, &unknown).0.unwrap().skill_id, 39);
            assert!(sample(&mut tree, icon.center(), true, &snapshot).0.is_none());
            assert!(sample(&mut tree, [icon.right() + 0.05, icon.center()[1]], false, &snapshot).0.is_none());
            assert!(sample(&mut tree, [-1., -1.], false, &snapshot).0.is_none());
            let active_tab = tree.tab;
            tree.tab = (active_tab + 1) % 3;
            assert_ne!(sample(&mut tree, icon.center(), false, &snapshot).0.map(|target| target.skill_id), Some(39));
            tree.tab = active_tab;
            tree.toggle();
            assert!(tree.hovered().is_none());
            assert!(sample(&mut tree, icon.center(), false, &snapshot).0.is_none());
        }

        overlay.custom(&Input::default(), 260, 810, |ui| {
            let target = SkillHover { skill_id: 39, icon: Rect::new(240., 100., 20., 20.) };
            let rect = tables.skill_tooltips.draw(ui, target, damage).unwrap();
            assert!(rect.right() <= ui.w && rect.bottom() <= ui.h);
            let face = d2r_ui::item_tooltip::Look::from_assets(ui.assets).font.face;
            assert!(rect.h > 24. * ui.scale + ui.fonts.line_height(face, d2r_ui::text::em_px(if large { 40. } else { 36. }, ui.scale)) * 4.);
        });
    }
}
