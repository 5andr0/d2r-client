//! Feed decoded 1.14d item packets through the normal planner, reducer, sequencer and CPU audio mixer.

use super::*;
use crate::inventory_actions::{Ended, InventoryActions, Step};
use crate::presentation::{Action, Location};
use d2r_assets::casc::CascSource;
use d2_gs::d2gs::WorldEvent;
use d2_gs::item_commands::{BodyLoc, CONFIRM_TIMEOUT_MS, EVENT_CANT_DO_THAT, ItemGuid};
use d2_items::items::{BodyLoc as WireSlot, ItemAction, ItemBits, ItemCode, ItemLocation, ItemOwner};
use std::sync::{Arc, Mutex};

const ME: u32 = 1;
const CAP: u32 = 21;
const HELM: u32 = 22;

fn packet(action: ItemAction, item_id: u32, mode: ItemMode, slot: WireSlot) -> ItemPacket {
    let code = if item_id == CAP { *b"cap " } else { *b"hlm " };
    ItemPacket {
        opcode: 0x9d,
        action,
        length: 0,
        component: 0,
        item_id,
        owner: Some(ItemOwner { unit_type: 0, unit_id: ME }),
        item: ItemBits {
            mode: Some(mode),
            location: Some(ItemLocation::Stored { body_loc: slot, x: 0, y: 0, page: None }),
            base: Some(ItemBase::Code(ItemCode(code))),
            ..Default::default()
        },
    }
}

struct Equipment {
    items: LiveItems,
    actions: InventoryActions,
}

impl Equipment {
    fn new() -> Self {
        let mut items = LiveItems::new(None);
        items.set_player(ME);
        let mut actions = InventoryActions::new();
        actions.set_player(ME);
        Self { items, actions }
    }

    fn handle(&mut self, sounds: &mut ItemSounds, step: Step) {
        sounds.inventory_completed(step.cue, &self.items);
        if step.report.is_some_and(|report| matches!(report.ended, Ended::Failed { .. })) {
            sounds.cancel();
        }
        if let Some(command) = step.send {
            sounds.sent(&command, &self.items);
        }
    }

    fn server(&mut self, sounds: &mut ItemSounds, packet: ItemPacket) {
        self.items.apply(&packet);
        sounds.server_item_live(&packet, &self.items);
        let step = self.actions.on_world_event(&WorldEvent::Item(packet), &self.items, 1);
        self.handle(sounds, step);
    }

    fn click_head(&mut self, sounds: &mut ItemSounds, item_id: u32, swap: bool) {
        let click = Action::PlaceCursorItem { item_id, to: Location::Equipment(BodyLoc::Head as u8) };
        // Body-slot sequencing is the test boundary. The existing requirements gate has independent fixtures.
        let step = self.actions.on_action(&click, &self.items, None, 0, &|_| Ok(())).unwrap();
        let item = ItemGuid(item_id);
        let loc = BodyLoc::Head;
        let expected = if swap { ItemCommand::SwapCursorWithBody { item, loc } } else { ItemCommand::EquipCursorItem { item, loc } };
        assert_eq!((step.send, step.cue), (Some(expected), None));
        self.handle(sounds, step);
        assert!(sounds.started.is_empty(), "dispatch stays silent");
    }
}

