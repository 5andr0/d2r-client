//! Horadric Cube moves (`crate::cube_actions`)
//! driven through the real item sequencer (`InventoryActions::on_cube_move` / `on_cube_cursor_place`) and fed to
//! `ItemSounds` in play.rs order:
//! - every item packet: `ClientWorld::apply`, then `server_item_live`, then the sequencer's step;
//! - every step: `completed(cue)`, `cancel` on a failed report, `sent(command)`;
//! - a 0x2C event: `unit_event`, including the server's Transmute cue.
//!
//! The cube needs no sound code of its own. Its plans are the ordinary item commands (0x19 / 0x1C pick-up, 0x18 on
//! page 3, 0x1F), and the sequencer's cues and `ItemSounds` are page-agnostic.
//!
//! Synthetic 1.14d item packets and a small catalog use the
//! installed sizes (`hax` 1 x 3, `cap` 2 x 2, `box` 2 x 2). Authored sounds.txt rows and WAVE play on a real mixer,
//! not game data. The drop sound names are authored, not installed. The installed path is the existing item
//! tables check.

use super::*;
use crate::cube_actions::{CubeButtons, TransmuteEnd, open_page};
use crate::inventory_actions::{Ended, InventoryActions, Rejected, Step};
use d2r_assets::item_catalog::{ARMOR, CatalogFiles, ITEMS_JSON, ItemCatalog, MISC, STRING_FILES, WEAPONS};
use d2r_audio::items::ItemTables;
use d2r_audio::tables::{Bank, Tsv};
use d2r_ui::horadric_cube_panel::{CubeMove, CubePlace, SERVER_GRID};
use d2_gs::cube_commands::{CONFIRM_TIMEOUT_MS as TRANSMUTE_TIMEOUT_MS, CubeCommand};
use d2_gs::d2gs::{Position, WorldEvent};
use d2_gs::ui_commands::ServerUiPacket;
use d2_gs::item_commands::{CONFIRM_TIMEOUT_MS, EVENT_CANT_DO_THAT, ItemGuid};
use d2_items::items::{
    BodyLoc as WireLoc, InvPage, ItemAction, ItemBits, ItemCode as WireCode, ItemFlags, ItemLocation, ItemOwner, ItemStop,
};
use std::sync::Arc;

const ME: u32 = 1;
const AXE: u32 = 10; // hax 1 x 3, cube 0,0
const CAP: u32 = 11; // cap 2 x 2, bag 0,0
const BOX: u32 = 14; // the Horadric Cube, bag 4,0
const SECOND: u32 = 15; // a second axe, bag 8,0
const OUTPUT: u32 = 16; // the transmuted item

