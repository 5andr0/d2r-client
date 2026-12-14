//! Installed CPU overlay and inventory planner. No peer, character file or graphics device.
use super::*;
use crate::inventory_actions::{EquipRefusal, Rejected};
use crate::item_requirements::{StatTotals, equip_all_qualities_on};
use crate::ruleset;
use crate::skill_requirements::SkillSession;
use crate::wire::commands::WireCommand;
use crate::world::ClientWorld;
use d2_gs::d2gs::Position;
use d2_gs::d2r::{ALL_CAPABILITIES, Profile};
use d2_gs::item_commands::BodyLoc;
use d2_gs::skill_packets::{SkillEntry, SkillPacket};
use d2r_ui::options::store::Store;
use winit::dpi::PhysicalPosition;
use winit::event::DeviceId;
use winit::keyboard::ModifiersState;

const SWORD: u32 = 1;
const BAG: Location = Location::Bag { column: 0, row: 0 };
const HAND: Location = Location::Equipment(body_loc::RIGHT_ARM);

struct ResetCaps;
impl Drop for ResetCaps {
    fn drop(&mut self) {
        ruleset::set_negotiated_caps(0);
    }
}

fn isolated_native(build: u32) -> ResetCaps {
    // The ruleset and installed writer are process-wide. Reject mixed batches before choosing either.
    let module = module_path!().split_once("::").unwrap().1;
    let case = format!("{module}::installed_{build}_levitation_card_and_equip");
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(
        args,
        [
            "realm",
            "--ignored",
            "--exact",
            "--test-threads=1",
            case.as_str(),
            "--",
            "--d2r"
        ]
    );
    ruleset::startup_args().unwrap();
    d2r_assets::gamefiles::require();
    ruleset::bind_installed_profile().unwrap();
    let profile = ruleset::d2r_profile();
    assert_eq!(profile, Profile::new(build, ALL_CAPABILITIES));
    assert!(!SkillSession::current().allows_class(Some(7)));
    ruleset::set_negotiated_caps(profile.capabilities);
    let reset = ResetCaps;
    assert!(SkillSession::current().allows_class(Some(7)) && equip_all_qualities_on());
    reset
}

// Plain, unsocketed normal sword. All three messages retain the same item body.
fn sword(action: ItemAction) -> WorldEvent {
    let owned = action != ItemAction::PutInContainer;
    let (mode, loc, page, extra) = match action {
        ItemAction::PutInContainer => (0, 0, 1, 0),
        ItemAction::RemoveFromContainer => (4, 0, 1, 0),
        ItemAction::Equip => (1, u32::from(body_loc::RIGHT_ARM), 0, ItemFlags::NEW_ITEM),
        _ => unreachable!(),
    };
    let mut bits = SaveBits::default();
    bits.put(ItemFlags::IDENTIFIED | ItemFlags::JUST_SAVED | extra, 32)
        .put(101, 10)
        .put(mode, 3)
        .put(loc, 4)
        .put(0, 8)
        .put(page, 3)
        .put(u32::from_le_bytes(*b"lsd "), 32);
    bits.put(0, 3)
        .put(25, 7)
        .put(2, 4)
        .put(0, 2)
        .put(12, 8)
        .put(12, 9)
        .put(511, 9);
    WorldEvent::Item(ItemPacket {
        opcode: if owned { 0x9d } else { 0x9c },
        length: (bits.bytes.len() + if owned { 13 } else { 8 }) as u8,
        component: 0,
        action,
        item_id: SWORD,
        owner: owned.then_some(ItemOwner {
            unit_type: 0,
            unit_id: PLAYER,
        }),
        item: decode_item_bits(&bits.bytes),
    })
}

fn frame_actions(app: &mut App, actions: &Actions) -> Vec<Action> {
    frame(app);
    std::iter::from_fn(|| actions.try_recv())
        .filter(|a| !matches!(a, Action::Wire(WireCommand::TradeUiFacts(_))))
        .collect()
}

fn point(app: &mut App, [x, y]: [f32; 2]) {
    app.dispatch_window_event(WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(f64::from(x), f64::from(y)),
    });
}

