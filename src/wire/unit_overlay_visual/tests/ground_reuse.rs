//! State order across removal, a reused server ID and a fresh state baseline.
use super::*;
use crate::play::movement::MovementLane;
use crate::wire::{Wire, state_overlays::StateOverlayCue as Cue};
use d2_gs::d2gs::decode_world_typed;
use d2_gs::unit_states::StateMessage;

const ID: u32 = 55;
const GROUND: OverlayAsset = OverlayAsset {
    id: 304,
    name: "warlockdemonground",
    definition: "data/hd/overlays/warlock/warlockdemonground.json",
};

fn assignment(class: u16) -> [u8; 14] {
    let mut frame = [0xac, 0, 0, 0, 0, 0, 0, 14, 0, 20, 0, 128, 14, 1];
    frame[1..5].copy_from_slice(&ID.to_le_bytes());
    frame[5..7].copy_from_slice(&class.to_le_bytes());
    frame
}

#[test]
fn installed_remove_before_clear_allows_only_a_fresh_confirmed_ground() {
    d2r_assets::gamefiles::require();
    let mut world = hero();
    let mut wire = Wire::new();
    let movement = MovementLane::new(None, false, false);
    let mut order = StateHolds::default();
    let mut held = HeldSet::default();
    let mut slots = OverlaySlots::default();
    let mut host = Host::default();
    let mut now = 0;
    let mut deliver = |raw: &[u8], host: &mut Host| {
        now += 1;
        let (event, len) = decode_world_typed(raw).unwrap().unwrap();
        assert_eq!(len, raw.len());
        let mut output = Vec::new();
        wire.before_world(&world, &event);
        // The play loop sends this directly to the pointer before world removal.
        if let WorldEvent::Monster(MonsterPacket::Removed { unit }) = &event {
            let owner = overlay_recipient((unit.unit_type, unit.id.0), &world, |_| None).unwrap();
            let retire = OverlayCommand::Retire(owner);
            held.apply(&retire);
            assert!(held.commands().is_empty());
            output.push(retire);
        }
        let already_queued = output.len();
        world.apply(&event);
        assert!(wire.play_step(&mut world, &event, raw, now, &movement).is_none());
        let cues = wire.take_state_overlays();
        if raw[0] == 0x0a {
            assert_eq!(cues, [Cue::Clear { unit: (1, ID) }]);
            assert!(overlay_recipient((1, ID), &world, |_| None).is_none());
            assert!(!wire.states.units.contains_key(&(1, ID)));
        }
        if raw[0] == 0xaa && world.monsters.get(ServerUnitId(ID)).is_none() {
            assert!(cues.is_empty());
            assert!(!wire.states.units.contains_key(&(1, ID)));
        }
        for cue in cues {
            if matches!(cue, Cue::Set { state: 214, .. }) {
                assert!(wire.states.units[&(1, ID)].contains(&214));
            }
            // Supply only the engine's negotiated asset lookup locally. Leave
            // process registration alone so classic controls can run in this suite.
            let commands = match &cue {
                Cue::Set { state: 214, .. } | Cue::Off { state: 214, .. } => {
                    warlock_ground::command(&cue, &world, |state, name| {
                        (state == 214 && matches!(name, "wargoatman" | "warputriddefiler")).then_some(GROUND)
                    })
                    .into_iter()
                    .collect()
                }
                _ => state_commands(&cue, &world, |_| None),
            };
            if matches!(cue, Cue::Clear { .. }) {
                assert!(commands.is_empty(), "the old owner has already gone");
            }
            output.extend(order.admit(now, &cue, commands, state_holds::cue_cast_ms(&cue)));
        }
        output.extend(order.due(now));
        for cmd in &output[already_queued..] {
            held.apply(cmd);
        }
        slots.overlay_frame(output.iter().copied(), host);
        (output, held.commands())
    };

    let baseline = |states| {
        StateMessage::All {
            unit_type: 1,
            unit_id: ID,
            states,
        }
        .to_server_message(|_| None)
        .unwrap()
        .encode()
    };
    let active = baseline(vec![(214, None)]);
    let empty = baseline(vec![]);
    let remove = [&[0x0a, 1][..], &ID.to_le_bytes()].concat();
    let off = StateMessage::Off {
        unit_type: 1,
        unit_id: ID,
        state: 214,
    }
    .to_server_message(|_| None)
    .unwrap()
    .encode();
    let old = OverlayRecipient::Monster { id: ID, spawn: 1 };
    let new = OverlayRecipient::Monster { id: ID, spawn: 2 };
    let hold = |owner| {
        OverlayCommand::Hold(OverlayAttachment {
            owner,
            asset: GROUND,
            aura: Some(214),
        })
    };

    host.anchors.push((old, 1));
    assert_eq!(deliver(&assignment(742), &mut host), (vec![], vec![]));
    assert_eq!(deliver(&active, &mut host), (vec![hold(old)], vec![hold(old)]));
    assert_eq!(deliver(&active, &mut host), (vec![], vec![hold(old)]));
    // No Off or death intervenes. The late Clear has no render command.
    assert_eq!(deliver(&remove, &mut host), (vec![OverlayCommand::Retire(old)], vec![]));
    assert!(host.owners.is_empty());
    host.anchors.clear();
    assert_eq!(deliver(&active, &mut host), (vec![], vec![]));
    host.anchors.push((new, 2));
    assert_eq!(deliver(&assignment(744), &mut host), (vec![], vec![]));
    assert_eq!(deliver(&empty, &mut host), (vec![], vec![]));
    assert_eq!(host.starts, [(old, 304)]);

    assert_eq!(deliver(&active, &mut host), (vec![hold(new)], vec![hold(new)]));
    assert_eq!(deliver(&active, &mut host), (vec![], vec![hold(new)]));
    assert_eq!(host.starts, [(old, 304), (new, 304)]);
    assert_eq!(host.auras, [(304, Some(214)), (304, Some(214))]);
    assert_eq!(host.owners[&2], (new, 304, 2));
    assert_eq!(deliver(&off, &mut host), (vec![OverlayCommand::Cut(new, 304)], vec![]));
    assert_eq!(host.cuts, [1, 2]);
    assert!(host.owners.is_empty());
}

