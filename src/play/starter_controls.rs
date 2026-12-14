//! The production writer and the initial Play projections share a skill through
//! the server's ordinary hand, equipment and vital updates. This is a CPU fixture.
use super::*;
use crate::ui::char_bindings::{CharacterBindings, CharacterKey, ValidatedRestore};
use d2_items::item_codec::{F_NEW, Item};
use d2_save::d2r::D2rSave;
use d2_tables::{TxtSaveTables, table::Table};

fn created(bytes: &[u8]) -> (D2rSave, Item) {
    let files = d2r_assets::gamefiles::require();
    let table = |name: &str| {
        let path = format!("data/global/excel/{name}.txt");
        let raw = files.read(&path).unwrap();
        Table::parse(name, &raw)
    };
    let tables = TxtSaveTables::from_d2r(
        &table("itemstatcost"),
        &table("itemtypes"),
        [&table("weapons"), &table("armor"), &table("misc")],
    )
    .unwrap();
    let save = D2rSave::parse_native(bytes, &tables).unwrap();
    let record = &save.items.player.items[0].item;
    let (dagger, _) = d2_items::d2r_item_codec::item_from_d2r(record, &tables).unwrap();
    (save, dagger)
}

fn equipped_dagger(item: &Item) -> Vec<u8> {
    // Build an owned item update from the parsed starter. The save-only flag
    // and item seed are not part of this network item representation.
    assert_eq!((item.code, item.body_loc), (*b"dgr ", u32::from(BodyLoc::RightArm.raw())));
    let ext = item.ext.as_ref().unwrap();
    let [list] = ext.lists.as_slice() else { panic!("expected one stat list") };
    let [grant] = list.as_slice() else { panic!("expected a single grant") };
    assert_eq!((grant.id, grant.param, grant.value), (107, u32::from(BOLT), 1));
    let flags = (item.flags & !F_NEW) | ItemFlags::NEW_ITEM;
    assert_eq!(item.flags & F_NEW, F_NEW);
    assert_eq!(
        flags,
        ItemFlags::IDENTIFIED | ItemFlags::START_ITEM | ItemFlags::JUST_SAVED | ItemFlags::NEW_ITEM
    );
    let mut bits = d2_items::stream::Writer::default();
    for (value, width) in [
        (flags, 32),
        (item.format, 10),
        (item.mode, 3),
        (item.body_loc, 4),
        (item.x, 4),
        (item.y, 4),
        (item.page, 3),
        (u32::from_le_bytes(item.code), 32),
        (ext.n_socketed, 3),
        (ext.ilvl, 7),
        (ext.quality.number(), 4),
        (0, 2), // no alternate graphics or automatic prefix
        (ext.max_dur.unwrap().try_into().unwrap(), 8),
        (ext.cur_dur.unwrap().try_into().unwrap(), 9),
        (grant.id, 9),
        (grant.param, 9),
        (grant.value.try_into().unwrap(), 3),
        (511, 9),
    ] {
        bits.bits_checked(u64::from(value), width, "starter field").unwrap();
    }
    let body = bits.finish();
    let mut packet = vec![0x9d, ItemAction::Equip.raw(), (13 + body.len()) as u8, 5];
    packet.extend(ITEM.to_le_bytes());
    packet.push(0);
    packet.extend(PLAYER.to_le_bytes());
    packet.extend(body);
    packet
}

fn confirm_hand(world: &mut ClientWorld, id: u32, left: bool, skill: u16) {
    let mut p = vec![0x23, 0];
    p.extend(id.to_le_bytes());
    p.push(u8::from(left));
    p.extend(skill.to_le_bytes());
    p.extend(u32::MAX.to_le_bytes());
    receive(world, &p);
}

