use super::{monster_hover_line, name_label_picks};
use crate::monster_view::{ActorKey, native_hover_target};
use crate::presentation::{TargetRank, TargetView, WorldPicks, model};
use crate::stash_pick::WorldPick;
use crate::wire::{WireView, native::MonsterStatus};
use crate::world_pointer::{PointerSnapshot, PointerUnit, corpse_hover_gate_on, hover};
use d2_gs::d2r::ALL_CAPABILITIES;
use d2_gs::monsters::ServerUnitId;
use d2r_ui::draw::Rect;
use d2r_ui::monster_target::{PickCandidate, monster_immunities_on};

#[test]
fn pet_label_and_enemy_bar_agree_when_a_corpse_overlaps_the_cursor() {
    let live = ActorKey { id: ServerUnitId(17), spawn: 2 };
    let body = ActorKey { id: ServerUnitId(18), spawn: 1 };
    let cursor = [10., 20.];
    let hit =
        |key, depth| PickCandidate { key, depth, rect: Rect::new(cursor[0], cursor[1], 1., 1.), selectable: true };
    let picks = WorldPicks { monsters: vec![hit(live, 1.), hit(body, 2.)], objects: vec![] };
    let unit = |key, corpse: bool, pet: bool| PointerUnit {
        key,
        corpse,
        hoverable: true,
        depth: if corpse { 2. } else { 1. },
        allied_pet: pet,
        owned_pet_assignment: pet.then_some(7),
        pet: pet,
        interact: false,
        title: Some(TargetView {
            name: (if corpse { "Body" } else { "Wolf" }).into(),
            life: if corpse { 0. } else { 0.5 },
            rank: TargetRank::Normal,
            corpse,
            descriptor: None,
            immunity_masks: [0; 3],
        }),
    };
    let mut wire = WireView::default();
    wire.native.monster_status.insert(live.id.0, MonsterStatus { spawn: live.spawn, level: 81, immunities: 4 });

    // The corpse may still be on the pet roster, or the living unit may now be owned.
    for living_pet in [false, true] {
        let pointer = PointerSnapshot {
            units: vec![unit(live, false, living_pet), unit(body, true, !living_pet)],
            ..Default::default()
        };
        // Both entries are hoverable in the snapshot, so the name-box winner is the
        // ordinary pick over the supplied candidates before checking pet ownership.
        let labels = name_label_picks(&pointer, &picks, cursor, true, false);
        let winner = hover(&labels, cursor, &[]).unwrap();
        let (key, mut title) = native_hover_target(&pointer, Some(&picks), Some(cursor), &[], false).unwrap();
        assert_eq!(winner, WorldPick::Monster(key));
        if corpse_hover_gate_on() {
            assert_eq!(key, live);
            let name_only = pointer.units.iter().find(|unit| unit.key == key).unwrap().pet;
            assert_eq!(name_only, living_pet);
            if !name_only {
                let line = monster_hover_line(&mut title, Some(key), Some(&wire), Some(ALL_CAPABILITIES), None, &|s| {
                    Some(if s == "strChatLevel" { "Level %d" } else { s }.to_owned())
                });
                let target = model::monster_target_with_additional(Some(&title), line.as_deref()).unwrap();
                assert_eq!(target.name, "Wolf (Level 81)");
                assert_eq!(target.life, 0.5);
                assert_eq!(target.additional, monster_immunities_on().then_some("\u{ff}c1strScaryMonDesc1"));
            }
        }
        // Classic, corpse skills and the original click candidates keep the front body.
        for (native, allow) in [(false, false), (true, true)] {
            let unchanged = name_label_picks(&pointer, &picks, cursor, native, allow);
            assert!(std::ptr::eq(&*unchanged, &picks));
            assert_eq!(hover(&unchanged, cursor, &[]), Some(WorldPick::Monster(body)));
        }
    }
}
