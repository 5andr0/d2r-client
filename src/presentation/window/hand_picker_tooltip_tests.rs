use super::*;
use crate::presentation::{Actions, SelectableSkill, SkillsView, skill_hover_damage::{HoverElement, SkillHoverInputs}};
use crate::wire::commands::WireCommand;
use crate::world::ClientWorld;
use d2r_ui::draw::{Rect, Tex};
use d2r_ui::item_tooltip::{self, Line, Look, Tint};
use d2_gs::d2gs::{Position, WorldEvent};
use d2_gs::skill_packets::{SkillEntry, SkillPacket};
use std::sync::RwLock;

const ICE_BOLT: u16 = 39;
const CHARGED: [u32; 2] = [41, 83];
const HERO: u32 = 7;

fn assignment(id: u32, class: u8, name: &[u8]) -> WorldEvent {
    WorldEvent::PlayerAssigned {
        id, class, name: name.to_vec(), position: Position { x: 180, y: 200 },
    }
}

fn assign_sorceress(world: &mut ClientWorld, left_owner: u32) {
    world.apply(&assignment(HERO, 1, b"Sage"));
    world.skills.on_packet(&SkillPacket::List {
        unit_id: HERO, entries: vec![SkillEntry { skill: ICE_BOLT, hard: 1 }, SkillEntry { skill: 44, hard: 3 }],
    });
    world.skills.on_packet(&SkillPacket::Update {
        unit_type: 0, unit_id: HERO, skill: ICE_BOLT, hard: 1, bonus: 1, remove: false,
    });
    for (hand, skill, source) in [(1, ICE_BOLT, left_owner), (0, 0, u32::MAX)] {
        world.apply(&WorldEvent::SkillSelected { unit_type: 0, id: HERO, hand, skill, source });
    }
}

fn snapshot(world: &ClientWorld, charged: &[u32], knows_damage: bool) -> Snapshot {
    let selectable = std::iter::once(SelectableSkill { id: ICE_BOLT, quantity: None, source: None, charge_rank: None })
        .chain(charged.iter().map(|&guid| SelectableSkill {
            id: ICE_BOLT, quantity: Some(4), source: Some(guid), charge_rank: Some(2),
        })).collect();
    let hud = world.hud.clone();
    Snapshot {
        hud, weapon_set: Some(WeaponSet::One),
        skills: Some(Arc::new(SkillsView {
            selectable,
            desc_inputs: crate::presentation::skill_desc::SkillDescInputs::confirmed(
                &world.skills, [None, None, knows_damage.then_some(0), None], None),
            skill_hover_inputs: SkillHoverInputs::confirmed(&world.skills, || {
                HoverElement::ALL.map(|element| (knows_damage && element == HoverElement::Cold).then_some(0))
            }),
            ..Default::default()
        })),
        ..Default::default()
    }
}

#[derive(Clone, Copy, Debug)]
struct Case {
    side: Side,
    size: [u32; 2],
    large: bool,
}

struct Frames {
    actions: Actions,
    initial: Option<Action>,
    visible: Vec<String>,
}

impl Frames {
    fn draw(&mut self, app: &mut App, case: Case, step: &str, cursor: [f32; 2], focused: bool, expected: Option<Action>) -> d2r_ui::overlay::FrameOut {
        let ui = app.ui.as_mut().unwrap();
        ui.cursor_moved(cursor.map(f64::from));
        let out = App::draw_overlay(ui, &app.config, &app.actions, case.size, case.size, None,
            #[cfg(feature = "world")] None,
            #[cfg(feature = "world")] |_, _, _| None,
            true, focused, false, None, |_| None, |_, _| None, |_| None, |_| None, |_, _| None, || {});
        let actual: Vec<_> = std::iter::from_fn(|| self.actions.try_recv()).collect();
        let expected: Vec<_> = self.initial.take().into_iter().chain(expected).collect();
        assert_eq!(actual, expected, "{case:?} {step} at {cursor:?} actions");
        out
    }

    fn press(&mut self, app: &mut App, case: Case, step: &str, anchor: Rect, source: Option<u32>) {
        // The press records its cursor immediately, before the next frame.
        let ui = app.ui.as_mut().unwrap();
        ui.cursor_moved(anchor.center().map(f64::from));
        ui.left_button(true);
        let out = self.draw(app, case, step, anchor.center(), true, None);
        let hover = app.ui.as_ref().unwrap().sorc.picker_hover;
        assert_eq!(hover, Some((case.side, ICE_BOLT, source)), "{case:?} {step} target at {anchor:?}");
        assert!(out.consumed, "{case:?} {step} picker must take the press at {anchor:?}");
    }

