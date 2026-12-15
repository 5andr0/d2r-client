//! Synthetic item frames built field by field against the installed catalog and books.txt
//! (`D2R_GAME_FILES`, required). No game data is stored here.

use std::sync::Arc;

use d2r_assets::item_catalog::{ItemCatalog, ItemCode, WireNames, WireRow};
use d2_items::item_stats::{ItemStat, ItemStats, StatList, StatListKind};
use d2_items::items::{
    BodyLoc, ItemAction, ItemBase, ItemBits, ItemFlags, ItemLocation, ItemMode, ItemPacket, ItemQuality, ItemStop, ItemTail,
    StatLists, TailField, ItemCode as WireCode, InvPage,
};

use super::*;
use crate::live_items::{Holder, InstanceTail, LiveItem, LiveItems, Place};

const ME: u32 = 1;
const ID: u32 = ItemFlags::IDENTIFIED | ItemFlags::ITEM | ItemFlags::JUST_SAVED;

fn installed() -> (LiveItems, &'static BookRows) {
    let files = d2r_assets::gamefiles::require();
    let mut items = LiveItems::new(Some(Arc::new(ItemCatalog::load(files, "enUS"))));
    items.set_player(ME);
    (items, BookRows::installed().expect("installed books.txt"))
}

fn tail(level: u8, filled: u8, sockets: TailField<u8>, lists: Option<Vec<(u16, i64)>>) -> InstanceTail {
    let (stat_lists, stats) = match lists {
        None => (StatLists::Empty, ItemStats::default()),
        Some(v) => (
            StatLists::Present,
            ItemStats {
                lists: vec![StatList {
                    kind: StatListKind::Base,
                    stats: v.into_iter().map(|(id, value)| ItemStat { id, param: 0, value, val_shift: 0 }).collect(),
                    complete: true,
                }],
                stop: None,
                end_bit: Some(100),
                trailing_bits: Some(2),
            },
        ),
    };
    InstanceTail::Decoded { item_level: level, sockets_filled: filled, tail: ItemTail { sockets, stat_lists, ..ItemTail::default() }, stats }
}

fn item(id: u32, code: &str, flags: u32, quality: ItemQuality, names: WireNames, tail: InstanceTail, place: Place) -> LiveItem {
    LiveItem {
        id,
        spawn: 0,
        code: ItemCode::new(code),
        ear_name: None,
        ear_owner: None,
        flags: Some(ItemFlags(flags)),
        quality: Some(quality),
        inv_gfx: None,
        quality_row: WireRow::NotDecoded,
        names,
        runeword: None,
        personal_name: None,
        tail,
        compact_gold: TailField::Absent,
        compact_quest_difficulty: TailField::Absent,
        place,
        holder: Holder::Own,
        last_action: ItemAction::PutInContainer,
        last_mode: None,
    }
}

fn normal(id: u32, code: &str, flags: u32, tail: InstanceTail) -> LiveItem {
    item(id, code, flags, ItemQuality::Normal, WireNames::Normal, tail, Place::Bag { x: 0, y: 0 })
}

fn packet(action: ItemAction, id: u32, mode: ItemMode, location: ItemLocation, code: &[u8; 4]) -> ItemPacket {
    let item = ItemBits {
        flags: Some(ItemFlags(ID)),
        format: Some(101),
        mode: Some(mode),
        location: Some(location),
        base: Some(ItemBase::Code(WireCode(*code))),
        stop: Some(ItemStop::Tables),
        ..ItemBits::default()
    };
    ItemPacket { opcode: 0x9c, action, length: 0, component: 0, item_id: id, owner: None, item }
}

fn stored(x: u8, y: u8, page: InvPage) -> ItemLocation {
    ItemLocation::Stored { body_loc: BodyLoc::None, x, y, page: Some(page) }
}

