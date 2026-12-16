//! AUTHORED fixtures (rows shaped like the installed `IsDoor` records; values from the module notes). The installed
//! check is in `portal_pick_tests::portal_installed_doors_stairs_and_loops`.
use super::*;

/// A door row: modes 0 (closed) and 3 block, 1 and 2 do not... except mode 1 keeps the collision through the
/// transition (set by the code, not the column). Selectable 0 and 2.
fn row(record: u16, open_frames: i32, close_frames: i32) -> DoorRow {
    DoorRow {
        record,
        frames: [1, open_frames, 1, close_frames, 1, 1, 1, 1],
        delta: [256; 8],
        start: [0; 8],
        has_collision: [true, true, false, true, false, false, true, false],
        blocks_light: [true, true, false, true, false, false, true, false],
        selectable: [true, false, true, false, false, false, false, false],
        size: [2, 3],
        name_offset: -70,
        blocks_vis: true,
        block_missile: false,
    }
}

fn states() -> DoorStates {
    // 15 DoorWoodenLeft (instant), 24 a gate with a 3-frame transition each way, 229 SlimeDoor (14 frames).
    DoorStates::new(BTreeMap::from([(15, row(15, 1, 1)), (24, row(24, 3, 3)), (229, row(229, 14, 1))]))
}

fn sounds(s: &mut DoorStates) -> Vec<&'static str> {
    s.take_sounds().into_iter().map(|x| x.sound).collect()
}

#[test]
fn door_rows_read_the_isdoor_records_only() {
    let mut h = String::from("Name\tIsDoor\tSizeX\tSizeY\tNameOffset\tBlocksVis\tBlockMissile");
    for p in ["FrameCnt", "FrameDelta", "Start", "HasCollision", "BlocksLight", "Selectable"] {
        for m in 0..8 {
            h.push_str(&format!("\t{p}{m}"));
        }
    }
    let line = |name: &str, door: u8, f1: i32| {
        let mut l = format!("{name}\t{door}\t2\t3\t-70\t1\t0");
        for (p, v) in [("f", [1, f1, 1, 1, 1, 1, 1, 1]), ("d", [256; 8]), ("s", [0; 8]), ("c", [1, 1, 0, 1, 0, 0, 1, 0]), ("l", [1, 1, 0, 1, 0, 0, 1, 0]), ("x", [1, 0, 1, 0, 0, 0, 0, 0])] {
            let _ = p;
            for x in v {
                l.push_str(&format!("\t{x}"));
            }
        }
        l
    };
    let text = format!("{h}\r\n{}\r\n{}\r\nExpansion\r\n{}\r\n", line("Chest", 0, 1), line("DoorA", 1, 3), line("DoorB", 1, 1));
    let rows = door_rows(&text).unwrap();
    assert_eq!(rows.keys().copied().collect::<Vec<_>>(), [1, 2], "the Expansion separator is no record");
    assert_eq!(rows[&1], DoorRow { record: 1, ..row(1, 3, 1) });
    assert!(door_rows("Name\tIsDoor\r\n").is_err(), "a missing column is an error");
}

#[test]
fn door_instant_door_opens_and_closes_from_the_server_mode() {
    let mut s = states();
    assert!(s.assign(7, 15, [100, 200], 0));
    let d = *s.door(7).unwrap();
    assert!(d.blocked && d.targetable && !d.shadow, "{d:?}");
    assert!(sounds(&mut s).is_empty(), "the first update only records the mode");
    assert_eq!(s.label(7), Some(("Door", -70)));
    assert_eq!(s.blocked(), vec![([99, 199, 2, 3], true, false)], "SizeX x SizeY from (x - SizeX / 2, y - SizeY / 2)");
    // FrameCnt1 = 1: mode 2 is taken as sent, the collision freed at once.
    assert!(s.set_mode(7, 2, true));
    assert_eq!((s.mode(7), s.door(7).unwrap().blocked, s.door(7).unwrap().shadow), (Some(2), false, true));
    assert_eq!(sounds(&mut s), ["object_door_wood_open"]);
    assert_eq!(s.label(7), Some(("ODoor", -70)));
    assert!(s.blocked().is_empty());
    // FrameCnt3 = 1: mode 0 as sent, blocked again.
    assert!(s.set_mode(7, 0, true));
    assert_eq!((s.mode(7), s.door(7).unwrap().blocked), (Some(0), true));
    assert_eq!(sounds(&mut s), ["object_door_wood_close"]);
    // The same mode again: no change, no sound; the targetable byte is still taken.
    assert!(s.set_mode(7, 0, false));
    assert!(sounds(&mut s).is_empty());
    assert_eq!(s.label(7), None, "untargetable: no hover name");
    assert!(!s.set_mode(7, 8, true), "mode out of range");
    assert!(!s.set_mode(99, 2, true), "no live door");
}