    fn hidden(&mut self, app: &mut App, case: Case, step: &str, anchor: Rect, cursor: [f32; 2], focused: bool, expected: Option<Action>) {
        let out = self.draw(app, case, step, cursor, focused, expected);
        let boxes = matches(&out.list, anchor, case.large);
        let hover = app.ui.as_ref().unwrap().sorc.picker_hover;
        if !boxes.is_empty() || hover.is_some() {
            let failure = format!("{case:?} {step} at {cursor:?} anchor {anchor:?} boxes {boxes:?} hover {hover:?}");
            eprintln!("picker tooltip or binding hover survived: {failure}");
            self.visible.push(failure);
        }
    }
}

fn tile(app: &App, case: Case, column: u32, raised: bool) -> Rect {
    let Case { side, size: [w, h], .. } = case;
    let ui = app.ui.as_ref().unwrap();
    let skill = ui.tables.skill(ICE_BOLT).and_then(|art| art.icon.as_ref())
        .unwrap_or_else(|| panic!("{case:?} missing Ice Bolt icon"));
    let sheet = ui.overlay.assets.sheet(skill.sheet.strip_prefix("data/hd/global/ui/").unwrap_or(&skill.sheet))
        .unwrap_or_else(|| panic!("{case:?} missing Ice Bolt sheet {}", skill.sheet));
    let scale = h as f32 / 2160.;
    let tile_size = sheet.frame_w as f32 * scale;
    let pitch = tile_size + 4. * scale;
    let half_gap = 146. * 0.5 * scale;
    let center = w as f32 / 2.;
    let x = match side {
        Side::Left => center - half_gap - tile_size - column as f32 * pitch,
        Side::Right => center + half_gap + column as f32 * pitch,
    };
    let y = h as f32 - 320. * scale - tile_size - if raised { pitch } else { 0. };
    Rect::new(x, y, tile_size, tile_size)
}

fn matches(list: &d2r_ui::draw::DrawList, anchor: Rect, large: bool) -> Vec<Rect> {
    let alpha = if large { 0.95 } else { 0.75 };
    list.quads.iter().filter_map(|q| {
        let [x, y, w, h] = q.dst;
        let hit = Rect::new(x, y, w, h);
        (matches!(q.tex, Tex::White) && q.tint == [0., 0., 0., alpha]
            && (hit.bottom() - anchor.y).abs() < 0.03
            && (hit.center()[0] - anchor.center()[0]).abs() < 0.03).then_some(hit)
    }).collect()
}

