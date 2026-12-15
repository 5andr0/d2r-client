use super::*;
use crate::presentation::model::panel_item;

fn setup() -> (Snapshot, StashPanel, PageCarry, StashMove) {
    let (snapshot, mut panel) = fixture();
    panel.tabs.set_page(0);
    let source = Target::current(&snapshot, &panel).unwrap();
    let item = panel_item(&snapshot.shared_bank.as_ref().unwrap().pages[0].items[0]);
    let carry = PageCarry::pick(source, &item);
    panel.tabs.set_page(1);
    let request = StashMove {
        item_id: item.id,
        from: StashPlace::Inventory(item.location),
        to: StashPlace::Stash { column: 3, row: 4 },
    };
    (snapshot, panel, carry, request)
}

#[test]
fn shared_arrow_keeps_original_grid_even_below_the_backpack() {
    let (mut snapshot, panel, carry, request) = setup();
    let bank = Arc::make_mut(snapshot.shared_bank.as_mut().unwrap());
    bank.pages[0].withdraw_only = true;
    bank.pages[1].max_deposit = Some(0);
    let dest = Target::current(&snapshot, &panel).unwrap();
    use d2r_ui::stash_tabs::TabsEvent;
    assert!(carry.navigate(&snapshot, &panel, TabsEvent::SelectTab(SHARED)).is_none());
    assert!(carry.navigate(&snapshot, &panel, TabsEvent::SharedPage(0)).is_none());
    let carry = carry.navigate(&snapshot, &panel, TabsEvent::SharedPage(1)).unwrap();
    let action = Request::Move {
        from: Slot { tab: Tab::Shared(0), x: 9, y: 9 },
        to: Slot { tab: Tab::Shared(1), x: 3, y: 4 },
        count: 0,
    };
    let wire = d2_gs::stash::Request { nonce: 1, generation: 77, action: action.clone() };
    assert_eq!(d2_gs::stash::Request::decode(&wire.encode().unwrap()).unwrap(), wire);
    assert_eq!(carry.movement(&snapshot, dest, request), expected(action));
    assert_eq!(dest.movement(&snapshot, request), None);
}

#[test]
fn cross_page_rejects_stale_or_non_grid_endpoints() {
    let (mut snapshot, mut panel, carry, request) = setup();
    let dest = Target::current(&snapshot, &panel).unwrap();
    for to in [
        StashPlace::Stash { column: 9, row: 9 },
        StashPlace::Stash { column: 10, row: 0 },
        StashPlace::Inventory(Location::Bag { column: 0, row: 0 }),
    ] {
        assert_eq!(carry.movement(&snapshot, dest, StashMove { to, ..request }), None);
    }
    assert_eq!(carry.movement(&snapshot, dest, StashMove { item_id: 2, ..request }), None);
    panel.tabs.set_page(0);
    assert_eq!(carry.movement(&snapshot, Target::current(&snapshot, &panel).unwrap(), request), None);
    assert!(panel.tabs.select(PERSONAL));
    assert_eq!(carry.movement(&snapshot, Target::current(&snapshot, &panel).unwrap(), request), None);
    assert!(panel.tabs.select(SHARED));
    panel.tabs.set_page(1);
    panel.set_open(false);
    assert!(carry.navigate(&snapshot, &panel, d2r_ui::stash_tabs::TabsEvent::SharedPage(1)).is_none());
    assert_eq!(Target::current(&snapshot, &panel), None);
    for change in 0..6 {
        let mut changed = snapshot.clone();
        let bank = Arc::make_mut(changed.shared_bank.as_mut().unwrap());
        match change {
            0 => bank.pages[1].withdraw_only = true,
            1 => bank.pages[0].items[0].location = Location::Bag { column: 0, row: 0 },
            2 => bank.pages[1].incomplete_footprints = true,
            3 => bank.pages[0].opened += 1,
            4 => bank.pending = true,
            _ => bank.generation += 1,
        }
        assert_eq!(carry.movement(&changed, dest, request), None);
    }
    Arc::make_mut(snapshot.stash.as_mut().unwrap()).opened += 1;
    assert_eq!(carry.movement(&snapshot, dest, request), None);
}

#[test]
fn cross_page_refuses_duplicate_unique_charm_on_destination_page() {
    let (mut snapshot, panel, carry, request) = setup();
    {
        let bank = Arc::make_mut(snapshot.shared_bank.as_mut().unwrap());
        bank.pages[0].items[0].hover.base_code = Some("cm3".into());
        bank.pages[0].items[0].hover.quality = Some(HoverQuality::Unique);
        bank.pages[1].items[0].hover.base_code = Some("cm3".into());
        bank.pages[1].items[0].hover.quality = Some(HoverQuality::Unique);
    }
    let dest = Target::current(&snapshot, &panel).unwrap();
    assert_eq!(carry.movement(&snapshot, dest, request), None, "cannot move duplicate unique grand charm onto page holding one");

    // Changing destination charm to a different unique charm (`cm1`) allows the move.
    Arc::make_mut(snapshot.shared_bank.as_mut().unwrap()).pages[1].items[0].hover.base_code = Some("cm1".into());
    assert!(carry.movement(&snapshot, dest, request).is_some());
}
