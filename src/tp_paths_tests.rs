//! Round 1316 (root item 3): the four town portal trigger paths with the installed tables. Each path runs the script
//! stage, then the same planner or guard the window's action uses, and is checked on the client bytes; the server's
//! answer (0x51 of objects.txt 59) then goes through the same portal binding for every path.
//!
//! - Belt: `Step::UseBelt` -> `BeltGuard::request(Hotkey)` (play.rs `Action::UseBelt`) -> 0x26 (13 bytes: item,
//!   on_merc 0, unk 0).
//! - Bag scroll and tome: `Step::UseItem` -> `LiveItems::plan_use` (`InventoryActions::on_action`) -> 0x20
//!   (13 bytes for item, player x and y).
//! - Skill: `Step::SelectRight(220)` -> `Command::SelectSkill { source: u32::MAX }` (play.rs
//!   `Action::SelectSkill`, no item source) -> 0x3C (9 bytes), then `Step::CastRight(Point)` -> 0x0C (5 bytes,
//!   `CastCommand` right press at a point).
//!
//! The play loop's session, guards and timing are not run here (no session in a unit test); the portal script tests
//! cover the stage order and the timeouts.
use std::sync::Arc;

use d2_gs::belt_commands::{BeltCommand, BeltContext, BeltGuard, BeltInput, BeltItemEvent, ItemFacts};
use d2_gs::d2gs::{Command, SkillHand};
use d2_gs::item_commands::{ItemCommand, ItemGuid};
use d2_items::items::{BodyLoc, InvPage, ItemAction, ItemBase, ItemBits, ItemCode, ItemLocation, ItemMode, ItemPacket};
use d2_gs::skill_casts::{CastCommand, CastHand, CastRepeat, CastTarget};
use d2_gs::world_objects::ObjectAssign;

use super::tests::{ready_feed, run};
use super::*;
use crate::live_items::LiveItems;
use crate::portal_pick::{PortalBinding, PortalSound, Tables, PORTAL_OPEN_SOUND};
use crate::stash_pick::ObjectCommand;

const ME: u32 = 1;
const BAG_SCROLL: u32 = 0x41;
const TOME: u32 = 0x42;
const BELT_SCROLL: u32 = 0x43;

fn item(id: u32, code: &str, mode: ItemMode, action: ItemAction, page: InvPage, x: u8) -> ItemPacket {
    let mut bytes = [b' '; 4];
    bytes[..code.len()].copy_from_slice(code.as_bytes());
    ItemPacket {
        opcode: 0x9c,
        action,
        length: 0,
        component: 0,
        item_id: id,
        owner: None,
        item: ItemBits {
            mode: Some(mode),
            base: Some(ItemBase::Code(ItemCode(bytes))),
            location: Some(ItemLocation::Stored { body_loc: BodyLoc::None, x, y: 0, page: Some(page) }),
            ..Default::default()
        },
    }
}

fn command_bytes(c: Command) -> Vec<u8> {
    let mut out = Vec::new();
    c.write(&mut out).unwrap();
    out
}

fn le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

