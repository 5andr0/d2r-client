use super::*;

fn record(words: &[(u8, u16)]) -> QuestRecord {
    let mut bytes = [0u8; d2_gs::quest_record::QUEST_RECORD_BYTES];
    for &(q, w) in words {
        bytes[usize::from(q) * 2..usize::from(q) * 2 + 2].copy_from_slice(&w.to_le_bytes());
    }
    QuestRecord::from_bytes(&bytes).unwrap()
}

/// Every quest picked, empty records.
struct World {
    picks: [u8; PICKS],
    game: QuestRecord,
    player: QuestRecord,
    den_step: u8,
}

impl World {
    fn open() -> Self {
        World { picks: [1; PICKS], game: record(&[]), player: record(&[]), den_step: 0 }
    }
    fn facts(&self) -> QuestFacts<'_> {
        QuestFacts { picks: Some(&self.picks), game: Some(&self.game), player: Some(&self.player), den_step: self.den_step }
    }
}

fn hero(now_ms: u64, level: u16) -> HeroFacts {
    HeroFacts { now_ms, level: Some(level), alive: true, quiet: true, speech: false }
}

/// Runs `path` (time ms, level) with 40 ms steps between the given points and returns every decision.
fn walk(v: &mut AreaVoice, w: &World, path: &[(u64, u16)], end_ms: u64) -> Vec<(u64, Decision)> {
    let mut out = Vec::new();
    let mut t = path[0].0;
    while t <= end_ms {
        let level = path.iter().rev().find(|(at, _)| *at <= t).unwrap().1;
        if let Some(d) = v.tick(&hero(t, level), &w.facts()) {
            out.push((t, d));
        }
        t += 40;
    }
    out
}

#[test]
fn selectors_map_to_their_quest_records() {
    let used: Vec<(u8, u8)> = AREA_GROUPS.iter().map(|g| (g.selector, selector_quest(g.selector).unwrap())).collect();
    for (s, q) in [(1, 1), (2, 2), (3, 3), (5, 5), (6, 6), (12, 13), (13, 14), (31, 35), (34, 38), (35, 39), (36, 40)] {
        assert!(used.contains(&(s, q)), "selector {s} -> quest {q}");
    }
    assert_eq!(selector_quest(0), None);
    assert_eq!(selector_quest(7), None);
    assert_eq!(selector_quest(37), None);
}

#[test]
fn every_area_level_has_exactly_one_row() {
    let mut seen = BTreeSet::new();
    for g in &AREA_GROUPS {
        for &l in g.levels {
            assert!(seen.insert(l), "level {l} in two rows");
        }
        assert!((FIRST_COMMAND..=0x53).contains(&g.command));
    }
    assert_eq!(group_of(8).map(|g| g.command), Some(0x29));
    assert_eq!(group_of(120).map(|g| g.command), Some(0x4E));
    assert_eq!(group_of(1), None, "Rogue Encampment");
}

#[test]
fn the_line_plays_after_the_level_settled_for_62_ticks() {
    let w = World::open();
    let mut v = AreaVoice::default();
    let got = walk(&mut v, &w, &[(0, 1), (10_000, 8)], 20_000);
    assert_eq!(got.len(), 1, "{got:?}");
    let (t, d) = got[0];
    assert_eq!(d, Decision::Play { level: 8, command: 0x29 });
    assert!((10_000 + SETTLE_MS..10_000 + SETTLE_MS + 40).contains(&t), "probe at {t}");
    assert_eq!(SETTLE_MS, 2480);
}

#[test]
fn a_short_visit_is_not_probed() {
    let w = World::open();
    let mut v = AreaVoice::default();
    // Blood Moor for 2 s only, then back to the camp.
    let got = walk(&mut v, &w, &[(0, 1), (5_000, 2), (7_000, 1)], 15_000);
    assert!(got.is_empty(), "{got:?}");
    // The next real visit still plays.
    let got = walk(&mut v, &w, &[(15_040, 2)], 20_000);
    assert_eq!(got.iter().map(|(_, d)| *d).collect::<Vec<_>>(), [Decision::Play { level: 2, command: 0x2F }]);
}

#[test]
fn one_line_per_row_per_game() {
    let w = World::open();
    let mut v = AreaVoice::default();
    // Blood Moor, Cold Plains (same row), the Den, Blood Moor again, the Den again.
    let got = walk(&mut v, &w, &[(0, 2), (5_000, 3), (10_000, 8), (15_000, 2), (20_000, 8)], 25_000);
    let plays: Vec<_> = got.iter().map(|(_, d)| *d).collect();
    assert_eq!(plays, [Decision::Play { level: 2, command: 0x2F }, Decision::Play { level: 8, command: 0x29 }]);
    // A new game starts over.
    let mut v = AreaVoice::default();
    assert_eq!(walk(&mut v, &w, &[(0, 3)], 3_000).len(), 1);
}