fn click(app: &mut App, actions: &Actions, shift: bool) -> (Vec<Action>, Vec<Action>) {
    let key = if shift {
        ModifiersState::SHIFT
    } else {
        ModifiersState::empty()
    };
    app.dispatch_window_event(WindowEvent::ModifiersChanged(key.into()));
    let left = |state| WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Left,
    };
    app.dispatch_window_event(left(ElementState::Pressed));
    let pressed = frame_actions(app, actions);
    assert!(frame_actions(app, actions).is_empty(), "held click repeated");
    // Equip is a press action. Release Shift first so an unclaimed release
    // exercises the ordinary local selection, outside the separate belt route.
    app.dispatch_window_event(WindowEvent::ModifiersChanged(ModifiersState::empty().into()));
    app.dispatch_window_event(left(ElementState::Released));
    let released = frame_actions(app, actions);
    assert!(frame_actions(app, actions).is_empty(), "idle repeat");
    (pressed, released)
}

fn check_card(ui: &mut UiState, list: &draw::DrawList, strength: i64, eligible: bool) {
    assert_eq!(ui.panel.hovered_item(), Some(SWORD));
    let [card] = ui.quick.drawn.as_slice() else {
        panic!("expected only the hovered sword")
    };
    assert_eq!(
        card.hints.contains(&ui.overlay.assets.strings[item_hints::EQUIP]),
        eligible,
        "{card:?}"
    );
    let look = item_tooltip::Look::from_assets(&ui.overlay.assets);
    let r = card.rect;
    let bg = list
        .quads
        .iter()
        .rposition(|q| matches!(q.tex, draw::Tex::White) && q.dst == r.arr() && q.tint == look.background)
        .expect("drawn tooltip background");
    let (mut h, mut top) = (0., 0.);
    ui.overlay.custom(&Input::default(), WIDTH, HEIGHT, |u| {
        h = u.line_h(&look.font);
        top = u.px(look.padding[1]);
    });
    let text = |key: &str, value: i64| item_tooltip::fill(&ui.tables.item_modifier(key).unwrap(), &[value]);
    for (row_text, tint) in [
        (text("ItemStats1f", 36), Tint::Default),
        (
            text("ItemStats1e", strength),
            if eligible { Tint::Default } else { Tint::Red },
        ),
    ] {
        let rows: Vec<_> = card.body.iter().enumerate().filter(|(_, s)| **s == row_text).collect();
        let [(row, _)] = rows.as_slice() else {
            panic!("expected one {row_text:?} in {card:?}")
        };
        let band = draw::Rect::new(r.x, r.y + top + h * *row as f32, r.w, h);
        let colors: Vec<_> = list.quads[bg + 1..]
            .iter()
            .filter_map(|q| {
                let [x, y, w, height] = q.dst;
                (matches!(q.tex, draw::Tex::Glyphs)
                    && band.contains([x + w * 0.5, y + height * 0.5])
                    && !look.font.shadow.is_some_and(|(shadow, _)| shadow == q.tint))
                .then_some(q.tint)
            })
            .collect();
        assert!(
            !colors.is_empty() && colors.iter().all(|c| *c == look.color(tint)),
            "{row_text}: {colors:?}"
        );
    }
    assert!(!card.body.contains(&text("ItemStats1e", if eligible { 51 } else { 50 })));
}

#[test]
#[ignore = "dedicated native 93847 process with installed English tables and UI"]
fn installed_93847_levitation_card_and_equip() {
    levitation_card_and_equip(93847);
}

#[test]
#[ignore = "dedicated native 95032 process with installed English tables and UI"]
fn installed_95032_levitation_card_and_equip() {
    levitation_card_and_equip(95032);
}