fn vitals(world: &mut ClientWorld, x: u16, mana: u16, prediction: bool) {
    let (op, width, offset) = if prediction { (0x18, 14, 59) } else { (0x95, 12, 45) };
    let packed = 55u128 | (u128::from(mana) << 15) | (86 << 30) | (u128::from(x) << offset) | (200 << (offset + 16));
    let mut p = vec![op];
    p.extend_from_slice(&packed.to_le_bytes()[..width]);

    // Match the session decoder. The basic decoder leaves 0x18 as Other,
    // which would silently keep the previous 0x95 mana and position.
    use d2_gs::{d2gs::decode_world_typed, d2gs_messages::ServerMessage};
    assert!(decode_world_typed(&p[..p.len() - 1]).unwrap().is_none());
    let (event, used) = decode_world_typed(&p).unwrap().unwrap();
    assert_eq!(used, p.len());
    assert!(matches!(
        (prediction, &event),
        (true, WorldEvent::Message(ServerMessage::VitalsPrediction(_))) | (false, WorldEvent::Vitals { .. })
    ));
    world.apply(&event);
    assert_eq!(world.hud.mana, Some(u32::from(mana)), "mana after {op:#04x}");
    assert_eq!(world.position, Some(Position { x, y: 200 }), "placement after {op:#04x}");
}

fn check_press(
    world: &ClientWorld,
    rules: &SkillRequirementsTable,
    uses: &UseTable,
    guard: &mut CastGuard,
    expected: Result<u16, CastRefusal>,
) {
    let (hud, view) = connected_skills_snapshot(world, Some(rules));
    let view = view.unwrap();
    let town = crate::casts::hero_in_town(world);
    let ui = Rule::with(Some(uses), town, Some(&view), hud.mana);
    assert_eq!(ui.unusable(BOLT, None), expected.is_err(), "town={town} mana={:?} expected={expected:?}", hud.mana);
    let own = ui.inputs(BOLT, None);
    assert_eq!((own.level, own.item, own.quantity), (Some(1), false, None));
    assert_eq!(hud.own_hand_ids(), [Some(0), Some(BOLT)]);
    let granted = hand_grants(world, Some(rules), SkillSession::current(), hud.own_hand_ids(), |id| {
        let own = rules.get(id).is_ok_and(|r| r.class.is_some() && r.class == world.hud.class);
        world.resistance.item_grants_skill(&hud.attributes, &world.items, id, own) == Some(true)
    });
    guard.set_effective_levels(crate::skill_ui_bonus::levels(world).ranks);
    let facts = CastFacts {
        player: world.player_id,
        position: world.position,
        left_skill: hud.left_skill,
        right_skill: hud.right_skill,
        mana: hud.mana,
        skills: &world.skills,
        unit_at: &|_, _| None,
        in_town: town,
        granted: &granted,
        skill_delay: false,
        charged_hand: [false; 2],
    };
    let attempt = guard.plan(&facts, CastHand::Right, CastAim::Point { x: 188, y: 200 }, false);
    assert_eq!(attempt.map(|p| p.skill), expected);
}