#[test]
fn a_failed_check_uses_up_the_row() {
    let mut w = World::open();
    w.picks[1] = 0; // Den of Evil not picked yet (before Akara's speech)
    let mut v = AreaVoice::default();
    let got = walk(&mut v, &w, &[(0, 2)], 3_000);
    assert_eq!(got.iter().map(|(_, d)| *d).collect::<Vec<_>>(), [Decision::Skipped { level: 2, command: 0x2F, why: "quest not picked" }]);
    // Picked later in the same game: the wilderness row stays used up, the Den row is fresh.
    w.picks[1] = 1;
    let got = walk(&mut v, &w, &[(3_040, 4), (8_000, 8)], 12_000);
    assert_eq!(got.iter().map(|(_, d)| *d).collect::<Vec<_>>(), [Decision::Play { level: 8, command: 0x29 }]);
}

#[test]
fn quest_gates() {
    let den = |w: &World| w.facts().available(1);
    let mut w = World::open();
    assert_eq!(den(&w), Ok(()));
    w.den_step = 4;
    assert_eq!(den(&w), Ok(()));
    w.den_step = 5;
    assert_eq!(den(&w), Err("Den of Evil step 5 or later"));
    w.den_step = 0;
    w.player = record(&[(1, 1 << 0)]);
    assert_eq!(den(&w), Err("quest completed"));
    w.player = record(&[(1, 1 << 1)]);
    assert_eq!(den(&w), Err("reward pending"));
    w.player = record(&[(1, 1 << 14)]);
    assert_eq!(den(&w), Err("quest closed in this game"));
    w.player = record(&[(1, 1 << 2)]); // started: still open
    assert_eq!(den(&w), Ok(()));
    w.game = record(&[(1, 1 << 13)]);
    assert_eq!(den(&w), Err("quest just completed in this game"));
    // The step rule is the Den's alone; selectors read their own quest record.
    let mut w = World::open();
    w.den_step = 9;
    w.player = record(&[(39, 1)]);
    assert_eq!(w.facts().available(2), Ok(()));
    assert_eq!(w.facts().available(35), Err("quest completed"), "Rite of Passage is record 39");
    assert_eq!(w.facts().available(36), Ok(()));
    // Missing inputs read as unavailable.
    let w = World::open();
    assert_eq!(QuestFacts { picks: None, ..w.facts() }.available(1), Err("no quest picks (0x5E) yet"));
    assert_eq!(QuestFacts { game: None, ..w.facts() }.available(1), Err("no game quest flags (0x29) yet"));
    assert_eq!(QuestFacts { player: None, ..w.facts() }.available(1), Err("no player quest record (0x28) yet"));
}

#[test]
fn hero_gates_use_up_the_row() {
    let w = World::open();
    for (alive, quiet, speech, why) in [(false, true, false, "hero dead"), (true, false, false, "hero voice in the last 62 ticks"), (true, true, true, "speech playing")] {
        let mut v = AreaVoice::default();
        let mut got = Vec::new();
        for t in (0..6_000).step_by(40) {
            let h = HeroFacts { now_ms: t, level: Some(120), alive, quiet, speech };
            got.extend(v.tick(&h, &w.facts()));
        }
        assert_eq!(got, [Decision::Skipped { level: 120, command: 0x4E, why }]);
    }
}

#[test]
fn quest_picks_come_from_0x5e() {
    let mut v = AreaVoice::default();
    v.on_frame(&[0x5E; 10]);
    assert!(v.picks().is_none(), "short frame");
    let mut f = vec![0u8; 1 + PICKS];
    f[0] = 0x5E;
    f[2] = 1;
    v.on_frame(&f);
    assert_eq!(v.picks().map(|p| (p[0], p[1], p[2])), Some((0, 1, 0)));
    v.on_frame(&[0x5D, 1, 2, 3, 4, 5]);
    assert_eq!(v.picks().map(|p| p[1]), Some(1));
}

#[test]
fn den_step_follows_0x52_and_the_den_counter() {
    use d2_gs::quest_status::{QuestLogStatus, QuestStatusMessage};
    let mut q = QuestStatusState::new();
    let mut v = AreaVoice::default();
    let mut status = [0u8; d2_gs::quest_status::QUEST_STATUS_ENTRIES];
    status[1] = 2;
    q.on_log_status(&QuestLogStatus { status });
    let player = record(&[(1, 1 << 2)]);
    q.on_player_record(&player);
    v.feed_quests(&q, Some(&player));
    assert_eq!(v.den_step(), 2);
    // A Den counter message (flags 0x20) writes the Den step with the log closed.
    q.on_status(&QuestStatusMessage { quest_id: 1, flags: 0x20, state: 3, count: 4 });
    v.feed_quests(&q, Some(&player));
    assert_eq!(v.den_step(), 3);
    // An ordinary status message with the log closed changes nothing.
    q.on_status(&QuestStatusMessage { quest_id: 1, flags: 0, state: 7, count: 0 });
    v.feed_quests(&q, Some(&player));
    assert_eq!(v.den_step(), 3);
}