#[test]
fn portal_four_trigger_paths_send_their_c2s_and_draw_the_same_portal() {
    let files = d2r_assets::gamefiles::require();
    let catalog = d2r_assets::item_catalog::ItemCatalog::load(files, "enUS");
    let mut items = LiveItems::new(Some(Arc::new(catalog)));
    items.set_player(ME);
    let mut belt = BeltGuard::new();
    belt.set_player(ME);
    let packets = [
        item(BAG_SCROLL, "tsc", ItemMode::Stored, ItemAction::PutInContainer, InvPage::Inventory, 0),
        item(TOME, "tbk", ItemMode::Stored, ItemAction::PutInContainer, InvPage::Inventory, 1),
        item(BELT_SCROLL, "tsc", ItemMode::InBelt, ItemAction::PutInBelt, InvPage::Belt, 0),
    ];
    for p in &packets {
        items.apply(p);
        assert_eq!(belt.on_item_packet(&BeltItemEvent::from_packet(p)), None);
    }
    // The script's item facts come from the same scan as the play loop's.
    let (belt_scroll, bag_scroll, tome) = tp_items(&items);
    assert_eq!((belt_scroll, bag_scroll, tome), (Some((0, BELT_SCROLL)), Some(BAG_SCROLL), Some(TOME)));
    for id in [BAG_SCROLL, TOME, BELT_SCROLL] {
        assert_eq!(items.usable(id), Some(true), "installed misc.txt useable of item {id:#x}");
    }
    let (px, py) = (200u16, 200u16);
    let base = Facts { position: Some((px, py)), level: Some(2), belt_scroll, bag_scroll, tome, ..Default::default() };
    let feed = ready_feed();
    let first = |stage: StageState| {
        let mut s = PortalScript::new(vec![stage], None);
        run(&mut s, &feed, 1000, 6000, &base)
    };
    let mut sent: Vec<(&str, Vec<Vec<u8>>)> = Vec::new();

    // Belt: the first step is the belt use (the scroll is in the belt already).
    let steps = first(StageState::Belt);
    let Step::UseBelt { slot, item: id } = steps[0].1 else { panic!("{steps:?}") };
    let facts = |g: ItemGuid| ItemFacts { useable: items.usable(g.0), ..ItemFacts::default() };
    let ctx = BeltContext { cursor: d2_gs::item_commands::Cursor::Empty, boxes: Some(4), other_request_pending: false, facts: &facts };
    let slot = d2_gs::belt_commands::BeltSlot::new(slot).unwrap();
    assert_eq!(slot.row(), 0, "a bottom-row slot: the hotkey use");
    let c = belt.request(BeltInput::Hotkey { column: slot.column(), shift: false, shown: Some(ItemGuid(id)) }, &ctx, 1).unwrap();
    assert_eq!(c, BeltCommand::Use { item: ItemGuid(BELT_SCROLL), on_merc: false });
    sent.push(("belt", vec![c.encode()]));

    // Bag scroll and tome: the bag use with the player's position.
    for (name, stage, want) in [("bag scroll", StageState::Bag, BAG_SCROLL), ("tome", StageState::Tome, TOME)] {
        let steps = first(stage);
        assert_eq!(steps[0].1, Step::UseItem(want), "{name}: {steps:?}");
        let c = items.plan_use(want, u32::from(px), u32::from(py)).unwrap();
        assert_eq!(c, ItemCommand::UseStoredItem { item: ItemGuid(want), x: 200, y: 200 });
        sent.push((name, vec![c.encode()]));
    }

    // Skill: select 220 on the right hand (no item source), then the right press at the point beside the player.
    let steps = first(StageState::Skill);
    assert_eq!(steps[0].1, Step::SelectRight(220));
    let Step::CastRight(crate::casts::CastAim::Point { x, y }) = steps[1].1 else { panic!("{steps:?}") };
    let select = Command::SelectSkill { id: 220, hand: SkillHand::Right, source: u32::MAX };
    let cast = CastCommand { hand: CastHand::Right, repeat: CastRepeat::Press, target: CastTarget::Point { x, y }, stand: false };
    sent.push(("skill", vec![command_bytes(select), cast.encode()]));

    let mut want_belt = vec![0x26];
    want_belt.extend(le(BELT_SCROLL));
    want_belt.extend(le(0));
    want_belt.extend(le(0));
    let use20 = |id: u32| {
        let mut b = vec![0x20];
        b.extend(le(id));
        b.extend(le(200));
        b.extend(le(200));
        b
    };
    let mut want_select = vec![0x3C, 220, 0, 0, 0];
    want_select.extend(le(u32::MAX));
    let want_cast = vec![0x0C, 203, 0, 203, 0];
    let want = [("belt", vec![want_belt]), ("bag scroll", vec![use20(BAG_SCROLL)]), ("tome", vec![use20(TOME)]), ("skill", vec![want_select, want_cast])];
    for ((name, got), (_, w)) in sent.iter().zip(want.iter()) {
        eprintln!("tp {name}: {}", got.iter().map(|b| b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" | "));
        assert_eq!(got, w, "{name}");
    }

    // The installed skills.txt row 220 is the town portal book skill (the skill path's id).
    let skills = String::from_utf8_lossy(&files.read("data/global/excel/skills.txt").unwrap()).into_owned();
    let mut lines = skills.lines();
    let header: Vec<&str> = lines.next().unwrap().split('\t').collect();
    let id_col = header.iter().position(|h| *h == "*Id").expect("skills.txt *Id");
    let row = lines.map(|l| l.split('\t').collect::<Vec<_>>()).find(|r| r.get(id_col) == Some(&"220")).expect("skills.txt 220");
    eprintln!("tp skills.txt 220: {:?}", &row[..2.min(row.len())]);
    assert!(row[0].to_ascii_lowercase().contains("townportal"), "{:?}", row[0]);

    // The server answer is the same for every path: a 0x51 of record 59 in mode 1 at the cast point.
    let tables = Tables::from_active().expect("installed portal tables");
    let mut answers = Vec::new();
    for (name, _) in &sent {
        let mut b = PortalBinding::new(tables.clone());
        let mut p = vec![0x51, 2];
        p.extend_from_slice(&0x500u32.to_le_bytes());
        for v in [59u16, 203, 203] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&[1, 0]);
        b.on_event(&d2_gs::d2gs::WorldEvent::Object(ObjectAssign::parse(&p).unwrap()), Some(2));
        let spawn = b.take_commands().into_iter().map(|c| match c {
            ObjectCommand::Spawn { record, definition, mode, .. } => format!("{record} {definition} mode {mode}"),
            c => format!("{c:?}"),
        });
        let spawn: Vec<String> = spawn.collect();
        let sounds = b.take_sounds();
        let looped = b.loop_sound(0x500).map(str::to_owned);
        eprintln!("tp {name}: server 0x51 -> {spawn:?}, sounds {:?}, loop {looped:?}", sounds.iter().map(|s| s.sound).collect::<Vec<_>>());
        assert_eq!(spawn, ["59 data/hd/objects/vfx_only/town_portal.json mode 1"], "{name}");
        assert_eq!(sounds, vec![PortalSound { sound: PORTAL_OPEN_SOUND, emitter: [203., 203.], player: None }], "{name}");
        assert_eq!(looped.as_deref(), Some("player_townportal_loop_hd"), "{name}");
        answers.push((spawn, sounds, looped));
    }
    assert!(answers.windows(2).all(|w| w[0] == w[1]), "the same portal for every path");
}