fn levitation_card_and_equip(build: u32) {
    let _reset = isolated_native(build);
    let rules = ItemRules::load(d2r_assets::gamefiles::require());
    let mut views = RequirementViews::load();
    let mut prices = PriceWire::default();
    let mut guard = InventoryActions::new();
    guard.set_player(PLAYER);
    let mut world = ClientWorld::new("QaWarlock");
    world.apply(&WorldEvent::PlayerAssigned {
        id: PLAYER,
        class: 7,
        name: b"QaWarlock".to_vec(),
        position: Position { x: 180, y: 200 },
    });
    for (id, raw) in [(12, 75), (0, 50), (2, 36)] {
        world.apply(&WorldEvent::Attribute { id, raw });
    }
    world.resistance.act_loaded();
    world
        .resistance
        .on_state_message(&[0xaa, 0, PLAYER as u8, 0, 0, 0, 8, 0xff]);
    world.apply(&WorldEvent::Skill(SkillPacket::List {
        unit_id: PLAYER,
        entries: vec![SkillEntry { skill: 383, hard: 4 }],
    }));
    let stored = sword(ItemAction::PutInContainer);
    world.apply(&stored);
    let WorldEvent::Item(packet) = &stored else {
        unreachable!()
    };
    prices.on_item(packet, &world.items);
    assert_eq!(guard.on_world_event(&stored, &world.items, 0), Step::default());
    world.apply(&WorldEvent::LoadComplete);
    let birth = BagBirth::read(PLAYER, world.items.get(SWORD).unwrap()).unwrap();
    let revision = world.items.revision();
    let (publisher, presenter, actions) = crate::presentation::connected_channel();
    let mut app = App::new(
        presenter.shared,
        presenter.actions,
        Config {
            size: SIZE,
            ..Default::default()
        },
    );
    app.present_trace = None;
    app.create_ui(Arc::new(std::sync::RwLock::new(Store::memory())), None)
        .unwrap();

    for (hard, need, eligible) in [(4, 51, false), (5, 50, true)] {
        if hard == 5 {
            world.apply(&WorldEvent::Skill(SkillPacket::Update {
                unit_type: 0,
                unit_id: PLAYER,
                skill: 383,
                hard,
                bonus: 0,
                remove: false,
            }));
        }
        let (hud, skills) = crate::play::starter_snapshot(&world);
        let skills = skills.unwrap();
        assert!(skills.ranks.contains(&(383, hard)));
        assert_eq!((world.player_id, hud.class), (Some(PLAYER), Some(7)));
        let attr = |id| hud.attributes.get(&id).copied();
        let stats = PlayerStats {
            class: hud.class,
            level: attr(12),
            strength: attr(0),
            dexterity: attr(2),
        };
        assert_eq!(
            (stats.level, stats.strength, stats.dexterity),
            (Some(75), Some(50), Some(36))
        );
        let stat_totals = world
            .resistance
            .advanced_totals(&hud.attributes, &world.items, hud.class, &world.skills);
        let totals = StatTotals::for_player(&stat_totals, &world, SkillSession::current(), true);
        assert_eq!((totals.strength, totals.dexterity), (Some(50), Some(36)));
        let inventory = world.items.view();
        assert_eq!(inventory.items.len(), 1);
        assert_eq!((inventory.items[0].id, inventory.items[0].location), (SWORD, BAG));
        let requirements = views
            .publish_with_totals(
                Some(&rules),
                &world.items,
                world.player_id,
                stats,
                totals,
                Some(true),
                None,
                &|item| prices.header(item),
            )
            .unwrap();
        assert_eq!(requirements.has_unmet(SWORD), !eligible);
        let belt = world.items.belt_view();
        publisher.publish(Snapshot {
            hud,
            skills: Some(Arc::new(skills)),
            stat_totals,
            expansion: Some(true),
            belt: Some(belt),
            hand_arrivals: inventory.hand_arrivals(&world.items),
            equip_arrivals: inventory.equip_arrivals(&world.items),
            inventory: Some(inventory),
            item_requirements: Some(requirements),
            bag_move_births: Some(Arc::from([birth])),
            bag_belt_cursor_empty: guard.cursor() == Cursor::Empty,
            weapon_set: Some(WeaponSet::One),
            ..Default::default()
        });
        let ui = app.ui.as_mut().unwrap();
        ui.accept_snapshot(app.shared.take_latest().unwrap());
        ui.set_inventory_open(true);
        assert!(frame_actions(&mut app, &actions).is_empty());
        let layout = app.ui.as_ref().unwrap().layout.as_ref().unwrap();
        let tx = layout.transform(EXTENT);
        let bag = tx.rect(layout.grid.footprint(0, 0, [1, 1])).center();
        let slot = tx
            .rect(
                layout
                    .slots
                    .iter()
                    .find(|s| s.body_loc == body_loc::RIGHT_ARM)
                    .unwrap()
                    .rect,
            )
            .center();
        point(&mut app, bag);
        let out = frame(&mut app);
        assert_eq!(actions.try_recv(), None);
        check_card(app.ui.as_mut().unwrap(), &out.list, need, eligible);

        // A refused shortcut offers no command. Force the independent planner decision
        // with ordinary bag and slot clicks, retaining any local selection on release.
        let (pressed, released) = click(&mut app, &actions, true);
        assert!(released.is_empty());
        let moves = if eligible {
            pressed
        } else {
            assert!(pressed.is_empty());
            if !app.ui.as_ref().unwrap().panel.has_selection() {
                let (down, up) = click(&mut app, &actions, false);
                assert!(down.is_empty() && up.is_empty());
            }
            point(&mut app, slot);
            let (down, up) = click(&mut app, &actions, false);
            assert!(down.is_empty());
            up
        };
        let [
            action @ Action::MoveBagItem {
                request, birth: actual, ..
            },
        ] = moves.as_slice()
        else {
            panic!("{moves:?}")
        };
        assert_eq!(
            (*actual, request.item_id, request.from, request.to),
            (birth, SWORD, BAG, HAND)
        );
        assert_eq!(world.items.revision(), revision);
        let before = world.hud.clone();
        let items = &world.items;
        let checked = std::cell::Cell::new(false);
        let gate = |id| {
            assert!(!checked.replace(true), "duplicate eligibility check");
            assert_eq!(id, SWORD);
            let item = items.get(id).unwrap();
            // The one applicable retry in play.rs for this plain, unsocketed sword.
            match rules.equip_check(item, &items.socketed(id), None, stats) {
                Err(EquipRefusal::StrengthTooLow { need: 55, have: 50 }) => {
                    let rows = world
                        .resistance
                        .stat_totals(&world.hud.attributes, items, world.hud.class);
                    let live = StatTotals::for_player(&rows, &world, SkillSession::current(), true);
                    views.check_equip(&rules, items, None, item, stats, live, Some(true), &|i| {
                        prices.header(i)
                    })
                }
                other => panic!("unexpected base check {other:?}"),
            }
        };
        let result = guard.on_action_with_hands(action, items, world.position, 1, &gate, &|a, b| {
            rules.hands_compatible(items.get(a)?, items.get(b)?, stats.class)
        });
        assert!(checked.get(), "inventory plan skipped eligibility");
        assert_eq!(world.hud, before);
        assert_eq!(BagBirth::read(PLAYER, items.get(SWORD).unwrap()), Some(birth));
        assert_eq!(guard.cursor(), Cursor::Empty);
        if !eligible {
            assert_eq!(
                result,
                Err(Rejected::Equip {
                    item_id: SWORD,
                    why: EquipRefusal::StrengthTooLow { need: 51, have: 50 }
                })
            );
            assert!(!guard.busy());
            app.ui.as_mut().unwrap().set_inventory_open(false);
            continue;
        }
        let pickup = result.unwrap().send.unwrap();
        assert_eq!(pickup, ItemCommand::PickUpStoredItem { item: ItemGuid(SWORD) });
        guard.bag_pickup_written(pickup);
        assert!(guard.busy());
        assert_eq!(guard.guard().equipped(BodyLoc::RightArm), None);
        assert_eq!(world.items.get(SWORD).unwrap().place, Place::Bag { x: 0, y: 0 });
        let lift = sword(ItemAction::RemoveFromContainer);
        world.apply(&lift);
        let next = guard.on_world_event(&lift, &world.items, 2);
        assert_eq!(
            next.send,
            Some(ItemCommand::EquipCursorItem {
                item: ItemGuid(SWORD),
                loc: BodyLoc::RightArm
            })
        );
        assert_eq!(world.items.get(SWORD).unwrap().place, Place::Cursor);
        let equipped = sword(ItemAction::Equip);
        world.apply(&equipped);
        let done = guard.on_world_event(&equipped, &world.items, 3);
        assert_eq!(done.send, None);
        assert_eq!(done.report.unwrap().ended, Ended::Done);
        assert_eq!(world.items.get(SWORD).unwrap().place, Place::Equipped(4));
        assert!(!guard.busy() && guard.cursor() == Cursor::Empty);
        assert_eq!(guard.guard().equipped(BodyLoc::RightArm), Some(ItemGuid(SWORD)));
        assert_eq!(world.hud, before);
    }
    assert!(app.gfx.is_none());
}