#[test]
fn wire_s2c40_has_no_inventory_authority_across_item_receipts_and_guid_reuse() {
    use d2_gs::d2gs::{Position, WorldEvent, decode_world_typed};
    use d2_gs::d2gs_messages::ServerMessage;
    use d2_items::items::ItemOwner;

    // Authored classic-shaped frame. The mask deliberately omits the independently tested broken-tooltip bit.
    const ITEM: u32 = ME; // A numerical collision with the local player cannot establish an item owner.
    const MASK: u32 = ItemFlags::IDENTIFIED | ItemFlags::DELETED | ItemFlags::REMOVED_FROM_CONTAINER | ItemFlags::IN_STORE;
    let mut world = ClientWorld::new("Sage");
    let mut wire = Wire::new();
    world.apply(&WorldEvent::PlayerAssigned {
        id: ME, class: 1, name: b"Sage".to_vec(), position: Position { x: 180, y: 200 },
    });
    let edit = |wire: &mut Wire, world: &mut ClientWorld, set: u32| {
        let mut frame = [0; 13];
        frame[0] = 0x40;
        frame[1..5].copy_from_slice(&ITEM.to_le_bytes());
        frame[5..9].copy_from_slice(&MASK.to_le_bytes());
        frame[9..].copy_from_slice(&set.to_le_bytes());
        assert!(decode_world_typed(&frame[..12]).unwrap().is_none());
        let (event, length) = decode_world_typed(&frame).unwrap().unwrap();
        assert_eq!(length, 13);
        assert!(matches!(&event, WorldEvent::Message(ServerMessage::ItemFlag(m))
            if (m.item_id, m.flag, m.set) == (ITEM, MASK, set)));
        world.apply(&event);
        wire.session_step(world, &event, &frame, 0);
        assert_eq!(wire.units.item_flags.get(&ITEM), Some(&(MASK, set)));
    };
    let input = |opcode, owner, flags, code: &[u8; 4]| {
        let mut p = packet(ItemAction::PutInContainer, ITEM, ItemMode::Stored, stored(1, 0, InvPage::Inventory), code);
        p.opcode = opcode;
        p.owner = owner;
        p.item.flags = Some(ItemFlags(flags));
        WorldEvent::Item(p)
    };
    let receive_item = |wire: &mut Wire, world: &mut ClientWorld, event: WorldEvent| {
        world.apply(&event);
        wire.session_step(world, &event, &[], 0);
    };
    let remove = |wire: &mut Wire, world: &mut ClientWorld| {
        let bytes = [0x0a, 4, ME as u8, 0, 0, 0];
        let (event, length) = decode_world_typed(&bytes).unwrap().unwrap();
        assert_eq!(length, bytes.len());
        world.apply(&event);
        wire.session_step(world, &event, &bytes, 0);
    };

    edit(&mut wire, &mut world, 0x8000_0000);
    assert!(world.items.get(ITEM).is_none());
    receive_item(&mut wire, &mut world, input(0x9c, None, ID, b"key "));
    let first = world.items.get(ITEM).unwrap().clone();
    assert_eq!((first.holder, first.flags), (Holder::Own, Some(ItemFlags(ID))));
    let unrelated = packet(ItemAction::PutInContainer, 91, ItemMode::Stored, stored(2, 0, InvPage::Inventory), b"key ");
    receive_item(&mut wire, &mut world, WorldEvent::Item(unrelated));
    let other = world.items.get(91).unwrap().clone();
    world.items.take_transitions();
    let revision = world.items.revision();
    for polarity in [0x8000_0000, 0] {
        edit(&mut wire, &mut world, polarity);
        assert_eq!(world.items.get(ITEM), Some(&first));
        assert_eq!(world.items.get(91), Some(&other));
        assert_eq!(world.items.revision(), revision);
        assert!(world.items.take_transitions().is_empty());
    }

    let monster = ItemOwner { unit_type: 1, unit_id: ME };
    let remote_flags = ID & !ItemFlags::IDENTIFIED;
    receive_item(&mut wire, &mut world, input(0x9d, Some(monster), remote_flags, b"key "));
    let remote = world.items.get(ITEM).unwrap().clone();
    assert_eq!(remote.holder, Holder::Unit { unit_type: 1, unit_id: ME });
    assert_eq!(remote.flags, Some(ItemFlags(remote_flags)));
    edit(&mut wire, &mut world, 1);
    assert_eq!(world.items.get(ITEM), Some(&remote));

    remove(&mut wire, &mut world);
    edit(&mut wire, &mut world, 1);
    assert!(world.items.get(ITEM).is_none());
    let local = ItemOwner { unit_type: 0, unit_id: ME };
    let confirmed = ID | ItemFlags::ETHEREAL;
    receive_item(&mut wire, &mut world, input(0x9d, Some(local), confirmed, b"cap "));
    let replacement = world.items.get(ITEM).unwrap().clone();
    assert!(replacement.spawn > first.spawn);
    assert_eq!(replacement.flags, Some(ItemFlags(confirmed)));
    edit(&mut wire, &mut world, 0); // Indistinguishable from a late edit for the earlier instance.
    assert_eq!(world.items.get(ITEM), Some(&replacement));
    receive_item(&mut wire, &mut world, input(0x9c, None, ID, b"cap "));
    let later = world.items.get(ITEM).unwrap();
    assert_eq!((later.spawn, later.flags), (replacement.spawn, Some(ItemFlags(ID))));
    assert_eq!(world.items.get(91), Some(&other));
}