#[test]
fn item_sounds_installed_equipment_confirmation() {
    let game = CascSource::locate().unwrap_or_else(|e| panic!("the installed game: {}", e.0));
    let game = Mutex::new(game);
    let read: Reader = Box::new(move |path| game.lock().unwrap().read_raw(path).map_err(|err| err.0));
    let caps = ItemPlayer::voice_caps(&*read).unwrap();
    let mixer = Arc::new(Mutex::new(Mixer::new(48000, caps)));
    let player = ItemPlayer::load(read, Some(mixer.clone())).unwrap();
    let mut sounds = ItemSounds { player: Some(player), ..ItemSounds::silent("equipment fixture") };
    let take = |s: &mut ItemSounds| std::mem::take(&mut s.started);
    let mut g = Equipment::new();
    let cap_cursor = packet(ItemAction::ToCursor, CAP, ItemMode::OnCursor, WireSlot::None);
    let equip_cap = packet(ItemAction::Equip, CAP, ItemMode::Equip, WireSlot::Head);

    g.server(&mut sounds, cap_cursor.clone());
    let stale = Action::PlaceCursorItem { item_id: HELM, to: Location::Equipment(1) };
    assert!(g.actions.on_action(&stale, &g.items, None, 0, &|_| Ok(())).is_err());
    assert!(sounds.pending.is_none());
    g.click_head(&mut sounds, CAP, false);
    let mut foreign = equip_cap.clone();
    foreign.owner.as_mut().unwrap().unit_id = ME + 1;
    g.server(&mut sounds, foreign);
    assert!(g.actions.busy() && take(&mut sounds).is_empty());
    g.server(&mut sounds, equip_cap.clone());
    assert_eq!(take(&mut sounds), ["item_cap"]);
    assert_eq!(g.items.get(CAP).unwrap().place, Place::Equipped(1));
    assert!(g.items.cursor().is_none());
    g.server(&mut sounds, equip_cap.clone());
    assert!(take(&mut sounds).is_empty());

    let helm_cursor = packet(ItemAction::ToCursor, HELM, ItemMode::OnCursor, WireSlot::None);
    let swap_in = packet(ItemAction::SwapBodyItem, HELM, ItemMode::Equip, WireSlot::Head);
    let swap_out = packet(ItemAction::SwapBodyItem, CAP, ItemMode::OnCursor, WireSlot::None);
    for first_in in [true, false] {
        let mut g = Equipment::new();
        g.server(&mut sounds, equip_cap.clone());
        g.server(&mut sounds, helm_cursor.clone());
        g.click_head(&mut sounds, HELM, true);
        let (first, second) = if first_in { (&swap_in, &swap_out) } else { (&swap_out, &swap_in) };
        g.server(&mut sounds, first.clone());
        g.server(&mut sounds, first.clone());
        assert!(g.actions.busy() && take(&mut sounds).is_empty());
        g.server(&mut sounds, second.clone());
        assert_eq!(take(&mut sounds), ["item_helm"], "only the incoming Helm plays");
        assert_eq!(g.items.get(HELM).unwrap().place, Place::Equipped(1));
        assert_eq!(g.items.cursor().unwrap().id, CAP);
        g.server(&mut sounds, second.clone());
        assert!(take(&mut sounds).is_empty());
    }

    let mut g = Equipment::new();
    g.server(&mut sounds, cap_cursor.clone());
    g.click_head(&mut sounds, CAP, false);
    let stale_slot = packet(ItemAction::Equip, CAP, ItemMode::Equip, WireSlot::Gloves);
    g.server(&mut sounds, stale_slot);
    assert_eq!(g.items.get(CAP).unwrap().place, Place::Equipped(10));
    // A stale slot leaves Head equip pending and silent until the matching WireSlot::Head reply.
    assert!(g.actions.busy() && take(&mut sounds).is_empty() && sounds.pending.is_some());
    g.server(&mut sounds, equip_cap.clone());
    assert_eq!(take(&mut sounds), ["item_cap"]);
    assert!(sounds.pending.is_none());
    g.server(&mut sounds, equip_cap.clone());
    assert!(take(&mut sounds).is_empty(), "a duplicate follow-up cannot replay the completed cue");

    // Advance past the two earlier `item_helm` swap voices so `item_helm_hd`'s voice cap has room for the third.
    for _ in 0..8 {
        let _ = mixer.lock().unwrap().pull(24_000);
    }
    let mut g = Equipment::new();
    g.server(&mut sounds, equip_cap.clone());
    g.server(&mut sounds, helm_cursor);
    g.click_head(&mut sounds, HELM, true);
    g.server(&mut sounds, swap_in);
    let wrong_displacement = packet(ItemAction::SwapBodyItem, CAP, ItemMode::Stored, WireSlot::None);
    g.server(&mut sounds, wrong_displacement);
    // SwapCursorWithBody completes only when the displaced item reaches OnCursor.
    assert!(g.actions.busy() && take(&mut sounds).is_empty() && sounds.pending.is_some());
    g.server(&mut sounds, swap_out);
    assert_eq!(take(&mut sounds), ["item_helm"]);
    assert!(sounds.pending.is_none());

    for refused in [true, false] {
        let mut g = Equipment::new();
        g.server(&mut sounds, cap_cursor.clone());
        g.click_head(&mut sounds, CAP, false);
        let step = if refused {
            g.actions.on_event_message(EVENT_CANT_DO_THAT, &g.items, 1)
        } else {
            g.actions.tick(&g.items, CONFIRM_TIMEOUT_MS + 1)
        };
        assert!(step.report.is_some_and(|report| matches!(report.ended, Ended::Failed { .. })));
        g.handle(&mut sounds, step);
        g.server(&mut sounds, equip_cap.clone());
        assert!(take(&mut sounds).is_empty() && sounds.pending.is_none());
    }
    assert!(mixer.lock().unwrap().pull(2048).unwrap().iter().any(|v| v.abs() > 1e-4));
}

