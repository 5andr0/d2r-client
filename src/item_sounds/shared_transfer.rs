// Reuse the authored catalog, WAVE reader and in-memory mixer from cube_tests.
mod shared_transfer {
    use super::*;
    use crate::live_items::Place;
    use crate::presentation::Location;
    use d2_gs::item_commands::{Cursor, ItemCommand, StoragePage};
    use d2r_ui::stash_panel::{StashMove, StashPlace};

    fn dispatch(g: &mut Game, step: Step) {
        g.sounds.inventory_completed(step.cue, &g.items);
        if step.report.is_some_and(|r| matches!(r.ended, Ended::Failed { .. })) {
            g.sounds.cancel();
        }
        if let Some(command) = step.send {
            g.sounds.sent(&command, &g.items);
        }
    }

    fn receive(g: &mut Game, packet: ItemPacket) {
        g.items.apply(&packet);
        g.sounds.server_item_live(&packet, &g.items);
        let step = g.actions.on_world_event(&WorldEvent::Item(packet), &g.items, 0);
        dispatch(g, step);
    }

    #[test]
    fn shared_retirement_and_republication_do_not_sound_like_a_lift() {
        let mut g = Game::new();
        g.actions.set_open_page(Some(StoragePage::Stash));
        g.actions.set_in_town(true);
        let bag = stored(0, 0, InvPage::Inventory);
        let old = g.items.get(CAP).unwrap().spawn;
        for _ in 0..2 {
            let mut removal = lifted(CAP, b"cap ", bag);
            removal.item.flags.as_mut().unwrap().0 |= ItemFlags::REMOVED_FROM_CONTAINER;
            receive(&mut g, removal);
            assert!(g.items.get(CAP).is_none() && g.items.cursor().is_none());
            assert_eq!(g.actions.cursor(), Cursor::Empty);
            assert!(g.take().is_empty() && g.sounds.pending.is_none());
        }
        for _ in 0..2 {
            receive(&mut g, put(CAP, b"cap ", bag));
            assert!(g.items.get(CAP).unwrap().spawn > old);
            assert!(g.take().is_empty() && g.sounds.pending.is_none());
        }
        assert_eq!(g.mixer.lock().unwrap().active(), 0);

        // A real personal stash move reusing this id owns two separate commands.
        // Refuse the first pickup, then retry and confirm both stages.
        let request = || StashMove {
            item_id: CAP,
            from: StashPlace::Inventory(Location::Bag { column: 0, row: 0 }),
            to: StashPlace::Stash { column: 2, row: 0 },
        };
        for refuse in [true, false] {
            let step = g.actions.on_stash_move(request(), &g.items, [6, 8], 0, &|_| Ok(())).unwrap();
            assert_eq!(step.send, Some(ItemCommand::PickUpStoredItem { item: ItemGuid(CAP) }));
            dispatch(&mut g, step);
            assert!(g.sounds.pending.is_some() && g.take().is_empty());
            if refuse {
                let step = g.actions.on_event_message(EVENT_CANT_DO_THAT, &g.items, 0);
                assert!(matches!(step.report.as_ref().map(|r| &r.ended), Some(Ended::Failed { .. })));
                dispatch(&mut g, step);
                assert!(!g.actions.busy() && g.sounds.pending.is_none() && g.take().is_empty());
            }
        }
        receive(&mut g, lifted(CAP, b"cap ", bag));
        assert_eq!(g.take(), names(&["item_pickup"]));
        assert!(g.actions.busy() && g.sounds.pending.is_some());
        let place = || put(CAP, b"cap ", stored(2, 0, InvPage::Stash));
        receive(&mut g, place());
        assert_eq!(g.items.get(CAP).unwrap().place, Place::Stash { x: 2, y: 0 });
        assert_eq!(g.take(), names(&["item_cap_auth"]));
        assert!(!g.actions.busy() && g.sounds.pending.is_none());
        assert!(g.mixer.lock().unwrap().active() > 0);
        receive(&mut g, place());
        assert!(g.take().is_empty() && g.sounds.pending.is_none());
    }
}
