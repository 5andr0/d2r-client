//! Installed, device-free tests using a loopback peer. Run the six owner cases
//! with D2R_WHIRLWIND_TRAVEL_FREE=0. They have no initial 0xAA, so the default
//! reconciliation would see unknown state 174 and stop even an admitted voice.
//! Run the snapshot control separately with the default setting.

use super::owner_whirlwind::{Fact, OwnerScope, Receipt};
use super::*;
use crate::item_sounds::whirlwind_fixture::{ids, memory_audio};
use crate::presentation::object_scroll::AltarPartyDisplay;
use clock::{
    Actor, CLIP, DURATION,
    owner_pose::{OwnerPose, Resident, StockSpin, Write as PoseWrite},
};
use d2_gs::party_roster::RosterPacket;
use d2r_audio::mix::Shared;
use std::cell::RefCell;

mod clock;
mod projection;
thread_local! {
    static WRITES: RefCell<Vec<PoseWrite>> = RefCell::default();
    static RECEIPTS: RefCell<Vec<Receipt>> = RefCell::default();
}
pub(super) fn written(scope: OwnerScope, ordinal: u64) {
    WRITES.with_borrow_mut(|q| {
        q.push(PoseWrite {
            owner: projection::assignment(scope),
            ordinal,
        })
    });
}
pub(super) fn record(receipt: Receipt) {
    RECEIPTS.with_borrow_mut(|q| q.push(receipt));
}
fn drain() -> Vec<Receipt> {
    RECEIPTS.with_borrow_mut(std::mem::take)
}

fn audio_fixture_net(session: Session, world: ClientWorld, sounds: ItemSounds) -> Box<Network> {
    let rules = load_item_rules();
    let skill_rules = load_skill_requirements();
    let stash_variant =
        presentation::GameMode::of_character(session.flags.expansion).inventory_variant();
    let waypoint_levels = load_waypoint_levels();
    let mut ui = UiCommandGuard::new();
    ui.set_expansion(session.flags.expansion);
    let party_game = session.flags;
    Box::new(Network {
        fury_observer: None,
        whirlwind: whirlwind_intake::Intake::new(),
        session,
        world,
        inventory: InventoryActions::new(),
        belt: BeltGuard::new(),
        sounds,
        monster_sounds: Default::default(),
        andariel_death: Default::default(),
        boss_deaths: Default::default(),
        cast_missile_sounds: Default::default(),
        remote_whirlwind: Default::default(),
        hero_combat: Default::default(),
        ui,
        rules,
        skill_rules,
        sockets_filled: HashMap::new(),
        // The requirement views read uniqueitems / setitems `lvl req` once.
        requirement_views: crate::item_requirements::RequirementViews::load(),
        started: Instant::now(),
        player: None,
        stash: StashSession::default(),
        stash_views: StashViews::default(),
        stash_open: Default::default(),
        cube: CubeSession::default(),
        cube_views: CubeViews::default(),
        cube_buttons: CubeButtons::default(),
        stash_guard: StashGuard::new(),
        stash_grid: d2r_ui::stash_panel::server_grid(stash_variant),
        quest_views: QuestViews::default(),
        object_scroll_owner: Default::default(),
        altar_awakening: Default::default(),
        altar_display: AltarPartyDisplay::from_env(),
        load_complete: false,
        last_quest_chime_ms: None,
        area_voice: crate::area_voice::AreaVoice::default(),
        cast_sound_gate_until_ms: 0,
        party_views: crate::party_feed::PartyViews::for_game(&party_game),
        // With the join's difficulty and Expansion flag (the hire offer values).
        wire: crate::wire::Wire::for_window(&party_game), // 0x01 arena flags for 0x65
        wire_frame: Vec::new(),
        difficulty_scaling: None,
        cairn_event_serial: 0,
        cairn_thunder_left: (0, Instant::now()),
        party_requests: d2_gs::party_roster::PartyRequests::new(),
        party_loot_requests: d2_gs::party_roster::PartyLootRequests::default(),
        waypoint_views: WaypointViews::default(),
        waypoint_guard: WaypointGuard::new(),
        waypoint_press: Default::default(),
        waypoint_levels,
        merchant: MerchantStock::new(),
        vendor_trade_owner: None,
        merchant_views: MerchantViews::default(),
        // the Talk submenu (d2_gs::npc_menu::talk): drawn by the presenter, nothing is sent
        npc_menu: {
            let mut menu = NpcMenuSession::new();
            menu.enable_talk(true);
            menu
        },
        npc_menu_views: NpcMenuViews::default(),
        npc_close_deferrals: 0,
        npc_after_close: None,
        npc_press: crate::world_pointer::NpcPress::default(),
        npc_binding: crate::npc_pick::TownNpcMenu::default(),
        npc_greeting: None,
        cain_identify_sent: None,
        gamble_refresh: None,
        npc_revive: Default::default(),
        revive_requests: Default::default(),
        trade: TradeDesk::new(),
        town_npcs: TownNpcViews::default(),
        #[cfg(feature = "world")]
        sentries: Default::default(),
        pointer: crate::world_pointer::PointerProducer::from_active(None),
        vendor_views: presentation::VendorViews::default(),
        price_feed: presentation::vendor_prices::load_feed(),
        buy_gold_sent: Vec::new(),
        vendor_prices: presentation::vendor_prices::VendorPriceCache::default(),
        price_wire: crate::merchant_price_view::PriceWire::default(),
        casts: crate::casts::CastGuard::new(Some(
            crate::casts::active_skill_costs()
                .expect("installed skill costs and equipment requirements")
                .clone(),
        )),
        cast_feed: None,
        fire_bolt_hold: None,
        #[cfg(feature = "world")]
        state_holds: Default::default(),
        teleport_lock_until: 0,
        weapon_swap: Default::default(),
        stash_gold_pair: Default::default(),
        spend_all: None,
        pending_onto_item: None,
        full_bag_refusal: Default::default(),
        cast_lock_until: 0,
        skill_delay_until: 0,
        server_skill_delay_seen: false,
        skill_delay_confirm_by: 0,
        left_ground_hold: None,
        hydra: Default::default(),
        script: None,
        gold: None,
        movement_script: None,
        circle: None,
        item_script: None,
        seen_messages: Default::default(),
        portal_script: None,
        portal_den: None,
        duo_script: None,
        // Installed charstats velocities, D2R_MOVE_PREDICT, the game's hardcore flag.
        movement: movement::MovementLane::from_env(d2_gs::party_roster::hardcore_game(&party_game)),
        bash_approach: None,
        melee: Default::default(),
        approach: approach::Approach::default(),
        states: load_state_skills().map(crate::state_fx::StateWatch::new),
        char_bindings_scope: Default::default(),
        char_bindings_loaded_owner: None,
        char_bindings_restore_hands: None,
    })
}