fn check_tip(frames: &mut Frames, app: &mut App, case: Case, step: &str, anchor: Rect, source: Option<u32>, knows_damage: bool) {
    let Case { size, large, .. } = case;
    let out = frames.draw(app, case, step, anchor.center(), true, None);
    let hover = app.ui.as_ref().unwrap().sorc.picker_hover;
    assert_eq!(hover, Some((case.side, ICE_BOLT, source)), "{case:?} {step} hover at {anchor:?}");
    let boxes = matches(&out.list, anchor, large);
    assert_eq!(boxes.len(), 1, "{case:?} {step} expected one tooltip at {anchor:?}, got {boxes:?}");
    let area = boxes[0];
    assert!(area.x >= 0. && area.y >= 0. && area.right() <= size[0] as f32 && area.bottom() <= size[1] as f32,
        "{case:?} {step} tooltip outside viewport: {area:?}");

    // Both kinds have rank 2 and the same row count. Check the actual glyphs against
    // independently composed rows so swapping the character and item labels fails.
    let level_key = if source.is_some() { "StrSkill117" } else { "StrSkill2" };
    let overlay = &mut app.ui.as_mut().unwrap().overlay;
    let expected = overlay.custom(&Input::default(), size[0], size[1], |ui| {
        let strings = &ui.assets.strings;
        let text = |key: &str| strings.get(key).unwrap_or_else(|| panic!("{case:?} {step} missing string {key}"));
        let mut rows = vec![text("skillname39").clone(), String::new()];
        rows.extend(text("skillld39").split('\n').map(str::to_owned));
        rows.push(String::new());
        rows.push(item_tooltip::fill(text(level_key), &[2]));
        rows.push(item_tooltip::fill(text("StrSkill3"), &[3]));
        // Rank 2, three hard synergy points (+45%), zero confirmed mastery.
        // Unknown mastery drops only damage. The cold duration is 185 frames at 25 Hz.
        if knows_damage {
            rows.push(item_tooltip::fill(text("StrSkill6"), &[5, 9]));
        }
        rows.push(text("StrSkill13").replace("%d", "7.4"));
        assert_eq!(rows.len(), if knows_damage { 9 } else { 8 }, "{case:?} {step} rows {rows:?}");

        let look = Look::from_assets(ui.assets);
        assert_eq!(look.font.face, d2r_ui::assets::Face::Exocet, "{case:?} {step} font face");
        assert_eq!(look.font.size, if large { 40. } else { 36. }, "{case:?} {step} font size");
        assert_eq!(look.padding, [20., 12., 20., 12.], "{case:?} {step} padding");
        let [left, top, right, bottom] = look.padding.map(|p| ui.px(p));
        let width = rows.iter().map(|row| ui.text_width(row, &look.font)).fold(0f32, f32::max) + left + right;
        let height = ui.line_h(&look.font) * rows.len() as f32 + top + bottom;
        assert!(width <= ui.w && height <= anchor.y,
            "{case:?} {step} English rows must fit without wrapping or shrinking: {width} x {height} at {anchor:?}");
        assert!((area.w - width).abs() < 0.03 && (area.h - height).abs() < 0.03,
            "{case:?} {step} expected {} rows, {width} x {height}, got {area:?}", rows.len());
        let lines: Vec<_> = rows.into_iter().map(|row| Line::new(row, Tint::Default)).collect();
        item_tooltip::draw(ui, &look, anchor, &lines).unwrap_or_else(|| panic!("{case:?} {step} missing reference tooltip"));
    });
    // The box is followed by its glyphs in the same atlas in both draw lists.
    assert!(expected.list.quads.len() > 1, "{case:?} {step} missing reference glyphs");
    let glyphs = &expected.list.quads[1..];
    let mut actual = out.list.quads.iter()
        .skip_while(|q| !matches!(q.tex, Tex::White) || q.dst != area.arr()).skip(1)
        .take_while(|q| {
            let [x, y, w, h] = q.dst;
            matches!(q.tex, Tex::Glyphs) && area.contains(Rect::new(x, y, w, h).center())
        });
    for (i, glyph) in glyphs.iter().enumerate() {
        let drawn = actual.next().unwrap_or_else(|| panic!("{case:?} {step} missing {level_key} glyph {i}"));
        assert_eq!((drawn.src, drawn.dst), (glyph.src, glyph.dst), "{case:?} {step} {level_key} glyph {i}");
    }
    assert!(actual.next().is_none(), "{case:?} {step} unexpected extra tooltip glyphs");
}

#[test]
#[ignore = "requires installed HUD assets, isolated key directory, default disconnect cleanup and skill cycling"]
fn installed_picker_keeps_same_owner_input_until_disconnect() {
    use crate::presentation::SkillHotkey;
    use crate::wire::{WireView, unit_facts::SessionEnd};
    use d2r_ui::options::store::Store;

    let (_publisher, presenter, _actions) = crate::presentation::channel();
    let mut app = App::new(presenter.shared, presenter.actions, Config::default());
    app.create_ui(Arc::new(RwLock::new(Store::memory())), None).unwrap();
    let ui = app.ui.as_mut().unwrap();
    let mut world = ClientWorld::new("Sage");
    assign_sorceress(&mut world, u32::MAX);
    world.apply(&WorldEvent::SkillSelected {
        unit_type: 0,
        id: HERO,
        hand: 0,
        skill: ICE_BOLT,
        source: u32::MAX,
    });
    let mut current = snapshot(&world, &CHARGED, true);
    let view = Arc::make_mut(current.skills.as_mut().unwrap());
    for (slot, source) in [None, Some(CHARGED[0]), Some(CHARGED[1])].into_iter().enumerate() {
        view.hotkeys[slot] = Some(SkillHotkey {
            side: Side::Right,
            skill: ICE_BOLT,
            source,
        });
    }
    let choice = |item| {
        Some(Action::SelectSkill {
            side: Side::Right,
            skill: ICE_BOLT,
            source: Some(item),
            weapon_set: WeaponSet::One,
            owner: world.hud.skill_owner,
        })
    };

    // A normal update keeps the cycle cursor and the hovered tile for this hero.
    ui.accept_snapshot(current.clone());
    ui.ui.cycle.activated(Some(1));
    ui.accept_snapshot(current.clone());
    assert_eq!(ui.ui.cycle.select(&ui.snapshot, false, 1), choice(CHARGED[1]));
    ui.picker.toggle(Side::Right);
    ui.sorc.picker_hover = Some((Side::Right, ICE_BOLT, Some(CHARGED[0])));
    ui.accept_snapshot(current.clone());
    assert_eq!(
        ui.skill_key(G::Skill(16)),
        Some(Action::BindHotkey {
            slot: 15,
            side: Side::Right,
            skill: ICE_BOLT,
            source: Some(CHARGED[0]),
        })
    );

    // End the session without a character change, then reuse the same hero
    // and slots. No intervening draw can clean up the previous hover.
    let mut ended = current.clone();
    let mut wire = WireView::default();
    wire.session_end = Some(SessionEnd::GameExit);
    ended.wire = Some(Arc::new(wire));
    ui.accept_snapshot(ended);
    assert!(ui.picker.open.is_none() && ui.sorc.picker_hover.is_none());
    ui.accept_snapshot(current);
    ui.picker.toggle(Side::Right);
    assert_eq!(ui.skill_key(G::Skill(16)), None);
    assert!(ui.picker.esc());
    assert_eq!(ui.ui.cycle.select(&ui.snapshot, false, 1), choice(CHARGED[0]));
    assert_eq!(ui.skill_key(G::Skill(3)), choice(CHARGED[1]));
}