#[test]
fn clear_without_recipient_only_cancels_delays_for_the_removed_unit() {
    let mut order = StateHolds::default();
    let asset = *HOLDS.iter().find(|a| a.id == 128).unwrap();
    // Exercise the order tracker directly with an arbitrary clock boundary.
    let delay = 400;
    let hold = |owner| {
        OverlayCommand::Hold(OverlayAttachment {
            owner,
            asset,
            aura: None,
        })
    };
    let monster = OverlayRecipient::Monster { id: ID, spawn: 1 };
    let other = OverlayRecipient::Monster { id: ID + 1, spawn: 1 };
    let player = OverlayRecipient::OtherPlayer { id: ID, generation: 1 };
    for owner in [monster, other, player] {
        let cue = Cue::Set {
            unit: owner.wire(),
            state: 9,
            cast: None,
            holds: vec![],
            linked: false,
        };
        assert!(order.admit(0, &cue, vec![hold(owner)], Some(delay)).is_empty());
    }
    assert!(
        order
            .admit(1, &Cue::Clear { unit: monster.wire() }, vec![], None)
            .is_empty()
    );
    assert_eq!(order.waiting(), 2);
    let due = order.due(delay);
    assert_eq!(due.len(), 2);
    assert!(due.contains(&hold(player)) && due.contains(&hold(other)));
    assert!(order.due(delay + 1).is_empty());
}

#[test]
fn linked_replacement_survives_old_generation_cleanup() {
    let mut order = StateHolds::default();
    let mut slots = OverlaySlots::default();
    let old = OverlayRecipient::Monster { id: ID, spawn: 1 };
    let new = OverlayRecipient::Monster { id: ID, spawn: 2 };
    let mut host = Host {
        anchors: vec![(old, 1)],
        ..Host::default()
    };
    let set = Cue::Set {
        unit: old.wire(),
        state: 214,
        cast: None,
        holds: vec![],
        linked: true,
    };
    let hold = |owner| {
        OverlayCommand::Hold(OverlayAttachment {
            owner,
            asset: GROUND,
            aura: Some(214),
        })
    };
    slots.overlay_frame(order.admit(0, &set, vec![hold(old)], None), &mut host);
    host.anchors = vec![(new, 2)];
    // A replacement assignment can also arrive without a prior Clear.
    let mut next = order.admit(1, &set, vec![hold(new)], None);
    assert_eq!(next, [hold(new)]);
    let off = Cue::Off {
        unit: old.wire(),
        state: 214,
        removal: None,
        ends: vec![],
    };
    next.extend(order.admit(2, &off, vec![OverlayCommand::Cut(old, 304)], None));
    slots.overlay_frame(next, &mut host);
    assert_eq!(host.starts, [(old, 304), (new, 304)]);
    let clear = Cue::Clear { unit: old.wire() };
    slots.overlay_frame(order.admit(3, &clear, vec![OverlayCommand::Retire(old)], None), &mut host);
    slots.overlay_frame(order.admit(4, &off, vec![OverlayCommand::Cut(old, 304)], None), &mut host);
    assert!(order.admit(5, &set, vec![hold(new)], None).is_empty());
    assert_eq!(host.cuts, [1]);
    assert_eq!(host.owners[&2], (new, 304, 2));
    slots.overlay_frame(order.admit(6, &off, vec![OverlayCommand::Cut(new, 304)], None), &mut host);
    assert_eq!(host.cuts, [1, 2]);
    assert_eq!(order.admit(7, &set, vec![hold(new)], None), [hold(new)]);
}