use d2_gs::d2gs::{GameLogon, Position, decode_world_typed};
use d2_gs::skill_casts::CastHand;
use d2_gs::skill_packets::{SkillEntry, SkillPacket};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

const ADMIT: &[u8] = &[
    0xa8, 0, 1, 0, 0, 0, 14, 174, 0x5e, 0x2f, 0x7d, 0x0d, 0xf8, 0x0f,
];
const STOP: &[u8] = &[0xa5, 0, 1, 0, 0, 0, 151, 0];
const OFF: &[u8] = &[0xa9, 0, 1, 0, 0, 0, 174];
const HERE: Position = Position { x: 5600, y: 4600 };
fn typed(raw: &[u8]) -> WorldEvent {
    let (e, n) = decode_world_typed(raw).unwrap().unwrap();
    assert_eq!(n, raw.len());
    e
}
fn assigned(name: &[u8]) -> WorldEvent {
    WorldEvent::PlayerAssigned {
        id: 1,
        class: 4,
        name: name.to_vec(),
        position: HERE,
    }
}
fn selection(skill: u16, owner: u32) -> WorldEvent {
    WorldEvent::SkillSelected {
        unit_type: 0,
        id: 1,
        hand: 0,
        skill,
        source: owner,
    }
}
fn ranks(rank: u8) -> WorldEvent {
    WorldEvent::Skill(SkillPacket::List {
        unit_id: 1,
        entries: vec![
            SkillEntry {
                skill: 151,
                hard: rank,
            },
            SkillEntry {
                skill: 154,
                hard: 1,
            },
        ],
    })
}
fn place(net: &mut Network) {
    use crate::live_items::tests::{F, bits, code};
    use d2_items::items::{BodyLoc, ItemAction, ItemLocation, ItemMode, ItemOwner, ItemPacket};

    for e in [
        WorldEvent::ActLoaded {
            act: 0,
            area: 2,
            seed: 42,
        },
        assigned(b"Owner"),
        ranks(1),
        selection(151, u32::MAX),
    ] {
        net.on_event(&e).unwrap();
    }

    // Match the fixture's 1hs actor slot. Reduce the decoded join inventory in
    // ClientWorld so load completion doesn't request an unrelated left hand.
    let slot = BodyLoc::RightArm;
    let location = ItemLocation::Stored {
        body_loc: slot,
        x: 0,
        y: 0,
        page: None,
    };
    net.world.apply(&WorldEvent::Item(ItemPacket {
        opcode: d2_items::items::ITEM_OWNED,
        action: ItemAction::Equip,
        length: 0,
        component: 0,
        item_id: 41,
        owner: Some(ItemOwner {
            unit_type: 0,
            unit_id: 1,
        }),
        item: bits(F, ItemMode::Equip, location, code(b"ssd ")),
    }));
    net.world.apply(&WorldEvent::LoadComplete);
    let items = &net.world.items;
    let sword = items.get(41).expect("equipped short sword");
    assert!(items.is_local(sword) && items.inventory_load_confirmed());
    assert_eq!(sword.place, Place::Equipped(slot.raw()));
    assert_eq!(items.entry(sword).unwrap().code.as_str(), "ssd");
    assert!(!net.weapon_skill_availability().blocks(151));
}
fn setup() -> (Box<Network>, TcpStream, Shared) {
    d2r_assets::gamefiles::require();
    assert!(
        std::env::var_os(crate::server_stats::CLASSIC_ITEMSTATCOST_ENV)
            .is_none_or(|v| v.is_empty()),
        "unset D2R_CLASSIC_ITEMSTATCOST to derive state widths from the installed classic archives"
    );
    crate::server_stats::ServerColumns::from_env()
        .state_widths()
        .expect("installed classic 1.14d state widths");
    assert!(crate::cast_sounds::on(), "enable cast sounds");
    WRITES.with_borrow_mut(Vec::clear);
    RECEIPTS.with_borrow_mut(Vec::clear);
    let socket = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = socket.local_addr().unwrap();
    let accept = std::thread::spawn(move || {
        let (mut stream, _) = socket.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
            .write_all(&[0xaf, 0, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 2])
            .unwrap();
        let mut join = [0; 38];
        stream.read_exact(&mut join).unwrap();
        assert_eq!((join[0], join[37]), (0x68, 0x6b));
        stream
    });
    let session = Session::connect(
        addr,
        &GameLogon {
            game_hash: 0,
            game_token: 0,
            character_class: 4,
            locale: 0,
            character_name: "Owner",
        },
        Duration::from_secs(3),
    )
    .unwrap();
    let wire = accept.join().unwrap();
    let (sounds, mixer) = memory_audio();
    let mut net = audio_fixture_net(session, ClientWorld::new("Owner"), sounds);
    place(&mut net);
    (net, wire, mixer)
}
fn owner_setup() -> (Box<Network>, TcpStream, Shared) {
    assert!(
        !movement::whirlwind_travel_free_on(),
        "owner-only fixtures require D2R_WHIRLWIND_TRAVEL_FREE=0"
    );
    setup()
}
fn prefix(net: &mut Network) {
    for i in [18, 54] {
        net.on_event(&typed(&[0xa7, 0, 1, 0, 0, 0, i])).unwrap();
    }
    net.on_event(&typed(ADMIT)).unwrap();
}
fn write_cast(net: &mut Network, wire: &mut TcpStream, p: Position, held: bool) {
    let aim = crate::casts::CastAim::Point { x: p.x, y: p.y };
    if held {
        net.cast_held(
            crate::casts::HeldStep::Hold {
                hand: CastHand::Right,
                aim: Some(aim),
                stand: false,
                busy: false,
            },
            10_000,
        );
    } else {
        assert!(
            net.cast_command(CastHand::Right, aim, false, 1000, false, None, None)
                .is_some()
        );
    }
    let mut bytes = [0; 5];
    wire.read_exact(&mut bytes).unwrap();
    let [x0, x1] = p.x.to_le_bytes();
    let [y0, y1] = p.y.to_le_bytes();
    assert_eq!(bytes, [if held { 0x0f } else { 0x0c }, x0, x1, y0, y1]);
}
fn silent(m: &Shared, voice: u64) {
    let mut m = m.lock().unwrap();
    assert!(!m.joinable(voice));
    m.pull(6 * 48000 / 25 + 128).unwrap();
    assert!(!m.playing(voice));
    assert!(m.pull(512).unwrap().iter().all(|v| *v == 0.));
}