#[test]
#[ignore = "requires installed English skill picker art and layout"]
fn installed_connected_hand_picker_tooltip_uses_exact_hand_item_and_hero() {
    // Collect visibility failures so one bad transition cannot mask the other hands and profiles.
    let mut visible = Vec::new();
    for large in [false, true] {
        use d2r_ui::options::store::{Store, gameplay::ids::LARGE_FONT};
        let (publisher, presenter, actions) = crate::presentation::channel();
        // follow_trade publishes receiver facts once per new UI, then only on change.
        // Opening inventory changes none of the flags for a carried item, chat or blocking panels.
        let mut frames = Frames {
            actions,
            initial: Some(Action::Wire(WireCommand::TradeUiFacts(Default::default()))),
            visible: Vec::new(),
        };
        let mut settings = Store::memory();
        settings.set(LARGE_FONT, serde_json::Value::Bool(large));
        let mut app = App::new(presenter.shared, presenter.actions, Config::default());
        app.create_ui(Arc::new(RwLock::new(settings)), None).unwrap();
        assert_eq!(app.ui.as_ref().unwrap().overlay.assets.large_font(), large);

        let mut world = ClientWorld::new("Sage");
        assign_sorceress(&mut world, CHARGED[0]);
        assert!(world.hud.skill_owner.is_some(), "large={large} initial hero assignment");
        assert_eq!(world.hud.left_skill_source, Some(CHARGED[0]), "large={large} initial left hand");
        let original = snapshot(&world, &CHARGED, true);
        publisher.publish(original.clone());
        app.ui.as_mut().unwrap().accept_snapshot(app.shared.take_latest().unwrap());

        for size in [[1920, 1080], [1440, 810]] {
            for side in [Side::Left, Side::Right] {
                let case = Case { side, size, large };
                app.ui.as_mut().unwrap().picker.toggle(side);
                let own = tile(&app, case, 0, false);
                let other = tile(&app, case, 0, true);
                let charged = tile(&app, case, 1, true);
                check_tip(&mut frames, &mut app, case, "own skill", own, None, true);
                check_tip(&mut frames, &mut app, case, "charged item 41", other, Some(CHARGED[0]), true);
                check_tip(&mut frames, &mut app, case, "charged item 83", charged, Some(CHARGED[1]), true);
                frames.hidden(&mut app, case, "unfocused", own, own.center(), false, None);
                frames.hidden(&mut app, case, "right edge", own, [own.right(), own.center()[1]], true, None);
                frames.hidden(&mut app, case, "cursor outside", own, [-1., -1.], true, None);
                app.ui.as_mut().unwrap().overlay.open(Screen::Options);
                frames.hidden(&mut app, case, "options open", own, own.center(), true, None);
                app.ui.as_mut().unwrap().overlay.open(Screen::Closed);
                let unavailable = snapshot(&world, &CHARGED[..1], false);
                app.ui.as_mut().unwrap().accept_snapshot(unavailable);
                frames.hidden(&mut app, case, "item 83 removed", charged, charged.center(), true, None);
                check_tip(&mut frames, &mut app, case, "own skill without damage", own, None, false);
                app.ui.as_mut().unwrap().accept_snapshot(original.clone());

                let narrow = [900, 810];
                let cover = Case { size: narrow, ..case };
                let covered = tile(&app, cover, 0, true);
                let ui = app.ui.as_mut().unwrap();
                ui.panel.set_open(true);
                let inventory = ui.layout.as_ref().unwrap_or_else(|| panic!("{cover:?} missing inventory layout"));
                ui.overlay.custom(&Input::default(), narrow[0], narrow[1], |ui| {
                    let panel = panel_rect(ui, inventory);
                    assert!(panel.contains(covered.center()), "{cover:?} inventory {panel:?} must cover raised tile {covered:?}");
                });
                frames.hidden(&mut app, cover, "inventory cover", covered, covered.center(), true, None);
                app.ui.as_mut().unwrap().panel.set_open(false);

                frames.press(&mut app, case, "selection press", charged, Some(CHARGED[1]));
                app.ui.as_mut().unwrap().left_button(false);
                let request = Action::SelectSkill {
                    side, skill: ICE_BOLT, source: Some(CHARGED[1]), weapon_set: WeaponSet::One, owner: world.hud.skill_owner,
                };
                frames.hidden(&mut app, case, "selection release", charged, charged.center(), true, Some(request));
                let ui = app.ui.as_ref().unwrap();
                assert_eq!(ui.picker.open, None, "{case:?} selection release must close picker");
                assert_eq!(ui.snapshot.hud, original.hud, "{case:?} selection release must wait for server confirmation");
            }
        }

        let size = [1920, 1080];
        let case = Case { side: Side::Right, size, large };
        let own = tile(&app, case, 0, false);
        app.ui.as_mut().unwrap().picker.toggle(Side::Right);
        assert!(app.ui.as_mut().unwrap().picker.esc(), "{case:?} Escape must close picker");
        frames.hidden(&mut app, case, "Escape", own, own.center(), true, None);
        app.ui.as_mut().unwrap().picker.toggle(Side::Right);
        frames.press(&mut app, case, "current hero press", own, None);
        for (step, event) in [
            ("local corpse", assignment(8, 1, b"Sage")),
            ("other player", assignment(9, 2, b"Other")),
            ("repeat assignment", assignment(HERO, 1, b"Sage")),
        ] {
            world.apply(&event);
            assert_eq!(world.player_id, Some(HERO), "{case:?} {step} local unit");
            assert_eq!(world.hud, original.hud, "{case:?} {step} must preserve the hero and hands");
            let ui = app.ui.as_mut().unwrap();
            ui.accept_snapshot(snapshot(&world, &CHARGED, true));
            assert_eq!(ui.picker.open, Some(case.side), "{case:?} {step} must keep picker open");
        }
        app.ui.as_mut().unwrap().left_button(false);
        let request = Action::SelectSkill {
            side: case.side, skill: ICE_BOLT, source: None, weapon_set: WeaponSet::One, owner: original.hud.skill_owner,
        };
        frames.hidden(&mut app, case, "current hero release", own, own.center(), true, Some(request));
        assert_eq!(app.ui.as_ref().unwrap().picker.open, None, "{case:?} current hero release must close picker");

        app.ui.as_mut().unwrap().picker.toggle(Side::Right);
        frames.press(&mut app, case, "old hero press", own, None);
        // Two local assignments between frames leave the same name, unit and class visible to the picker.
        world.apply(&assignment(HERO, 2, b"Sage"));
        assign_sorceress(&mut world, u32::MAX);
        assert_eq!(world.player_id, Some(HERO), "{case:?} replacement unit");
        assert_eq!(world.hud.class, original.hud.class, "{case:?} replacement class");
        assert_eq!(world.hud.character_name, original.hud.character_name, "{case:?} replacement name");
        assert!(world.hud.skill_owner.is_some(), "{case:?} missing replacement owner");
        assert_ne!(world.hud.skill_owner, original.hud.skill_owner, "{case:?} replace hero during press");
        app.ui.as_mut().unwrap().accept_snapshot(snapshot(&world, &[], false));
        assert_eq!(app.ui.as_ref().unwrap().picker.open, None, "{case:?} replacement must cancel the press before release");
        app.ui.as_mut().unwrap().left_button(false);
        frames.hidden(&mut app, case, "old hero release after replacement", own, own.center(), true, None);
        assert_eq!(app.ui.as_ref().unwrap().picker.open, None, "{case:?} hero replacement must close picker");
        visible.extend(frames.visible);
    }
    assert!(visible.is_empty(), "picker tooltip or binding hover survived: {visible:#?}");
}