struct Files(HashMap<&'static str, String>);

impl CatalogFiles for Files {
    fn read(&self, rel: &str) -> Result<Vec<u8>, String> {
        self.0.get(rel).map(|s| s.as_bytes().to_vec()).ok_or_else(|| format!("{rel}: not found"))
    }
    fn contains(&self, _: &str) -> bool {
        false
    }
}

fn catalog() -> Arc<ItemCatalog> {
    let mut f = HashMap::new();
    f.insert(WEAPONS, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\nHand Axe\taxe\thax\thax\t1\t3\tinvhax\n".to_owned());
    f.insert(ARMOR, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\nCap\thelm\tcap\tcap\t2\t2\tinvcap\n".to_owned());
    f.insert(MISC, "name\ttype\tcode\tnamestr\tinvwidth\tinvheight\tinvfile\tuseable\nHoradric Cube\tbox\tbox\tbox\t2\t2\tinvbox\t1\nHealing Potion\tpoti\thp1\thp1\t1\t1\tinvhp1\t1\n".to_owned());
    f.insert(ITEMS_JSON, "[]".to_owned());
    f.insert(STRING_FILES[0], r#"[{"Key":"hax","enUS":"Hand Axe"},{"Key":"cap","enUS":"Cap"},{"Key":"box","enUS":"Horadric Cube"}]"#.to_owned());
    Arc::new(ItemCatalog::load(&Files(f), "enUS"))
}

fn item(opcode: u8, action: ItemAction, id: u32, code: &[u8; 4], mode: ItemMode, at: ItemLocation) -> ItemPacket {
    let bits = ItemBits {
        flags: Some(ItemFlags(ItemFlags::IDENTIFIED | ItemFlags::ITEM)),
        format: Some(101),
        mode: Some(mode),
        location: Some(at),
        base: Some(ItemBase::Code(WireCode(*code))),
        stop: Some(ItemStop::Tables),
        ..ItemBits::default()
    };
    let owner = (opcode == 0x9d).then_some(ItemOwner { unit_type: 0, unit_id: ME });
    ItemPacket { opcode, action, length: 0, component: 0, item_id: id, owner, item: bits }
}
fn stored(x: u8, y: u8, page: InvPage) -> ItemLocation {
    ItemLocation::Stored { body_loc: WireLoc::None, x, y, page: Some(page) }
}
fn lifted(id: u32, code: &[u8; 4], from: ItemLocation) -> ItemPacket {
    item(0x9d, ItemAction::RemoveFromContainer, id, code, ItemMode::OnCursor, from)
}
fn put(id: u32, code: &[u8; 4], at: ItemLocation) -> ItemPacket {
    item(0x9c, ItemAction::PutInContainer, id, code, ItemMode::Stored, at)
}

/// play.rs's pieces for an item move: item state, the sequencer and the item sounds.
struct Game {
    items: LiveItems,
    actions: InventoryActions,
    sounds: ItemSounds,
    mixer: Shared,
}

impl Game {
    fn new() -> Self {
        let tsv = |t: &str| Tsv::parse(t.replace('|', "\t").as_bytes());
        let cols = "name|code|dropsound|dropsfxframe|usesound|useable";
        let w = tsv(&format!("{cols}\nHand Axe|hax|item_axe_auth|0||0"));
        let a = tsv(&format!("{cols}\nCap|cap|item_cap_auth|0||0"));
        let m = tsv(&format!("{cols}\nHoradric Cube|box|item_box_auth|0||1"));
        let u = tsv("index|*ID|code|dropsound|dropsfxframe|usesound");
        let tables = ItemTables::from_tables(&w, &a, &m, &u, &u).unwrap();
        let head = "Sound|*Index|Redirect|Channel|FileName|IsMusic|Volume Min|Volume Max|Pitch Min|Pitch Max|Group Size|Group Weight|Loop|Fade In|Fade Out|Stream|Is2D|Priority";
        let rows = [
            "item_pickup|0||sfx/ui|item\\pickup.wav|0|255|255|0|0|0|0|0|0|0|0|1|10",
            "item_axe_auth|1||sfx/ui|item\\axe.wav|0|255|255|0|0|0|0|0|0|0|0|1|10",
            "item_cap_auth|2||sfx/ui|item\\cap.wav|0|255|255|0|0|0|0|0|0|0|0|1|10",
            "item_box_auth|3||sfx/ui|item\\box.wav|0|255|255|0|0|0|0|0|0|0|0|1|10",
            "amazon_impossible_1|4||sfx/ui|item\\voice.wav|0|255|255|0|0|0|0|0|0|0|0|0|10",
            "cursor_convert_item|5||sfx/ui|item/convert.wav|0|255|255|0|0|0|0|0|0|0|0|1|10",
        ];
        let channels = serde_json::json!({"channels": [{"id": "sfx", "volume": 1.0, "parentid": ""}, {"id": "sfx/ui", "volume": 0.5, "parentid": "sfx"}]});
        let bank = Bank::from_tables(&tsv(&format!("{head}\n{}", rows.join("\n"))), &channels).unwrap();
        let wave = || {
            let frames = 2000u32;
            let mut out = Vec::new();
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&(36 + frames * 4).to_le_bytes());
            out.extend_from_slice(b"WAVEfmt ");
            for v in [16u32, 0x0002_0001, 44100, 176400, 0x0010_0004] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(b"data");
            out.extend_from_slice(&(frames * 4).to_le_bytes());
            for i in 0..frames {
                let v = ((i % 64) as i16 - 32) * 512;
                out.extend_from_slice(&v.to_le_bytes());
                out.extend_from_slice(&v.to_le_bytes());
            }
            out
        };
        let read: Reader = Box::new(move |_: &str| Ok(wave()));
        let mixer: Shared = Arc::new(std::sync::Mutex::new(Mixer::new(48000, [16, 16])));
        let mut player = ItemPlayer::from_parts(tables, bank, read, Some(mixer.clone()));
        player.gate.go_live();
        let sounds = ItemSounds { player: Some(player), mixer: Some(mixer.clone()), ..ItemSounds::silent("test") };
        let mut items = LiveItems::new(Some(catalog()));
        items.set_player(ME);
        items.set_bag_size([10, 4]);
        let mut actions = InventoryActions::new();
        actions.set_player(ME);
        let mut g = Game { items, actions, sounds, mixer };
        g.server(put(AXE, b"hax ", stored(0, 0, InvPage::Cube)));
        g.server(put(CAP, b"cap ", stored(0, 0, InvPage::Inventory)));
        g.server(put(BOX, b"box ", stored(4, 0, InvPage::Inventory)));
        g.server(put(SECOND, b"hax ", stored(8, 0, InvPage::Inventory)));
        // the server's cube open (0x77 21, CubeSession): play.rs `sync_stash_page`
        g.actions.set_open_page(open_page(false, true));
        g.take();
        g
    }
    /// play.rs `handle` without a session (every send succeeds).
    fn handle(&mut self, step: Step) {
        self.sounds.completed(step.cue);
        if step.report.is_some_and(|r| matches!(r.ended, Ended::Failed { .. })) {
            self.sounds.cancel();
        }
        if let Some(command) = step.send {
            self.sounds.sent(&command, &self.items);
        }
    }
    /// play.rs `on_event` for an item packet.
    fn server(&mut self, p: ItemPacket) {
        self.items.apply(&p);
        self.sounds.server_item_live(&p, &self.items);
        let step = self.actions.on_world_event(&WorldEvent::Item(p), &self.items, 0);
        self.handle(step);
    }
    fn request(&mut self, m: CubeMove) -> Result<(), Rejected> {
        let step = self.actions.on_cube_move(m, &self.items, SERVER_GRID, 0, &|_| Ok(()))?;
        self.handle(step);
        Ok(())
    }
    fn cursor_place(&mut self, item_id: u32, column: u8, row: u8) -> Result<(), Rejected> {
        let step = self.actions.on_cube_cursor_place(item_id, column, row, &self.items, SERVER_GRID, 0)?;
        self.handle(step);
        Ok(())
    }
    fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.sounds.started)
    }
}

const fn cube(column: u8, row: u8) -> CubePlace {
    CubePlace::Cube { column, row }
}
const fn bag(column: u8, row: u8) -> CubePlace {
    CubePlace::Inventory(crate::presentation::Location::Bag { column, row })
}
fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

/// Cube placement, retrieval, cursor place and swap, each with one confirmation cue and no echo replay. Planner
/// rejections send nothing and play nothing. A refused or timed-out cube place plays its refusal once (silent from
/// the sequencer; the server's 0x2C 0x13 voice line, gated) and one drop sound for the restore.
/// Cube open settles its silent use before the first placement, which then uses the normal item cue.
/// Transmute success uses the server's 2D cue. Dispatch, result items and a recipe timeout are silent.
#[test]
fn item_sounds_cube_operations() {
    let mut g = Game::new();

    // Close the fixture's pre-opened page and drive an actual open reply through the item sequencer.
    g.actions.set_open_page(None);
    let confirm = ServerUiPacket::parse(&[0x77, d2_gs::cube_commands::UPDATEUI_OPENCUBE])
        .map(|(packet, _)| WorldEvent::Ui(packet)).unwrap();
    let at = Some(Position { x: 100, y: 100 });
    const POTION: u32 = 17;
    g.server(put(POTION, b"hp1 ", stored(0, 3, InvPage::Inventory)));
    let step = g.actions.on_action(&crate::presentation::Action::UseItem(POTION), &g.items, at, 0, &|_| Ok(())).unwrap();
    g.handle(step);
    assert_eq!(g.actions.on_world_event(&confirm, &g.items, 1), Step::default());
    assert!(g.actions.busy(), "the Cube reply cannot complete a different item use");
    let step = g.actions.send_failed();
    g.handle(step);

    let step = g.actions.on_action(&crate::presentation::Action::UseItem(BOX), &g.items, at, 2, &|_| Ok(())).unwrap();
    assert!(matches!(step.send, Some(ItemCommand::UseStoredItem { item, .. }) if item.0 == BOX));
    g.handle(step);
    assert!(g.actions.busy() && g.take().is_empty(), "useable Cube has no installed use cue");
    let step = g.actions.on_world_event(&confirm, &g.items, 3);
    assert_eq!(step.report.map(|r| r.ended), Some(Ended::Done));
    g.handle(step);
    g.actions.set_open_page(open_page(false, true));
    assert!(!g.actions.busy() && g.sounds.pending.is_none() && g.take().is_empty());

    // placement: bag cap -> cube 1,0 (0x19, then 0x18 page 3): item_pickup on the lift, the cap's drop sound on
    // the place, nothing at dispatch
    g.request(CubeMove { item_id: CAP, from: bag(0, 0), to: cube(1, 0) }).unwrap();
    assert!(g.take().is_empty(), "nothing at dispatch");
    assert_eq!(g.actions.on_world_event(&confirm, &g.items, 4), Step::default());
    let late = WorldEvent::ItemUse(d2_gs::item_commands::UseReply::Done(ItemGuid(BOX)));
    assert_eq!(g.actions.on_world_event(&late, &g.items, 5), Step::default());
    assert!(g.actions.busy(), "a repeated Cube-open packet or late use reply cannot complete the move");
    g.server(lifted(CAP, b"cap ", stored(0, 0, InvPage::Inventory)));
    assert_eq!(g.take(), names(&["item_pickup"]));
    g.server(put(CAP, b"cap ", stored(1, 0, InvPage::Cube)));
    assert_eq!(g.take(), names(&["item_cap_auth"]), "the place cue once");
    g.server(put(CAP, b"cap ", stored(1, 0, InvPage::Cube)));
    assert!(g.take().is_empty() && g.sounds.pending.is_none(), "a repeated packet adds nothing");

    // retrieval: cube axe -> bag 6,0 (0x19, then 0x18 page 0)
    g.request(CubeMove { item_id: AXE, from: cube(0, 0), to: bag(6, 0) }).unwrap();
    g.server(lifted(AXE, b"hax ", stored(0, 0, InvPage::Cube)));
    g.server(put(AXE, b"hax ", stored(6, 0, InvPage::Inventory)));
    assert_eq!(g.take(), names(&["item_pickup", "item_axe_auth"]));

    // planner and gate rejections: nothing sent, nothing played
    assert!(matches!(g.request(CubeMove { item_id: BOX, from: bag(4, 0), to: cube(0, 2) }), Err(Rejected::Cube(_))), "the cube itself");
    assert!(matches!(g.request(CubeMove { item_id: SECOND, from: bag(8, 0), to: cube(1, 0) }), Err(Rejected::Cube(_))), "overlaps the cap");
    assert!(g.take().is_empty() && !g.actions.busy() && g.sounds.pending.is_none());

    // the axe back into the cube (bag -> cube 0,0): the same two cues
    g.request(CubeMove { item_id: AXE, from: bag(6, 0), to: cube(0, 0) }).unwrap();
    g.server(lifted(AXE, b"hax ", stored(6, 0, InvPage::Inventory)));
    g.server(put(AXE, b"hax ", stored(0, 0, InvPage::Cube)));
    assert_eq!(g.take(), names(&["item_pickup", "item_axe_auth"]));
    // the second axe on the server cursor (a bag pick-up answered outside this fixture; the lift itself is the
    // inventory path)
    g.server(lifted(SECOND, b"hax ", stored(8, 0, InvPage::Inventory)));
    g.take();
    // over the cap only: one 0x1F, both SWAPINCONTAINER packets; one drop sound for the placed axe, the cap that
    // comes to the cursor is silent
    g.cursor_place(SECOND, 1, 1).unwrap();
    assert!(g.take().is_empty(), "no cue before the answer");
    g.server(item(0x9c, ItemAction::SwapInContainer, CAP, b"cap ", ItemMode::OnCursor, stored(1, 0, InvPage::Cube)));
    g.server(item(0x9c, ItemAction::SwapInContainer, SECOND, b"hax ", ItemMode::Stored, stored(1, 1, InvPage::Cube)));
    assert_eq!(g.take(), names(&["item_axe_auth"]), "one cue for the swap");
    // the cap now on the cursor over both axes: refused locally (a failed 0x1F aborts the client), silent
    assert!(matches!(g.cursor_place(CAP, 0, 2), Err(Rejected::Cube(_))));
    assert!(g.take().is_empty() && !g.actions.busy(), "an overlapping cursor place is refused locally");
    // a cube move while the cursor holds the cap: refused locally, silent
    assert!(matches!(g.request(CubeMove { item_id: AXE, from: cube(0, 0), to: bag(6, 0) }), Err(Rejected::Cube(_))));
    assert!(g.take().is_empty());

    // the server cursor item into a free cube cell: one 0x18 page 3, one cue, nothing at dispatch
    let mut g = Game::new();
    g.server(lifted(CAP, b"cap ", stored(0, 0, InvPage::Inventory)));
    g.take();
    g.cursor_place(CAP, 1, 0).unwrap();
    assert!(g.take().is_empty(), "no cue before the answer");
    g.server(put(CAP, b"cap ", stored(1, 0, InvPage::Cube)));
    assert_eq!(g.take(), names(&["item_cap_auth"]));
    assert!(g.sounds.pending.is_none());

    // a refused cube place (the server's 0x2C 0x13 voice line and the CANTDOTHAT event): one voice line, a silent
    // refusal, one drop sound for the restore to the bag
    let mut g = Game::new();
    g.request(CubeMove { item_id: CAP, from: bag(0, 0), to: cube(1, 0) }).unwrap();
    g.server(lifted(CAP, b"cap ", stored(0, 0, InvPage::Inventory)));
    assert_eq!(g.take(), names(&["item_pickup"]));
    g.sounds.unit_event(0, ME, 0x13, Some(ME), Some(0));
    let step = g.actions.on_event_message(EVENT_CANT_DO_THAT, &g.items, 10);
    g.handle(step);
    assert_eq!(g.take(), names(&["amazon_impossible_1"]), "the voice line once, the sequencer's refusal silent");
    g.server(put(CAP, b"cap ", stored(0, 0, InvPage::Inventory)));
    assert_eq!(g.take(), names(&["item_cap_auth"]), "one cue for the restore");
    g.server(put(CAP, b"cap ", stored(0, 0, InvPage::Inventory)));
    assert!(g.take().is_empty() && g.sounds.pending.is_none(), "the restore's echo adds nothing");

    // a cube retrieval never answered: the timeout is silent (a second 0x13 within the voice gate adds nothing);
    // the restore to the cube cell plays once
    g.request(CubeMove { item_id: AXE, from: cube(0, 0), to: bag(6, 0) }).unwrap();
    g.server(lifted(AXE, b"hax ", stored(0, 0, InvPage::Cube)));
    assert_eq!(g.take(), names(&["item_pickup"]));
    g.sounds.unit_event(0, ME, 0x13, Some(ME), Some(0));
    let step = g.actions.tick(&g.items, 20 + CONFIRM_TIMEOUT_MS);
    g.handle(step);
    assert!(g.take().is_empty(), "timeout silent, the repeated voice line gated");
    g.server(put(AXE, b"hax ", stored(0, 0, InvPage::Cube)));
    assert_eq!(g.take(), names(&["item_axe_auth"]), "one cue for the restore to the cube");
    assert!(g.mixer.lock().unwrap().active() > 0);

    let mut g = Game::new();
    let mut buttons = CubeButtons::default();
    let facts = CubeButtons::facts(true, false, false, &g.items);
    assert_eq!(buttons.transmute(&facts, &g.items, 1_000), Ok(CubeCommand::Transmute));
    assert!(g.take().is_empty(), "dispatch is silent");

    g.items.remove(AXE);
    g.sounds.unit_event(0, ME, 4, Some(ME), None);
    g.server(put(OUTPUT, b"cap ", stored(0, 0, InvPage::Cube)));
    assert_eq!(buttons.tick(true, &g.items, 1_001), Some(TransmuteEnd::Transmuted));
    assert_eq!(g.take(), names(&["cursor_convert_item"]), "only the server event starts a voice");
    assert_eq!(g.sounds.event_rows, [("cursor_convert_item".to_owned(), d2r_audio::items::CueAt::Ui)]);
    assert_eq!(g.mixer.lock().unwrap().active(), 1);

    let facts = CubeButtons::facts(true, false, false, &g.items);
    assert_eq!(buttons.transmute(&facts, &g.items, 2_000), Ok(CubeCommand::Transmute));
    assert_eq!(buttons.tick(true, &g.items, 2_000 + TRANSMUTE_TIMEOUT_MS), Some(TransmuteEnd::NoRecipe));
    assert!(g.take().is_empty(), "a missing recipe has no sound event");
}

include!("shared_transfer.rs");