#[test]
fn wire_item_use_classic_precedence_on_the_installed_tables() {
    let (items, books) = installed();
    let catalog = |code: &str| items.entry(&normal(0, code, ID, InstanceTail::Compact)).cloned().unwrap_or_else(|| panic!("{code}"));
    // The installed facts the rules read.
    let (key, gem, axe) = (catalog("key"), catalog("gcv"), catalog("hax"));
    assert_eq!((key.stackable, gem.is_type("sock"), axe.has_inventory), (Some(true), true, Some(true)));
    assert!(axe.max_sockets(30).is_some_and(|m| m >= 2), "{:?}", axe.max_sockets(30));
    assert!(catalog("isc").is_type("scro") && catalog("ibk").is_type("book") && catalog("tbk").is_type("book"));
    // Scrolls and tomes use books.txt row ids as suffixes.
    let row = |code: &str, scroll| books.row(code, scroll);
    assert_eq!((row("tsc", true), row("tbk", false), row("isc", true), row("ibk", false)), (Some(0), Some(0), Some(1), Some(1)));

    let none = Some(books);
    let empty = || tail(1, 0, TailField::Absent, None);
    let pair = |a: &LiveItem, b: &LiveItem| super::pair(&items, none, a, b);
    let send = |w: WireCommand| Decision::Send(w);

    // 1. Stackables: two normal keys stack (0x21) ...
    let (k1, k2) = (normal(10, "key", ID, empty()), normal(11, "key", ID, empty()));
    assert_eq!(pair(&k1, &k2), send(WireCommand::StackItem { cursor: 10, target: Some(11) }));
    // ... not with an ethereal one, another quality, a socketed one, other damage, or an unknown tail.
    assert_eq!(pair(&k1, &normal(11, "key", ID | ItemFlags::ETHEREAL, empty())), Decision::Swap);
    let superior = item(11, "key", ID, ItemQuality::Superior, WireNames::FileIndex { quality: 3, index: 0 }, empty(), Place::Bag { x: 0, y: 0 });
    assert_eq!(pair(&k1, &superior), Decision::Swap);
    assert_eq!(pair(&k1, &normal(11, "key", ID | ItemFlags::SOCKETED, empty())), Decision::Swap);
    let (j1, j2) = (normal(12, "jav", ID, tail(1, 0, TailField::Absent, Some(vec![(159, 6)]))), normal(13, "jav", ID, tail(1, 0, TailField::Absent, Some(vec![(159, 7)]))));
    assert_eq!(pair(&j1, &j2), Decision::Swap);
    assert_eq!(pair(&j1, &normal(13, "jav", ID, tail(1, 0, TailField::Absent, Some(vec![(159, 6)])))), send(WireCommand::StackItem { cursor: 12, target: Some(13) }));
    assert_eq!(pair(&k1, &normal(11, "key", ID, InstanceTail::NotDecoded)), Decision::Swap);
    // Different classes never stack (a key onto the gem falls through to the swap).
    assert_eq!(pair(&k1, &normal(11, "gcv", ID, empty())), Decision::Swap);

    // 2. A gem into a socketed, identified, unbroken hand axe with a free socket (0x28) ...
    let g = normal(20, "gcv", ID, InstanceTail::Compact);
    let socketed = |flags: u32, filled: u8| normal(21, "hax", flags | ItemFlags::SOCKETED, tail(30, filled, TailField::Value(2), None));
    assert_eq!(pair(&g, &socketed(ID, 1)), send(WireCommand::InsertSocket { cursor: 20, item: 21 }));
    // ... not when every socket is filled, unidentified, broken, without the socket flag, or not decoded.
    assert_eq!(pair(&g, &socketed(ID, 2)), Decision::Swap);
    assert_eq!(pair(&g, &socketed(ItemFlags::ITEM, 0)), Decision::Swap);
    assert_eq!(pair(&g, &socketed(ID | ItemFlags::BROKEN, 0)), Decision::Swap);
    assert_eq!(pair(&g, &normal(21, "hax", ID, tail(30, 0, TailField::Absent, None))), Decision::Swap);
    assert_eq!(pair(&g, &normal(21, "hax", ID | ItemFlags::SOCKETED, InstanceTail::NotDecoded)), Decision::Swap);
    // A key is no socket filler.
    assert_eq!(pair(&k1, &socketed(ID, 0)), Decision::Swap);

    // Verify Gem (`gcv`), Rune (`r01`), AND Jewel (`jew`) ALL route to 0x28 InsertSocket
    // on open-socketed items and NEVER swap, while full sockets fall back to Swap.
    let rune = normal(22, "r01", ID, InstanceTail::Compact);
    let jewel = normal(23, "jew", ID, empty());
    assert_eq!(pair(&rune, &socketed(ID, 0)), send(WireCommand::InsertSocket { cursor: 22, item: 21 }));
    assert_eq!(pair(&jewel, &socketed(ID, 1)), send(WireCommand::InsertSocket { cursor: 23, item: 21 }));
    assert_eq!(pair(&rune, &socketed(ID, 2)), Decision::Swap);
    assert_eq!(pair(&jewel, &socketed(ID, 2)), Decision::Swap);

    // 3. A scroll into the tome of its books.txt row (0x29); never into the other tome, never without books.txt.
    let (isc, tsc) = (normal(30, "isc", ID, InstanceTail::Compact), normal(31, "tsc", ID, InstanceTail::Compact));
    let (ibk, tbk) = (normal(32, "ibk", ID, empty()), normal(33, "tbk", ID, empty()));
    assert_eq!(pair(&isc, &ibk), send(WireCommand::ScrollToTome { scroll: 30, tome: 32 }));
    assert_eq!(pair(&tsc, &tbk), send(WireCommand::ScrollToTome { scroll: 31, tome: 33 }));
    assert_eq!(pair(&isc, &tbk), Decision::Swap);
    assert_eq!(pair(&tsc, &ibk), Decision::Swap);
    assert_eq!(super::pair(&items, None, &isc, &ibk), Decision::Swap);
}