#[test]
#[ignore = "requires installed HUD assets and an isolated key directory with skill cycling enabled"]
fn installed_warlock_replacement_resets_picker_hover_and_cycle_before_redraw() {
    use crate::presentation::SkillHotkey;
    use d2r_ui::options::store::Store;

    const BOLT: u16 = 395;
    let (_publisher, presenter, _actions) = crate::presentation::channel();
    let mut app = App::new(presenter.shared, presenter.actions, Config::default());
    app.create_ui(Arc::new(RwLock::new(Store::memory())), None).unwrap();
    let ui = app.ui.as_mut().unwrap();
    let mut world = ClientWorld::new("Sage");
    let actor = assignment(HERO, 7, b"Sage");
    world.apply(&actor);
    let own = WorldEvent::SkillSelected {
        unit_type: 0,
        id: HERO,
        hand: 0,
        skill: BOLT,
        source: u32::MAX,
    };
    world.apply(&own);
    let mut view = SkillsView::default();
    view.selectable = vec![
        SelectableSkill {
            id: BOLT,
            quantity: None,
            source: None,
            charge_rank: None,
        },
        SelectableSkill {
            id: BOLT,
            quantity: Some(3),
            source: Some(CHARGED[0]),
            charge_rank: Some(5),
        },
    ];
    view.hotkeys[0] = Some(SkillHotkey {
        side: Side::Right,
        skill: BOLT,
        source: None,
    });
    view.hotkeys[1] = Some(SkillHotkey {
        side: Side::Right,
        skill: BOLT,
        source: Some(CHARGED[0]),
    });
    view.hotkeys[15] = Some(SkillHotkey {
        side: Side::Left,
        skill: BOLT,
        source: None,
    });
    let mut snapshot = Snapshot {
        hud: world.hud.clone(),
        weapon_set: Some(WeaponSet::One),
        skills: Some(Arc::new(view)),
        ..Default::default()
    };
    ui.accept_snapshot(snapshot.clone());
    let owner = snapshot.hud.skill_owner;
    assert_eq!(
        ui.skill_key(G::Skill(16)),
        Some(Action::SelectSkill {
            side: Side::Left,
            skill: BOLT,
            source: None,
            weapon_set: WeaponSet::One,
            owner,
        })
    );
    assert_eq!(
        ui.skill_key(G::Skill(2)),
        Some(Action::SelectSkill {
            side: Side::Right,
            skill: BOLT,
            source: Some(CHARGED[0]),
            weapon_set: WeaponSet::One,
            owner,
        })
    );
    ui.ui.cycle.activated(Some(1));
    ui.tree.open = true;
    ui.picker.toggle(Side::Right);
    ui.sorc.picker_hover = Some((Side::Right, BOLT, None));
    assert_eq!(
        ui.skill_key(G::Skill(16)),
        Some(Action::BindHotkey {
            slot: 15,
            side: Side::Right,
            skill: BOLT,
            source: None,
        })
    );

    // Two assignments arrive between frames. Even the same slots, unit, name
    // and class cannot transfer a previous hover or last activated slot.
    world.apply(&assignment(HERO, 1, b"Sage"));
    world.apply(&actor);
    world.apply(&own);
    snapshot.hud = world.hud.clone();
    assert_ne!(snapshot.hud.skill_owner, owner);
    ui.accept_snapshot(snapshot);
    assert!(!ui.tree.open && ui.picker.open.is_none());
    // Reopen with the keyboard and press a slot before any pointer redraw.
    ui.picker.toggle(Side::Right);
    let stale_bind = ui.skill_key(G::Skill(16));
    assert!(ui.picker.esc());
    let next = ui.ui.cycle.select(&ui.snapshot, false, 1);
    let charged = Action::SelectSkill {
        side: Side::Right,
        skill: BOLT,
        source: Some(CHARGED[0]),
        weapon_set: WeaponSet::One,
        owner: ui.snapshot.hud.skill_owner,
    };
    assert_eq!((stale_bind, next), (None, Some(charged)));
}