/// Unequipping (UnequipToCursor) and equipping (EquipCursorItem) 0x9D-owned body armor
/// (`Holder::Unit { unit_type: 0, unit_id: ME }`) plays `item_pickup` on unequip and the armor's `dropsound`
/// (`item_lightarmor` / `item_chainarmor` / `item_platearmor`) on equip, producing real non-zero mixed PCM.
#[test]
fn body_armor_unequip_and_equip_produce_mixed_pcm() {
    let game = CascSource::locate().unwrap_or_else(|e| panic!("the installed game: {}", e.0));
    let game = Mutex::new(game);
    let read: Reader = Box::new(move |path| game.lock().unwrap().read_raw(path).map_err(|err| err.0));
    let caps = ItemPlayer::voice_caps(&*read).unwrap();
    let mixer = Arc::new(Mutex::new(Mixer::new(48_000, caps)));
    let player = ItemPlayer::load(read, Some(mixer.clone())).unwrap();
    let mut sounds = ItemSounds { player: Some(player), mixer: Some(mixer.clone()), ..ItemSounds::silent("body armor fixture") };
    let take = |s: &mut ItemSounds| std::mem::take(&mut s.started);

    for (idx, (code, expected_equip)) in [(*b"qui ", "item_lightarmor"), (*b"chn ", "item_chainarmor"), (*b"plt ", "item_platearmor")].into_iter().enumerate() {
        let armor_id = 100 + idx as u32;
        let mk = |action, mode, slot| ItemPacket {
            opcode: 0x9d,
            action,
            length: 0,
            component: 0,
            item_id: armor_id,
            owner: Some(ItemOwner { unit_type: 0, unit_id: ME }),
            item: ItemBits {
                mode: Some(mode),
                location: Some(ItemLocation::Stored { body_loc: slot, x: 0, y: 0, page: None }),
                base: Some(ItemBase::Code(ItemCode(code))),
                ..Default::default()
            },
        };
        let mut g = Equipment::new();
        g.server(&mut sounds, mk(ItemAction::Equip, ItemMode::Equip, WireSlot::Torso));
        assert!(take(&mut sounds).is_empty(), "join equip silent");

        // Click worn torso armor -> UnequipToCursor (formerly silent because Holder::Unit != Holder::Own!).
        sounds.sent(&ItemCommand::UnequipToCursor { loc: BodyLoc::Torso }, &g.items);
        assert!(sounds.pending.as_ref().and_then(|p| p.code.as_deref()).is_some(), "UnequipToCursor must resolve 0x9D Holder::Unit body armor");
        g.server(&mut sounds, mk(ItemAction::Unequip, ItemMode::OnCursor, WireSlot::None));
        sounds.inventory_completed(Some(SoundCue::PickUp), &g.items);
        assert_eq!(take(&mut sounds), ["item_pickup"], "unequipping body armor {:?} plays item_pickup", std::str::from_utf8(&code));
        let pcm_unequip = mixer.lock().unwrap().pull(4096).unwrap();
        assert!(pcm_unequip.iter().any(|v| v.abs() > 1e-4), "unequip item_pickup produced non-zero PCM");

        // Equip back onto torso -> item_lightarmor / item_chainarmor / item_platearmor.
        let click_equip = Action::PlaceCursorItem { item_id: armor_id, to: Location::Equipment(BodyLoc::Torso as u8) };
        let step = g.actions.on_action(&click_equip, &g.items, None, 0, &|_| Ok(())).unwrap();
        assert_eq!(step.send, Some(ItemCommand::EquipCursorItem { item: ItemGuid(armor_id), loc: BodyLoc::Torso }));
        g.handle(&mut sounds, step);
        g.server(&mut sounds, mk(ItemAction::Equip, ItemMode::Equip, WireSlot::Torso));
        assert_eq!(take(&mut sounds), [expected_equip], "equipping body armor {:?} plays {expected_equip}", std::str::from_utf8(&code));
        let pcm_equip = mixer.lock().unwrap().pull(4096).unwrap();
        assert!(pcm_equip.iter().any(|v| v.abs() > 1e-4), "equip {expected_equip} produced non-zero PCM");
    }
}