#[test]
fn wire_item_use_cube_room_and_the_bag_footprint() {
    let (mut items, books) = installed();
    // The cube (2 x 2) at bag cell (0, 0), a chipped amethyst on the cursor.
    items.apply(&packet(ItemAction::PutInContainer, 40, ItemMode::Stored, stored(0, 0, InvPage::Inventory), b"box "));
    items.apply(&packet(ItemAction::ToCursor, 41, ItemMode::OnCursor, ItemLocation::Stored { body_loc: BodyLoc::None, x: 0, y: 0, page: None }, b"gcv "));
    assert_eq!(items.cursor().map(|c| c.id), Some(41));
    let cube = WireCommand::ItemToCube { item: 41, cube: 40 };
    // The gem's footprint over the cube's cells: 0x2A while the cube has room.
    assert_eq!(decide(&items, Some(books), 41, 1, 1), Decision::Send(cube.clone()));
    // An empty cell is no item use; a stale cursor id neither.
    assert_eq!(decide(&items, Some(books), 41, 5, 2), Decision::Swap);
    assert_eq!(decide(&items, Some(books), 99, 1, 1), Decision::Swap);
    // Fill the 3 x 4 cube grid with 1 x 1 gems: no room, nothing sent.
    for (n, (x, y)) in (0..4u8).flat_map(|y| (0..3u8).map(move |x| (x, y))).enumerate() {
        items.apply(&packet(ItemAction::PutInContainer, 50 + n as u32, ItemMode::Stored, stored(x, y, InvPage::Cube), b"gcv "));
    }
    assert_eq!(decide(&items, Some(books), 41, 0, 0), Decision::CubeFull);
    // One free cell again: room for the 1 x 1 gem.
    items.remove(61);
    assert_eq!(decide(&items, Some(books), 41, 0, 0), Decision::Send(cube));
}

#[test]
fn wire_bag_onto_item_move() {
    let (mut items, books) = installed();
    // Scroll of Town Portal (1x1) at (0, 0), Tome of Town Portal (1x2) at (2, 0), Cube (2x2) at (4, 0),
    // and Chipped Amethyst (1x1) at (0, 2) — all in normal bag with empty server cursor.
    items.apply(&packet(ItemAction::PutInContainer, 100, ItemMode::Stored, stored(0, 0, InvPage::Inventory), b"tsc "));
    items.apply(&packet(ItemAction::PutInContainer, 101, ItemMode::Stored, stored(2, 0, InvPage::Inventory), b"tbk "));
    items.apply(&packet(ItemAction::PutInContainer, 102, ItemMode::Stored, stored(4, 0, InvPage::Inventory), b"box "));
    items.apply(&packet(ItemAction::PutInContainer, 103, ItemMode::Stored, stored(0, 2, InvPage::Inventory), b"gcv "));
    // Clicking the bottom half (2, 1) of the 1x2 Tome with the bag scroll chooses 0x29 ScrollToTome.
    assert_eq!(
        super::decide_bag_move(&items, Some(books), 100, 2, 1),
        Decision::Send(WireCommand::ScrollToTome { scroll: 100, tome: 101 }),
    );
    // Clicking the gem onto any cell of the 2x2 Cube chooses 0x2A ItemToCube.
    assert_eq!(
        super::decide_bag_move(&items, Some(books), 103, 5, 1),
        Decision::Send(WireCommand::ItemToCube { item: 103, cube: 102 }),
    );
    // Clicking onto an empty cell keeps the ordinary bag move planner (Swap).
    assert_eq!(super::decide_bag_move(&items, Some(books), 100, 8, 2), Decision::Swap);
    // Filling the cube makes bag-to-cube refuse locally with CubeFull (no spurious 0x19 pickup).
    for (n, (x, y)) in (0..4u8).flat_map(|y| (0..3u8).map(move |x| (x, y))).enumerate() {
        items.apply(&packet(ItemAction::PutInContainer, 200 + n as u32, ItemMode::Stored, stored(x, y, InvPage::Cube), b"gcv "));
    }
    assert_eq!(super::decide_bag_move(&items, Some(books), 103, 4, 0), Decision::CubeFull);
}

#[test]
fn wire_item_use_throttle_and_taken_cursor() {
    let mut uses = CursorUses::default();
    assert!(uses.ready(7, 1000));
    uses.sent(7, 1000);
    // The same cursor item stays taken; another one waits for the 250 ms throttle.
    assert!(!uses.ready(7, 1100));
    assert!(!uses.ready(8, 1250));
    assert!(uses.ready(8, 1251));
    uses.sent(8, 1251);
    assert!(!uses.ready(8, 1251 + RELEASE_MS - 1));
    assert!(uses.ready(8, 1251 + RELEASE_MS));
}