struct Body {
    local: Resident,
    write: PoseWrite,
    pose: OwnerPose,
    actor: Actor,
    machine: serde_json::Value,
}
impl Body {
    fn press(n: &mut Network, wire: &mut TcpStream, instance: u64) -> Self {
        let p = n.world.position.unwrap();
        write_cast(n, wire, p, false);
        let writes = WRITES.with_borrow_mut(std::mem::take);
        let [write] = writes[..] else {
            panic!("expected one successful eligible write, got {writes:?}")
        };
        let local = Resident {
            owner: write.owner,
            actor_instance: instance,
            equipped_look_lease: instance,
        };
        let pose = OwnerPose::pending(write, local).unwrap();
        let data = d2r_assets::gamefiles::require()
            .read("data/hd/character/player/barbarian/barbarian_state_machine.json")
            .expect("installed Barbarian state machine");
        Self {
            local,
            write,
            pose,
            actor: Actor::ordinary(9),
            machine: serde_json::from_slice(&data).unwrap(),
        }
    }
    fn deliver(&mut self, r: Receipt) {
        let Some(edge) = projection::project(r) else {
            return;
        };
        let serial = self.actor.action_serial;
        let stock = StockSpin::resolve(&self.machine, "1hs", CLIP, DURATION);
        let mut began = false;
        let cut = self.pose.receive(edge, Some(self.local), stock, |clip| {
            assert_eq!(clip, CLIP);
            began = true;
            Some(serial)
        });
        if began {
            assert!(self.actor.adopt_owner_spin(&self.pose, self.local));
        }
        if let Some(channel) = cut {
            assert!(self.actor.retire_owner_spin(channel));
        }
    }
    fn receive(&mut self, fact: Fact) -> Receipt {
        let events = drain();
        let [r] = events[..] else {
            panic!("expected one {fact:?}, received {events:?}")
        };
        assert_eq!(r.fact, fact);
        assert_eq!(projection::assignment(r.attempt.scope), self.write.owner);
        assert_eq!(r.attempt.written_at, self.write.ordinal);
        self.deliver(r);
        r
    }
    fn admit(&mut self, n: &mut Network, mixer: &Shared) -> (Receipt, u64) {
        prefix(n);
        let r = self.receive(Fact::Admitted);
        let id = *ids(&n.sounds).last().unwrap();
        let mut m = mixer.lock().unwrap();
        assert!(m.joinable(id));
        assert!(m.pull(4096).unwrap().iter().any(|v| v.abs() > 1e-5));
        self.actor.assert_held(self.local);
        (r, id)
    }
}