#[test]
fn door_transition_runs_on_the_client_tick() {
    let mut s = states();
    s.assign(9, 24, [10, 10], 0);
    // FrameCnt1 = 3: the client's own mode 1, untargetable, still blocking; table entry 1 is none for a gate.
    assert!(s.set_mode(9, 2, true));
    let d = *s.door(9).unwrap();
    assert_eq!((d.mode, d.targetable, d.blocked), (1, false, true));
    assert!(sounds(&mut s).is_empty());
    // Frames 0 -> 1 -> 2 (= FrameCnt1 - 1) take two ticks; the third toggles to 2. 119 ms = 2 ticks, 39 ms carried.
    assert!(!s.advance_ms(119));
    assert_eq!(s.mode(9), Some(1));
    assert!(s.advance_ms(1));
    let d = *s.door(9).unwrap();
    assert_eq!((d.mode, d.targetable, d.blocked), (2, true, false));
    assert_eq!(sounds(&mut s), ["object_door_gate_open"]);
    // Closing (FrameCnt3 = 3): mode 3 from frame Start0 (0), blocked and untargetable at once; the countdown is at 0
    // already, so the next tick switches to mode 0.
    assert!(s.set_mode(9, 0, true));
    let d = *s.door(9).unwrap();
    assert_eq!((d.mode, d.targetable, d.blocked), (3, false, true));
    assert!(s.tick());
    assert_eq!(s.mode(9), Some(0));
    assert_eq!(sounds(&mut s), ["object_door_gate_close"]);
    assert!(!s.tick(), "nothing in transition");
}

#[test]
fn door_slime_door_plays_its_transition_entries_and_long_stalls_are_capped() {
    let mut s = states();
    s.assign(3, 229, [0, 0], 0);
    s.set_mode(3, 2, true);
    assert_eq!(sounds(&mut s), ["object_door_slime"], "slime table entry 1 (mode 1)");
    // 13 frames to go: a 10 s stall runs at most 64 ticks and finishes it.
    assert!(s.advance_ms(10_000));
    assert_eq!(s.mode(3), Some(2));
    assert!(sounds(&mut s).is_empty(), "slime table entry 2 is none");
    // A non-door record is no door; a re-assign as one drops the old state.
    assert!(!s.assign(3, 1, [0, 0], 0));
    assert_eq!(s.mode(3), None);
}

#[test]
fn door_tables_by_record() {
    assert_eq!(mode_sound(15, 2), Some("object_door_wood_open"));
    assert_eq!(mode_sound(13, 0), Some("object_door_metal_close"));
    assert_eq!(mode_sound(27, 1), Some("object_door_wood_open"), "record 27 opens on entry 1");
    assert_eq!(mode_sound(91, 1), Some("object_door_stone"));
    assert_eq!(mode_sound(192, 1), Some("object_teleportpad"));
    assert_eq!(mode_sound(304, 2), Some("object_teleportpad"));
    assert_eq!(mode_sound(305, 1), Some("object_teleportpad"));
    assert_eq!(mode_sound(306, 2), Some("object_teleportpad"));
    assert_eq!(mode_sound(194, 1), Some("object_stairs"));
    assert_eq!(mode_sound(194, 2), None);
    assert_eq!(mode_sound(59, 1), None, "the town portal open sound has its own path");
    assert_eq!(mode_sound(15, 9), None);
    assert_eq!([0, 1, 2, 3, 4, 5, 6].map(door_label_key), ["Door", "ODoor", "ODoor", "ODoor", "BlockedDoor", "BlockedDoor", "LockedDoor"]);
}

#[test]
fn well_fountain4_stash_and_trapped_soul_mode_sounds_resolve() {
    // All 14 OperateFn=22 wells (including Act II Fountain4 record 118) play object_well on Drink 1 & Drink 2, silent on refill.
    for rec in [111u16, 113, 115, 118, 130, 132, 137, 138, 322, 426, 493, 498, 513, 519] {
        assert_eq!(mode_sound(rec, 0), None, "well {rec} Neutral");
        assert_eq!(mode_sound(rec, 1), Some("object_well"), "well {rec} Drink 1");
        assert_eq!(mode_sound(rec, 2), Some("object_well"), "well {rec} Drink 2");
    }
    // Act III hidden stash uses audible object_stash_jungle_2 (not silent none.flac redirect object_stash_jungle_1).
    for rec in [185u16, 205, 463, 516, 517] {
        assert_eq!(mode_sound(rec, 1), Some("object_stash_jungle_2"), "stash {rec}");
    }
    // CASC combined.timelines PlaySoundById rows for ExplodingCow and Act IV Trapped Souls.
    assert_eq!(mode_sound(250, 1), Some("gore_heavy_short_hd1"));
    assert_eq!(mode_sound(380, 1), Some("object_jack_in_the_box_hd"));
    assert_eq!(mode_sound(381, 1), Some("object_jack_in_the_box_hd"));
    assert_eq!(mode_sound(383, 1), Some("object_damned_v1_hd"));
    assert_eq!(mode_sound(384, 1), Some("object_damned_v2_hd"));
    // Worldstone Chamber / Destruction's End portals use Loop=1 mode_audio in portal_pick, never one-shot mode_sound.
    for rec in [563u16, 565, 566, 569] {
        assert_eq!(mode_sound(rec, 1), None, "portal {rec} mode 1 must not play Loop=1 as one-shot");
        assert_eq!(mode_sound(rec, 2), None, "portal {rec} mode 2 must not play Loop=1 as one-shot");
    }
    assert_eq!(mode_sound(558, 1), Some("quest_anyasteam"));
}