impl crate::play::StarterNetwork {
    // Only the isolated installed creation gate calls this. No socket is opened.
    pub(crate) fn assert_created_controls(profile: Profile, bytes: &[u8]) {
        assert_eq!(profile, crate::ruleset::d2r_profile());
        assert!(matches!(profile.build, 93847 | 95032));
        assert_eq!(profile, Profile::new(profile.build, ALL_CAPABILITIES));
        let (save, dagger) = created(bytes);
        let h = &save.head.header;
        assert_eq!((h.class, h.level, h.weapon_switch), (7, 1, 0));
        assert_eq!(save.skills.ranks, [0; 30]);
        assert_eq!(h.skill_keys.len(), 16);
        assert!(h.skill_keys.iter().all(|slot| (slot.skill, slot.key) == (u16::MAX, 0)));
        assert!(h.selected_skills.iter().map(|s| (s.skill, s.item_index)).eq([(0, 0), (BOLT, 0), (0, 0), (0, 0)]));
        let name = save.name();
        let key = CharacterKey::new("offline", "local", &name).unwrap();
        assert_eq!(CharacterBindings::new(&key).validate_restore(|_, _, _| true), ValidatedRestore::default());
        let stat = |id| save.stats.stats.iter().find(|s| s.id == id).unwrap().value.unwrap();
        assert_eq!((stat(1), stat(8), stat(9)), (20, 20 << 8, 20 << 8));

        let mut world = ClientWorld::new(&name);
        assert_eq!((world.hud.own_hand_ids(), world.hud.mana), ([None; 2], None));
        assert!(world.waypoints.open().is_none());
        assert!(world.hotkeys.slots().iter().all(Option::is_none));
        assert!(!SkillSession::current().allows_class(Some(h.class)));
        struct ResetCaps;
        impl Drop for ResetCaps {
            fn drop(&mut self) {
                crate::ruleset::set_negotiated_caps(0);
            }
        }
        let reset = ResetCaps;
        crate::ruleset::set_negotiated_caps(profile.capabilities);
        let files = d2r_assets::gamefiles::require();
        let rules = load_skill_requirements().unwrap();
        assert!(SkillSession::current().allows_hand(Some(&rules), BOLT, SkillSide::Right));
        let uses = UseTable::load(|path| CatalogFiles::read(files, path)).unwrap();
        let costs = SkillCosts::load(|path| CatalogFiles::read(files, path)).unwrap();
        assert_eq!(costs.cost256(BOLT, 1), Some(512));
        let mut guard = CastGuard::new(Some(costs));
        receive(&mut world, &[3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0]);
        world.apply(&WorldEvent::PlayerAssigned {
            id: PLAYER,
            class: h.class,
            name: name.into_bytes(),
            position: Position { x: 180, y: 200 },
        });
        receive(&mut world, &[7, 36, 0, 40, 0, 1]);
        receive(&mut world, &[0xaa, 0, PLAYER as u8, 0, 0, 0, 8, 0xff]);
        receive(
            &mut world,
            &SkillPacket::List {
                unit_id: PLAYER,
                entries: [0, 2, 1, 217, 218, 219, 220, 3].map(|skill| SkillEntry { skill, hard: 1 }).to_vec(),
            }
            .encode(),
        );
        let right = h.selected_skills[1].skill;
        confirm_hand(&mut world, PLAYER + 1, false, right);
        assert_eq!(world.hud.right_skill, None);
        confirm_hand(&mut world, PLAYER, false, right);
        assert!(!skills_view(&world, Some(&rules)).unwrap().selectable.iter().any(|s| s.id == BOLT));
        for id in [0u8, 1, 2, 3, 12] {
            receive(&mut world, &[0x1d, id, stat(u16::from(id)).try_into().unwrap()]);
        }
        let [lo, hi] = u16::try_from(stat(9)).unwrap().to_le_bytes();
        receive(&mut world, &[0x1e, 9, lo, hi]);
        assert_eq!((world.hud.mana, world.hud.max_mana), (None, Some(20)));
        confirm_hand(&mut world, PLAYER, true, h.selected_skills[0].skill);
        confirm_hand(&mut world, PLAYER, false, right);
        receive(&mut world, &equipped_dagger(&dagger));
        vitals(&mut world, 180, 20, false);
        receive(&mut world, &[4]);
        request_missing_hands(&world, &guard, Some(&rules), [false; 2], |_| panic!("unexpected hand replacement"));
        let (_, view) = connected_skills_snapshot(&world, Some(&rules));
        let view = view.unwrap();
        assert!(world.skills.skill(BOLT).is_none());
        assert!(view.hotkeys.iter().all(Option::is_none));
        assert_eq!(view.selectable.iter().filter(|s| s.id == BOLT && s.source.is_none()).count(), 1);
        assert!(own_skill_selectable(&world, Some(&rules), SkillSession::current(), BOLT, || false));
        assert!(charged_skills::available(&world.items, PLAYER).is_empty());
        assert_eq!(world.hud.mana, Some(20));
        check_press(&world, &rules, &uses, &mut guard, Err(CastRefusal::InTown(BOLT)));

        receive(&mut world, &[8, 36, 0, 40, 0, 1]);
        receive(&mut world, &[7, 37, 0, 40, 0, 2]);
        vitals(&mut world, 185, 1, true);
        check_press(&world, &rules, &uses, &mut guard, Err(CastRefusal::NoMana { mana: 1, cost256: 512 }));
        vitals(&mut world, 185, 2, false);
        check_press(&world, &rules, &uses, &mut guard, Ok(BOLT));
        assert_eq!(world.hud.mana, Some(2), "planning cannot debit the HUD");
        receive(&mut world, &[0x1e, 8, 0xff, 1]);
        assert_eq!((world.hud.mana, world.hud.max_mana), (Some(1), Some(20)));
        drop(reset);
        assert!(skills_view(&world, Some(&rules)).is_none());
    }
}