#[test]
#[ignore = "installed game files and classic widths, default Whirlwind travel"]
fn default_snapshot_state_starts_and_ends_voice_without_owner() {
    assert!(
        movement::whirlwind_travel_free_on(),
        "run the snapshot control with D2R_WHIRLWIND_TRAVEL_FREE unset"
    );
    let (mut n, _wire, mixer) = setup();
    assert_eq!(n.world.resistance.player_state(174), None);
    // Full, empty local snapshot. No local write or admission accompanies the update.
    n.on_event(&typed(&[0xaa, 0, 1, 0, 0, 0, 8, 0xff])).unwrap();
    assert_eq!(n.world.resistance.player_state(174), Some(false));
    assert!(ids(&n.sounds).is_empty());
    n.on_event(&typed(ADMIT)).unwrap();
    assert_eq!(n.world.resistance.player_state(174), Some(true));
    let voices = ids(&n.sounds);
    let [voice] = voices[..] else {
        panic!("expected one state-only voice, got {voices:?}");
    };
    {
        let mut m = mixer.lock().unwrap();
        assert!(m.joinable(voice));
        assert!(m.pull(4096).unwrap().iter().any(|v| v.abs() > 1e-5));
    }
    n.on_event(&typed(OFF)).unwrap();
    assert_eq!(n.world.resistance.player_state(174), Some(false));
    silent(&mixer, voice);
    assert!(drain().is_empty() && WRITES.with_borrow(Vec::is_empty));
}

