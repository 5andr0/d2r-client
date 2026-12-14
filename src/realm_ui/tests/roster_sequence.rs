//! A receipt can match the reopened file while disagreeing with the roster
//! that is about to be committed. No timers, concurrent writers or game host.
use super::super::{roster, was_prebuilt};
use super::{CASES, Scratch, image, installed, pairs, seal, worker};
use crate::open_game::{GAME_EXIT, SaveSink};
use d2_gs::d2gs_messages::ServerMessage;
use d2_gs::open_game::return_parts;

#[test]
#[ignore = "installed classic 93847 return sequence with isolated TEMP"]
fn selected_receipt_cannot_restore_an_older_look_over_a_fresh_listing() {
    check_selected_receipt(b"93847");
}

#[test]
#[ignore = "installed classic 95032 return sequence with isolated TEMP"]
fn selected_receipt_cannot_restore_an_older_look_over_a_fresh_listing_95032() {
    check_selected_receipt(b"95032");
}

fn check_selected_receipt(expected_build: &[u8; 5]) {
    let (_, items) = installed(expected_build);
    let dir = Scratch::new("sequence");
    let hero = CASES[2];
    let mut peer = hero;
    peer.name = "Echo";
    let original = image(&hero, &items);
    let other = image(&peer, &items);
    dir.put(hero.name, &original);
    dir.put(peer.name, &other);
    let source = worker::TcpipSaves::In(vec![dir.0.clone()]);
    let (listed, cold) = source.entry();
    let [chosen, neighbor] = listed.as_slice() else {
        panic!("expected exactly two synthetic saves")
    };
    assert_eq!(
        (chosen.row.name.as_str(), neighbor.row.name.as_str()),
        (hero.name, peer.name)
    );
    assert_eq!(chosen.max_difficulty(), 0);
    assert_eq!(cold.len(), 2);
    let opened = roster(&cold);
    for look in &cold {
        assert_eq!(look.worn, pairs(hero.codes));
    }

    let finish = || {
        let sink = SaveSink::for_upload(chosen.path.clone(), &original);
        sink.left();
        for part in return_parts(&original) {
            sink.frame(&ServerMessage::SavePart(part).encode());
        }
        sink.frame(&[GAME_EXIT]);
        assert_eq!(sink.report().written, 1);
        sink
    };
    let (stable, ok) = source.split_return_for_test(&listed, chosen, finish(), |rows| assert_eq!(rows, &listed[..]));
    assert_eq!(stable, listed);
    assert_eq!(ok.len(), 2);
    assert!(was_prebuilt(&roster(&ok)[0], &opened));
    for look in &ok {
        assert_eq!(look.worn, pairs(hero.codes));
    }

    // Same name, level, class, path and compact components. The new list
    // sees a different trophy and tint, and a new difficulty on the hero.
    let replacement = |mut c: super::Case| {
        c.codes[3] = "ne2";
        let mut bytes = image(&c, &items);
        bytes[152] = 0xff;
        if c.name == hero.name {
            bytes[37] = 10;
        }
        seal(&mut bytes);
        bytes
    };
    let latest = replacement(hero);
    let latest_peer = replacement(peer);
    assert_eq!(latest[136..147], original[136..147]);
    assert_ne!(latest[152], original[152]);

    let sink = finish();
    dir.put(hero.name, &latest);
    dir.put(peer.name, &latest_peer);
    let (fresh, recovered) = source.entry();
    assert_eq!(fresh[0].max_difficulty(), 2);
    assert_eq!(fresh[1], *neighbor);
    let mut codes = hero.codes;
    codes[3] = "ne2";
    for look in &recovered {
        assert_eq!(look.worn, pairs(codes));
    }
    let (rows, looks) = source.split_return_for_test(&listed, chosen, sink, |rows| {
        assert_eq!(rows, &fresh[..]);
        // Restore the exact final bytes after enumeration. A receipt-only
        // comparison now succeeds despite the intervening header change.
        dir.put(hero.name, &original);
        dir.put(peer.name, &other);
    });
    assert_eq!(rows, fresh);
    assert_eq!(looks.len(), 2);
    assert_eq!(looks[1].name, peer.name);
    assert!(looks[1].worn.is_empty());
    assert_eq!(looks[1].colors, [0xff; 11]);
    assert_eq!(looks[0].name, hero.name);
    assert!(
        !was_prebuilt(&roster(&looks)[0], &opened),
        "fresh row reused the old stage hero"
    );
    assert!(looks[0].worn.is_empty(), "receipt belongs to the previous header");
    assert_ne!(looks[0].colors, cold[0].colors, "old tint on the new difficulty row");
}