/// The 0x4C right-click (`transmogrify`): an own bag item with a transmogrify code, no cursor item.
#[test]
fn wire_transmogrify_right_click_on_the_bag() {
    let (mut items, _) = installed();
    let mut codes = crate::wire::transmogrify::TransmogCodes::default();
    codes.add("name	code	Transmogrify
Heart	hrt	1
").unwrap();
    use crate::wire::transmogrify::right_click;
    items.apply(&packet(ItemAction::PutInContainer, 60, ItemMode::Stored, stored(0, 0, InvPage::Inventory), b"hrt "));
    items.apply(&packet(ItemAction::PutInContainer, 61, ItemMode::Stored, stored(2, 0, InvPage::Inventory), b"hp1 "));
    items.apply(&packet(ItemAction::PutInContainer, 62, ItemMode::Stored, stored(0, 0, InvPage::Stash), b"hrt "));
    assert_eq!(right_click(&items, &codes, 60), Some(WireCommand::Transmogrify { item: Some(60) }));
    assert_eq!(right_click(&items, &codes, 61), None, "a potion keeps the 0x20 use");
    assert_eq!(right_click(&items, &codes, 62), None, "the stash page keeps its planner");
    assert_eq!(right_click(&items, &codes, 99), None);
    items.apply(&packet(ItemAction::ToCursor, 63, ItemMode::OnCursor, ItemLocation::Stored { body_loc: BodyLoc::None, x: 0, y: 0, page: None }, b"gcv "));
    assert_eq!(right_click(&items, &codes, 60), None, "a cursor item ends the right-click");
}

/// `quest_scroll`: the Bark Scrolls in the bag open the scroll window; the cursor item and other grids keep the rest.
#[test]
fn wire_quest_scroll_right_click_on_the_bag() {
    let (mut items, _) = installed();
    use crate::wire::quest_scroll::{right_click, ScrollKind};
    items.apply(&packet(ItemAction::PutInContainer, 70, ItemMode::Stored, stored(0, 0, InvPage::Inventory), b"bks "));
    items.apply(&packet(ItemAction::PutInContainer, 71, ItemMode::Stored, stored(2, 0, InvPage::Inventory), b"bkd "));
    items.apply(&packet(ItemAction::PutInContainer, 72, ItemMode::Stored, stored(4, 0, InvPage::Inventory), b"tr1 "));
    items.apply(&packet(ItemAction::PutInContainer, 73, ItemMode::Stored, stored(0, 0, InvPage::Stash), b"bkd "));
    assert_eq!(right_click(&items, 70), Some(ScrollKind::Bark));
    assert_eq!(right_click(&items, 71), Some(ScrollKind::Deciphered));
    assert_eq!(right_click(&items, 72), None, "the Horadric scroll has no right-click window");
    assert_eq!(right_click(&items, 73), None, "the stash page keeps its planner");
    items.apply(&packet(ItemAction::ToCursor, 74, ItemMode::OnCursor, ItemLocation::Stored { body_loc: BodyLoc::None, x: 0, y: 0, page: None }, b"gcv "));
    assert_eq!(right_click(&items, 71), None, "a cursor item ends the right-click");
}

/// The deciphered scroll's 0x3E and the server's 0x50 stone order through the wire (`quest_scroll`).
#[test]
fn wire_quest_scroll_sends_0x3e_and_reads_the_0x50_order() {
    let (mut items, _) = installed();
    use crate::wire::quest_scroll::ScrollKind;
    items.apply(&packet(ItemAction::PutInContainer, 70, ItemMode::Stored, stored(0, 0, InvPage::Inventory), b"bks "));
    items.apply(&packet(ItemAction::PutInContainer, 71, ItemMode::Stored, stored(2, 0, InvPage::Inventory), b"bkd "));
    let mut world = crate::world::ClientWorld::new("Me");
    world.items = items;
    let mut wire = crate::wire::Wire::new();
    // The Bark Scroll opens the window and sends nothing.
    assert!(matches!(wire.quest_scroll_use(&world, 70), Some(None)));
    assert_eq!(wire.publish().quest_scroll.open, Some(ScrollKind::Bark));
    assert!(matches!(wire.quest_scroll_use(&world, 70), Some(None)), "a second right-click closes it");
    assert!(wire.publish().quest_scroll.open.is_none());
    // The deciphered one asks the server with its id.
    let Some(Some(Ok(message))) = wire.quest_scroll_use(&world, 71) else { panic!("0x3E expected") };
    assert_eq!(message.encode(), [0x3E, 71, 0, 0, 0]);
    assert!(wire.publish().quest_scroll.waiting);
    // Packet 0x50 for quest 4 has five u16 stones and a u16 pad.
    let facts = crate::wire::Facts { world: &world, now_ms: 0 };
    let frame = [0x50, 4, 0, 3, 0, 1, 0, 4, 0, 0, 0, 2, 0, 0, 0];
    wire.on_frame(&frame, &facts);
    let view = wire.publish();
    assert_eq!(view.quest_scroll.shown_order(), Some(&[3, 1, 4, 0, 2, 0]));
    assert_eq!(wire.command(&WireCommand::CloseScroll, &world), Err(crate::wire::commands::Refusal::Local));
    assert!(wire.publish().quest_scroll.open.is_none());
    // Not a known item: no 0x3E.
    assert!(wire.quest_scroll_use(&world, 99).is_none());
}

// Two ordered operations share the same six-byte body.
const OWNER_CLEAR: [u8; 6] = [0x42, 0, 1, 0, 0, 0];
const MERC_TO_HAND: &str = "9c121b001d000000100080006530023016060782b1f0000606ff01";
const MERC_EQUIP: &str = "9d0620001e0000000101000000110080006524023016060782b1f0000606ff01";

fn replay_hex(hex: &str) -> Vec<u8> {
    hex.as_bytes().chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

struct CursorReplay {
    world: ClientWorld,
    inventory: crate::inventory_actions::InventoryActions,
    wire: Wire,
}

impl CursorReplay {
    fn new() -> Self {
        let mut replay = Self {
            world: ClientWorld::new("Sage"),
            inventory: crate::inventory_actions::InventoryActions::new(),
            wire: Wire::new(),
        };
        replay.assign(ME);
        replay
    }

    fn assign(&mut self, id: u32) {
        use d2_gs::d2gs::{Position, WorldEvent};
        self.apply(&WorldEvent::PlayerAssigned {
            id, class: 1, name: b"Sage".to_vec(), position: Position { x: 180, y: 200 },
        }, &[]);
        assert_eq!(self.world.player_id, Some(id));
        self.inventory.set_player(id);
    }

    fn event(&mut self, bytes: &[u8]) -> d2_gs::d2gs::WorldEvent {
        let (event, size) = d2_gs::d2gs::decode_world_typed(bytes).unwrap().unwrap();
        assert_eq!(size, bytes.len());
        self.apply(&event, bytes);
        event
    }

    fn apply(&mut self, event: &d2_gs::d2gs::WorldEvent, raw: &[u8]) {
        use d2_gs::{d2gs::WorldEvent, monsters::MonsterPacket};
        // Keep the ordinary order. World mutation first, guard projection second, Wire facts last.
        self.world.apply(event);
        let step = match event {
            WorldEvent::Monster(MonsterPacket::Removed { unit }) if unit.unit_type == 4 => {
                self.inventory.on_item_removed(unit.id.0, &self.world.items, 0)
            }
            _ => self.inventory.on_world_event(event, &self.world.items, 0),
        };
        assert!(step.send.is_none() && step.report.is_none());
        self.wire.on_world(event, raw, &crate::wire::Facts { world: &self.world, now_ms: 0 });
    }

    fn assert_hand(&mut self, expected: Option<(u32, u32)>) {
        use d2_gs::item_commands::{Cursor, ItemGuid};
        assert_eq!(self.world.items.cursor().map(|item| (item.id, item.spawn)), expected);
        let cursor = self.inventory.cursor();
        assert_eq!(cursor, expected.map_or(Cursor::Empty, |(id, _)| Cursor::Holding(ItemGuid(id))));
        assert_eq!(self.world.items.confirmed_cursor_view(cursor).map(|view| view.id), expected.map(|(id, _)| id));
    }
}

#[test]
fn wire_s2c42_retained_stack_receipt_only_names_owner_and_destination() {
    use d2_gs::d2gs::WorldEvent;
    use d2_gs::d2gs_messages::{ClientMessage, ServerMessage};
    use d2_gs::item_commands::{ItemGuid, STAT_QUANTITY, UseReply};

    let request = ClientMessage::decode(&replay_hex("21190000001a000000")).unwrap();
    assert!(matches!(request, ClientMessage::StackItem(m) if m.cursor_item_id == 25 && m.item_id == 26));
    let mut replay = CursorReplay::new();
    // Both keys start in the bag. No 0x9C or 0x9D puts key 25 in hand before 0x21.
    replay.event(&replay_hex("9c041810190000001000800065000eb256960782b160e03f"));
    replay.event(&replay_hex("9c0418101a00000010008000650010b256960782b140e03f"));
    replay.assert_hand(None);
    let stat = replay.event(&replay_hex("3e07341aa10000"));
    assert!(matches!(stat, WorldEvent::ItemUse(UseReply::Stat(s))
        if s.item == ItemGuid(26) && s.stat == STAT_QUANTITY && s.value == 10));
    let revision = replay.world.items.revision();
    let event = replay.event(&OWNER_CLEAR);
    assert!(matches!(event, WorldEvent::Message(ServerMessage::ClearCursor(m)) if m.unit_type == 0 && m.unit_id == ME));
    assert_eq!(replay.wire.units.cursor_cleared, Some((0, ME)));
    assert_eq!(replay.world.items.revision(), revision);
    let target = replay.event(&replay_hex("9c0a18101a00000010008000650010b256960782b1a0e03f"));
    assert!(matches!(target, WorldEvent::Item(p) if p.item_id == 26));
    assert!(replay.world.items.get(25).is_some());
    replay.assert_hand(None);
}

#[test]
fn wire_s2c42_merc_result_retains_typed_owners_and_independent_equip() {
    use d2_gs::d2gs::WorldEvent;
    use d2_gs::d2gs_messages::ClientMessage;

    let request = ClientMessage::decode(&[0x61, 1, 0]).unwrap();
    assert!(matches!(request, ClientMessage::DropPickupMercItem(m) if m.body_loc == 1));
    let mut replay = CursorReplay::new();
    replay.event(&replay_hex(MERC_TO_HAND));
    replay.assert_hand(Some((29, 1)));
    replay.event(&OWNER_CLEAR);
    // The following equip names new item 30, recipient monster 1. Its GUID is not the former cursor item 29.
    let event = replay.event(&replay_hex(MERC_EQUIP));
    assert!(matches!(event, WorldEvent::Item(p)
        if p.item_id == 30 && p.owner.is_some_and(|o| o.unit_type == 1 && o.unit_id == ME)));
    assert_eq!(replay.world.items.get(30).unwrap().holder, Holder::Unit { unit_type: 1, unit_id: ME });
    replay.assert_hand(Some((29, 1)));
}

#[test]
fn wire_s2c42_late_foreign_or_reused_owner_clear_cannot_retire_current_hand() {
    use d2_gs::d2gs::WorldEvent;
    use d2_items::items::ItemOwner;

    let mut replay = CursorReplay::new();
    replay.apply(&WorldEvent::Item(packet(
        ItemAction::PutInContainer, 91, ItemMode::Stored, stored(1, 1, InvPage::Inventory), b"key ",
    )), &[]);
    let unrelated = replay.world.items.get(91).unwrap().clone();
    let hold = replay_hex(MERC_TO_HAND);
    replay.event(&hold);
    replay.assert_hand(Some((29, 1)));
    replay.event(&[0x0a, 4, 29, 0, 0, 0]);
    replay.assert_hand(None);
    replay.event(&hold); // Same item GUID, fresh generation after the named removal.
    replay.assert_hand(Some((29, 2)));
    let revision = replay.world.items.revision();
    for frame in [[0x42, 1, 1, 0, 0, 0], [0x42, 0, 7, 0, 0, 0], OWNER_CLEAR, OWNER_CLEAR] {
        replay.event(&frame);
        replay.assert_hand(Some((29, 2)));
        assert_eq!(replay.world.items.revision(), revision);
    }
    // The authored 0x9D destination names this item and its matching local owner.
    let mut placed = packet(ItemAction::PutInContainer, 29, ItemMode::Stored, stored(2, 1, InvPage::Inventory), b"cap ");
    placed.opcode = 0x9d;
    placed.owner = Some(ItemOwner { unit_type: 0, unit_id: ME });
    replay.apply(&WorldEvent::Item(placed), &[]);
    replay.assert_hand(None);
    assert_eq!(replay.world.items.get(29).unwrap().place, Place::Bag { x: 2, y: 1 });
    replay.event(&OWNER_CLEAR);
    assert_eq!(replay.world.items.get(91), Some(&unrelated));
    assert_eq!(replay.world.items.get(29).unwrap().spawn, 2);
}

/// Each onto-item send waits for its outcome on the confirmed items; a silent
/// refusal ends the wait after [`RELEASE_MS`]. Other item requests wait meanwhile.
#[test]
fn clientitems_onto_item_outcomes_follow_the_confirmed_items() {
    use d2_items::items::ItemOwner;
    let cursor_at = |items: &mut LiveItems, id: u32, code: &[u8; 4]| {
        items.apply(&packet(ItemAction::ToCursor, id, ItemMode::OnCursor,
            ItemLocation::Stored { body_loc: BodyLoc::None, x: 0, y: 0, page: None }, code));
    };
    let base = || {
        let mut items = LiveItems::new(None);
        items.set_player(ME);
        items.apply(&packet(ItemAction::PutInContainer, 20, ItemMode::Stored, stored(0, 0, InvPage::Inventory), b"ssd "));
        items.apply(&packet(ItemAction::PutInContainer, 21, ItemMode::Stored, stored(3, 0, InvPage::Inventory), b"ibk "));
        items.apply(&packet(ItemAction::PutInContainer, 22, ItemMode::Stored, stored(5, 0, InvPage::Inventory), b"box "));
        items
    };
    let t0 = 5_000;
    // 0x28: the gem becomes a socket child of the target.
    let mut items = base();
    cursor_at(&mut items, 30, b"gcv ");
    let mut uses = CursorUses::default();
    uses.sent_command(&WireCommand::InsertSocket { cursor: 30, item: 20 }, t0);
    assert!(uses.waiting(t0 + 1));
    assert_eq!(uses.observe(&items, t0 + 10), None, "still on the cursor");
    let mut socketed = packet(ItemAction::ItemInSocket, 30, ItemMode::Socketed, stored(0, 0, InvPage::Inventory), b"gcv ");
    socketed.opcode = 0x9d;
    socketed.owner = Some(ItemOwner { unit_type: 4, unit_id: 20 });
    items.apply(&socketed);
    assert_eq!(uses.observe(&items, t0 + 20), Some(OntoOutcome::Confirmed { opcode: 0x28, item: 30 }));
    assert!(!uses.waiting(t0 + 21));
    assert_eq!(uses.observe(&items, t0 + 30), None, "once");
    // 0x29: the scroll is removed while the tome stays.
    let mut items = base();
    cursor_at(&mut items, 31, b"isc ");
    uses = CursorUses::default();
    uses.sent_command(&WireCommand::ScrollToTome { scroll: 31, tome: 21 }, t0);
    items.remove(31);
    assert_eq!(uses.observe(&items, t0 + 20), Some(OntoOutcome::Confirmed { opcode: 0x29, item: 31 }));
    // 0x2A: the item lands on the cube page.
    let mut items = base();
    cursor_at(&mut items, 32, b"gcv ");
    uses = CursorUses::default();
    uses.sent_command(&WireCommand::ItemToCube { item: 32, cube: 22 }, t0);
    items.apply(&packet(ItemAction::PutInContainer, 32, ItemMode::Stored, stored(0, 0, InvPage::Cube), b"gcv "));
    assert_eq!(uses.observe(&items, t0 + 20), Some(OntoOutcome::Confirmed { opcode: 0x2A, item: 32 }));
    // A different place (the bag) is not the cube.
    let mut items = base();
    cursor_at(&mut items, 33, b"gcv ");
    uses = CursorUses::default();
    uses.sent_command(&WireCommand::ItemToCube { item: 33, cube: 22 }, t0);
    items.apply(&packet(ItemAction::PutInContainer, 33, ItemMode::Stored, stored(8, 3, InvPage::Inventory), b"gcv "));
    assert_eq!(uses.observe(&items, t0 + 20), Some(OntoOutcome::Moved { opcode: 0x2A, item: 33 }));
    // The silent refusal: still on the cursor after RELEASE_MS; the next click may send again.
    let mut items = base();
    cursor_at(&mut items, 34, b"gcv ");
    uses = CursorUses::default();
    uses.sent_command(&WireCommand::InsertSocket { cursor: 34, item: 20 }, t0);
    assert!(!uses.ready(34, t0 + 500));
    assert_eq!(uses.observe(&items, t0 + RELEASE_MS - 1), None);
    assert!(!uses.waiting(t0 + RELEASE_MS));
    assert_eq!(uses.observe(&items, t0 + RELEASE_MS), Some(OntoOutcome::Unanswered { opcode: 0x28, item: 34 }));
    assert!(uses.ready(34, t0 + RELEASE_MS));
    // A swap or other command records nothing.
    uses = CursorUses::default();
    uses.sent_command(&WireCommand::Transmogrify { item: Some(20) }, t0);
    assert!(!uses.waiting(t0));
}

#[test]
fn socketing_safety_guards_modifiers_containers_and_sound_timing() {
    assert!(socket_modifiers_safe(false, false));
    assert!(!socket_modifiers_safe(true, false), "Ctrl held must block accidental socketing");
    assert!(!socket_modifiers_safe(false, true), "Shift held must block accidental socketing");
    assert!(!socket_modifiers_safe(true, true), "Ctrl+Shift held must block accidental socketing");

    assert!(socket_target_container_allowed(Place::Bag { x: 0, y: 0 }));
    for disallowed in [
        Place::Stash { x: 0, y: 0 },
        Place::Cube { x: 0, y: 0 },
        Place::Equipped(1),
        Place::Belt(0),
        Place::Trade { x: 0, y: 0 },
        Place::TradeOffer { x: 0, y: 0 },
        Place::Shop { x: 0, y: 0 },
        Place::Ground { x: 10, y: 10 },
        Place::Socket { parent: 99 },
        Place::Cursor,
        Place::Unplaced,
    ] {
        assert!(!socket_target_container_allowed(disallowed), "{disallowed:?} must disallow bag socketing");
    }

    assert!(socket_allowed_in_stash_tab(d2r_ui::stash_tabs::PERSONAL));
    assert!(!socket_allowed_in_stash_tab(d2r_ui::stash_tabs::SHARED));
    for advanced_tab in 2..=4 {
        assert!(!socket_allowed_in_stash_tab(advanced_tab), "advanced tab {advanced_tab} disallows socketing");
    }

    // 0x28 defers sound until server confirmation (`OntoOutcome::Confirmed { opcode: 0x28, .. }`).
    assert!(!play_sound_on_send(0x28));
    for immediate in [0x21, 0x29, 0x2A] {
        assert!(play_sound_on_send(immediate), "opcode {immediate:#04x} keeps send-time cue");
    }
}

#[test]
fn wire_item_use_socketing_rejects_modifiers_unidentified_jewel_runeword_and_non_bag() {
    let (items, books) = installed();
    let gem = normal(20, "gcv", ID, InstanceTail::Compact);
    let rune = normal(22, "r01", ID, InstanceTail::Compact);
    let unid_jewel = item(24, "jew", ItemFlags::ITEM, ItemQuality::Magic, WireNames::NotSent, tail(30, 0, TailField::Absent, None), Place::Bag { x: 0, y: 0 });
    let id_jewel = normal(25, "jew", ID, tail(30, 0, TailField::Absent, None));
    let open_axe = normal(21, "hax", ID | ItemFlags::SOCKETED, tail(30, 0, TailField::Value(2), None));

    // Normal click sockets gem, rune, and identified jewel.
    assert_eq!(
        pair_with_modifiers(&items, Some(books), &gem, &open_axe, false, false),
        Decision::Send(WireCommand::InsertSocket { cursor: 20, item: 21 }),
    );
    assert_eq!(
        pair_with_modifiers(&items, Some(books), &rune, &open_axe, false, false),
        Decision::Send(WireCommand::InsertSocket { cursor: 22, item: 21 }),
    );
    assert_eq!(
        pair_with_modifiers(&items, Some(books), &id_jewel, &open_axe, false, false),
        Decision::Send(WireCommand::InsertSocket { cursor: 25, item: 21 }),
    );

    // Holding Shift or Ctrl refuses socketing so accidental modifier clicks never ruin a base.
    for (ctrl, shift) in [(true, false), (false, true), (true, true)] {
        assert_eq!(pair_with_modifiers(&items, Some(books), &gem, &open_axe, ctrl, shift), Decision::Swap);
        assert_eq!(pair_with_modifiers(&items, Some(books), &rune, &open_axe, ctrl, shift), Decision::Swap);
        assert_eq!(pair_with_modifiers(&items, Some(books), &id_jewel, &open_axe, ctrl, shift), Decision::Swap);
    }

    // Unidentified jewels cannot be socketed.
    assert_eq!(pair_with_modifiers(&items, Some(books), &unid_jewel, &open_axe, false, false), Decision::Swap);

    // Disallowed target containers (Stash, Cube, Equipped, Ground) and completed Runewords cannot be socketed.
    for place in [Place::Stash { x: 0, y: 0 }, Place::Cube { x: 0, y: 0 }, Place::Equipped(4), Place::Ground { x: 1, y: 1 }] {
        let mut moved = open_axe.clone();
        moved.place = place;
        assert_eq!(pair_with_modifiers(&items, Some(books), &rune, &moved, false, false), Decision::Swap, "{place:?}");
    }
    let rw_axe = normal(26, "hax", ID | ItemFlags::SOCKETED | ItemFlags::RUNEWORD, tail(30, 0, TailField::Value(2), None));
    assert_eq!(pair_with_modifiers(&items, Some(books), &rune, &rw_axe, false, false), Decision::Swap);
}