#[test]
#[ignore = "installed game files and classic widths, D2R_WHIRLWIND_TRAVEL_FREE=0"]
fn accepted_start_stop_then_state_removal() {
    let (mut n, mut w, mixer) = owner_setup();
    let mut body = Body::press(&mut n, &mut w, 1);
    assert!(drain().is_empty() && ids(&n.sounds).is_empty());
    let (_, voice) = body.admit(&mut n, &mixer);
    n.on_event(&typed(ADMIT)).unwrap();
    assert!(drain().is_empty());
    assert_eq!(ids(&n.sounds), vec![voice]);
    n.on_event(&typed(STOP)).unwrap();
    body.receive(Fact::StoppedFollowing);
    silent(&mixer, voice);
    body.actor.assert_held(body.local);
    n.on_event(&typed(OFF)).unwrap();
    body.receive(Fact::StateRemoved);
    body.actor.assert_cut();
}
#[test]
#[ignore = "installed game files and classic widths, D2R_WHIRLWIND_TRAVEL_FREE=0"]
fn refusal_before_admission() {
    let (mut n, mut w, _mixer) = owner_setup();
    let body = Body::press(&mut n, &mut w, 1);
    n.on_event(&typed(STOP)).unwrap();
    prefix(&mut n);
    assert!(drain().is_empty() && ids(&n.sounds).is_empty());
    body.actor.assert_ordinary();
}
#[test]
#[ignore = "installed game files and classic widths, D2R_WHIRLWIND_TRAVEL_FREE=0"]
fn cancellation_before_stop() {
    let (mut n, mut w, mixer) = owner_setup();
    let mut body = Body::press(&mut n, &mut w, 1);
    let (_, voice) = body.admit(&mut n, &mixer);
    n.on_event(&typed(OFF)).unwrap();
    body.receive(Fact::Retired);
    body.actor.assert_cut();
    silent(&mixer, voice);
    n.on_event(&typed(STOP)).unwrap();
    assert!(drain().is_empty());
}
fn replace(n: &mut Network, w: &mut TcpStream, mixer: &Shared) -> (Body, Receipt, Receipt, u64) {
    let mut first = Body::press(n, w, 1);
    let (start, voice) = first.admit(n, mixer);
    n.on_event(&assigned(b"OWNER")).unwrap();
    let end = first.receive(Fact::Retired);
    first.actor.assert_cut();
    silent(mixer, voice);
    let mut next = Body::press(n, w, 2);
    assert_eq!(next.local.owner.player, first.local.owner.player);
    assert_ne!(next.local.owner.assignment, first.local.owner.assignment);
    let (_, current) = next.admit(n, mixer);
    assert_ne!(voice, current);
    (next, start, end, current)
}
#[test]
#[ignore = "installed game files and classic widths, D2R_WHIRLWIND_TRAVEL_FREE=0"]
fn same_id_assignment_replaces_generation() {
    let (mut n, mut w, mixer) = owner_setup();
    let (mut next, _, _, current) = replace(&mut n, &mut w, &mixer);
    next.actor.assert_held(next.local);
    n.on_event(&typed(STOP)).unwrap();
    next.receive(Fact::StoppedFollowing);
    silent(&mixer, current);
}
#[test]
#[ignore = "installed game files and classic widths, D2R_WHIRLWIND_TRAVEL_FREE=0"]
fn local_leave_revokes_foreign_leave_preserves() {
    let (mut n, mut w, mixer) = owner_setup();
    let mut body = Body::press(&mut n, &mut w, 1);
    let (_, voice) = body.admit(&mut n, &mixer);
    n.on_event(&WorldEvent::Roster(RosterPacket::Left { player: 2 }))
        .unwrap();
    assert!(drain().is_empty() && mixer.lock().unwrap().joinable(voice));
    body.actor.assert_held(body.local);
    n.on_event(&WorldEvent::Roster(RosterPacket::Left { player: 1 }))
        .unwrap();
    body.receive(Fact::Retired);
    body.actor.assert_cut();
    silent(&mixer, voice);
    write_cast(&mut n, &mut w, HERE, false);
    prefix(&mut n);
    assert!(drain().is_empty() && WRITES.with_borrow(Vec::is_empty));
    assert_eq!(ids(&n.sounds), vec![voice]);
}
#[test]
#[ignore = "installed game files and classic widths, D2R_WHIRLWIND_TRAVEL_FREE=0"]
fn late_tagged_events_cannot_reclaim_or_cut_replacement() {
    let (mut n, mut w, mixer) = owner_setup();
    let (mut next, old_start, old_end, current) = replace(&mut n, &mut w, &mixer);
    let count = ids(&n.sounds).len();
    for old in [old_end, old_start] {
        n.replay_whirlwind_receipt_for_fixture(old);
        let got = drain();
        assert_eq!(got, vec![old]);
        next.deliver(old);
        assert!(mixer.lock().unwrap().joinable(current));
        next.actor.assert_held(next.local);
        assert_eq!(ids(&n.sounds).len(), count);
    }
}
