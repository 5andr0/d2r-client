//! Protocol 1 gives the seat on joins and departures, but only the name on saves.
use super::GameLog;

#[test]
fn seat_reuse_discards_the_old_departure_and_keeps_raw_history() {
    let mut game = GameLog::default();
    game.join(0, "Keeper");
    game.join(1, "Hero");
    game.save("Hero", 900, "leave");
    game.leave(1, "Hero", "left");
    game.save("Keeper", 900, "checkpoint");
    game.join(1, "Hero");
    assert_eq!(game.departed("Hero"), None);
    game.leave(0, "Hero", "dropped"); // wrong seat
    assert_eq!(game.departed("Hero"), None);
    game.save("Hero", 950, "leave");
    game.leave(1, "Hero", "ended");
    assert_eq!(game.departed("hero").as_deref(), Some("ended"));
    assert_eq!(game.saves_of("Hero"), 2);
    assert_eq!(game.local_sends("Hero", 1), 1);
    assert_eq!(game.local_sends("Keeper", 0), 1);
    assert_eq!(game.departed("Keeper"), None);
}

#[test]
fn a_successor_cannot_turn_an_earlier_clean_return_into_an_undercount() {
    let mut game = GameLog::default();
    game.join(0, "Keeper");
    game.join(1, "Hero");
    game.save("Hero", 900, "leave");
    game.leave(1, "Hero", "left");
    game.join(2, "Hero");
    game.save("Hero", 900, "checkpoint");
    game.save("Hero", 900, "end");
    game.leave(2, "Hero", "ended");
    assert_eq!(game.local_sends("Hero", 1), 1);
    // One send cannot explain two successful local writes.
    assert_eq!(game.local_sends("Hero", 2), 2);
    assert_eq!(game.saves_of("Hero"), 3);
}

#[test]
fn overlapping_names_do_not_share_counts_or_departures() {
    let mut game = GameLog::default();
    game.join(1, "Hero");
    game.join(2, "hERO");
    game.save("Hero", 1000, "checkpoint");
    game.save("hERO", 1000, "leave");
    game.leave(2, "hERO", "left");
    assert_eq!(game.departed("Hero"), None);
    game.save("Hero", 1000, "leave");
    game.leave(1, "Hero", "ended");
    assert_eq!(game.local_sends("Hero", 1), 2);
    assert_eq!(game.local_sends("hERO", 1), 1);
    assert_eq!(game.departed("Hero").as_deref(), Some("ended"));
    assert_eq!(game.saves_of("Hero"), 3);
}

#[test]
fn indistinguishable_simultaneous_sends_are_never_charged_twice() {
    let mut game = GameLog::default();
    game.join(1, "Hero");
    game.join(2, "Hero");
    game.save("Hero", 900, "checkpoint");
    game.leave(2, "Hero", "left");
    assert_eq!(game.departed("Hero"), None);
    game.save("Hero", 900, "leave");
    game.leave(1, "Hero", "ended");
    assert_eq!(game.local_sends("Hero", 1), 1);
    assert_eq!(game.saves_of("Hero"), 2);
}

#[test]
fn a_short_guest_visit_cannot_mask_an_impossible_local_count() {
    let mut game = GameLog::default();
    game.join(1, "Hero");
    game.leave(1, "Hero", "dropped");
    game.join(2, "Hero");
    game.save("Hero", 900, "checkpoint");
    game.save("Hero", 900, "leave");
    game.leave(2, "Hero", "left");
    assert_eq!(game.local_sends("Hero", 1), 2);
}

#[test]
fn a_folded_predecessor_cannot_mask_an_exact_local_shortfall() {
    let mut game = GameLog::default();
    game.join(1, "hERO");
    game.save("hERO", 900, "leave");
    game.leave(1, "hERO", "left");
    game.join(1, "Hero");
    assert_eq!(game.departed("Hero"), None);
    game.save("Hero", 900, "checkpoint");
    game.save("Hero", 900, "leave");
    game.leave(1, "Hero", "left");
    assert_eq!(game.local_sends("Hero", 1), 2);
    assert_eq!(game.saves_of("Hero"), 3);
}

#[test]
fn two_ordinary_leaves_in_one_game_count_only_one_visit() {
    for periodic in [false, true] {
        let mut game = GameLog::default();
        game.join(0, "Alpha");
        // Alpha keeps this game open while Beta leaves and later reuses the seat.
        for _ in 0..2 {
            game.join(1, "Beta");
            assert_eq!(game.departed("Beta"), None);
            if periodic {
                game.save("Alpha", 816, "periodic");
                game.save("Beta", 816, "periodic");
            }
            game.save("Beta", 816, "leave");
            assert_eq!(game.departed("Beta"), None);
            game.leave(1, "Beta", "left");
            assert_eq!(game.departed("Beta").as_deref(), Some("left"));
            game.save("Alpha", 816, "checkpoint");
            assert_eq!(game.departed("Alpha"), None);
        }
        game.save("Alpha", 816, "end");
        game.leave(0, "Alpha", "ended");

        // One local write covers an ordinary leave. If both visits also sent
        // a periodic save, either possible local visit is one write short.
        let per_visit = if periodic { 2 } else { 1 };
        assert_eq!(game.saves_of("Beta"), 2 * per_visit);
        assert_eq!(game.local_sends("Beta", 1), per_visit);
        assert_eq!(game.local_sends("Alpha", 1), 2 * per_visit + 1);
    }
}
