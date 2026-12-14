//! impact: missile HitSound through the sounds.txt `Compound` receiver join and the voice admission.
//! Admission, pressure and join-window tests run without a game. The 30 Hz grouped cases and
//! the checks for the old de-duplication rule and Compound 0 require an installed game.

use super::monster_tests::{serial, HISTORY};
use super::*;

fn act(voice: u64, row: usize, base: usize, start: u32, priority: i64) -> Act {
    Act { voice, row, base, start, priority, stopping: false }
}

/// Pure: the admission's normal and pressure branches, the pressure step and the join window.
#[test]
fn impact_pure_admission_pressure_join() {
    // Normal mode (pressure 0): the oldest active voice of the same selected variant.
    let old = [act(1, 10, 9, 100, 100)];
    assert!(admit(&act(0, 10, 9, 101, 100), "x_impact", &old, 0).is_err(), "same variant 1 tick later, equal priority");
    assert!(admit(&act(0, 10, 9, 100, 100), "x_impact", &old, 0).is_err(), "same variant, same tick");
    assert!(admit(&act(0, 10, 9, 102, 100), "x_impact", &old, 0).is_ok(), "2 ticks: admitted (< 2 refuses)");
    assert!(admit(&act(0, 10, 9, 101, 101), "x_impact", &old, 0).is_ok(), "higher candidate priority");
    assert!(admit(&act(0, 11, 9, 100, 100), "x_impact", &old, 0).is_ok(), "another variant of the group");
    let stopping = [Act { stopping: true, ..old[0] }];
    assert!(admit(&act(0, 10, 9, 100, 100), "x_impact", &stopping, 0).is_ok(), "a stopping voice does not refuse");
    // Only the OLDEST voice of the variant is compared: an older one 10 ticks back admits even with a newer one.
    let two = [act(1, 10, 9, 90, 100), act(2, 10, 9, 100, 100)];
    assert!(admit(&act(0, 10, 9, 100, 100), "x_impact", &two, 0).is_ok(), "oldest voice decides");
    // u32 difference: a candidate before the old start wraps and admits.
    assert!(admit(&act(0, 10, 9, 99, 100), "x_impact", &old, 0).is_ok(), "wrapping difference");

    // Pressure mode: the sound group, window 10 for impact / hit / attack / death names, else 4, leeway 75.
    let g = [act(1, 20, 9, 95, 30)];
    assert!(admit(&act(0, 21, 9, 105, 100), "paladin_holybolt_impact_hd_1", &g, 50).is_err(), "group, 10 ticks, 30 >= 25");
    assert!(admit(&act(0, 21, 9, 106, 100), "paladin_holybolt_impact_hd_1", &g, 50).is_ok(), "11 ticks: outside W 10");
    assert!(admit(&act(0, 21, 9, 100, 106), "paladin_holybolt_impact_hd_1", &g, 50).is_ok(), "30 < P 31");
    assert!(admit(&act(0, 21, 9, 99, 100), "monster_neutral", &g, 50).is_err(), "other names: W 4, 4 ticks");
    assert!(admit(&act(0, 21, 9, 100, 100), "monster_neutral", &g, 50).is_ok(), "other names: W 4, 5 ticks");
    assert!(admit(&act(0, 21, 8, 100, 100), "x_impact", &g, 50).is_ok(), "another group");
    for k in ["IMPACT", "a_hit", "attack_b", "death"] {
        assert!(admit(&act(0, 21, 9, 105, 100), k, &g, 1).is_err(), "{k}: W 10");
    }
    assert!(admit(&act(0, 21, 9, 95, 50), "x", &[act(1, 20, 9, 95, 0)], 1).is_err(), "P = 0: any priority");

    // Pressure step: 44 slots; > 0.85 busy (38 voices) and average >= 100 raise by 12 up to 125, else -1 down to 0.
    let v = |n: usize, pri: i64| (0..n).map(|i| act(i as u64, i, i, 0, pri)).collect::<Vec<_>>();
    assert_eq!(press_step(0, &v(38, 100), 44), 12, "38/44 = 0.864");
    assert_eq!(press_step(0, &v(37, 100), 44), 0, "37/44 = 0.841");
    assert_eq!(press_step(5, &v(37, 100), 44), 4);
    assert_eq!(press_step(5, &v(44, 99), 44), 4, "average 99");
    assert_eq!(press_step(120, &v(44, 255), 44), 125, "capped");

    // Join window in counter ticks.
    assert!(joins(3, 103, 100) && !joins(3, 104, 100), "Compound 3");
    assert!(joins(4, 104, 100) && !joins(4, 105, 100), "Compound 4");
    assert!(joins(-1, 100_000, 100), "Compound < 0: any age");
    assert!(!joins(0, 100, 100), "Compound 0 never joins");
    assert!(!joins(4, 99, 100), "an instance whose start is still ahead (row Delay) wraps and does not join");
}

/// One report: (viewer frame at 30 Hz, route, missile, label).
type Report = (u32, Side, &'static str, &'static str);

/// Return voice start frames and rows for a 30 Hz report sequence. Advance by multiples
/// of six frames (five counter ticks) to preserve tick phase and monotonic simulation time.
fn run(a: &mut Audio, name: &str, reports: &[Report]) -> Vec<(u32, String)> {
    HISTORY.lock().unwrap().clear();
    let p = [1000.0f32, 0.0, 1000.0];
    let dt = 1.0f32 / 30.0;
    let step = dt as f64;
    let first = reports.iter().map(|r| r.0).min().unwrap();
    let last = reports.iter().map(|r| r.0).max().unwrap();
    let now = (a.time * 30.0).ceil() as u32 + 3;
    let shift = if first >= now + 2 { 0 } else { (now + 2 - first).div_ceil(6) * 6 };
    for f in (first - 2)..=(last + 2) {
        let t = (f + shift) as f64 / 30.0 + 1e-6;
        for (k, (rf, side, missile, label)) in reports.iter().enumerate() {
            if *rf == f {
                let world = [1000.0 + 10.0 * (k % 7) as f32, 0.0, 1020.0];
                a.pending.push((t - 1e-7, Then::Impact { what: format!("t1259 f{} {label} #{k}", f + shift), name: name.to_owned(), emit: Some(Emit::At(world)), missile: (*missile).to_owned(), side: *side }));
            }
        }
        a.time = t - step;
        a.tick(p, dt);
    }
    let h = HISTORY.lock().unwrap().clone();
    h.iter()
        .filter(|(_, e, ..)| e.starts_with("t1259 "))
        .map(|(_, e, s, _)| (e[7..].split(' ').next().unwrap().parse::<u32>().unwrap() - shift, s.clone()))
        .collect()
}

fn open(tag: &str) -> Audio {
    d2r_assets::casc::CascSource::locate().unwrap_or_else(|e| panic!("impact {tag}: no installed game ({})", e.0));
    let wav = std::env::temp_dir().join(format!("sound-impact-{tag}.wav")).display().to_string();
    let mut a = Audio::open(Kind::Capture(wav)).unwrap_or_else(|e| panic!("open: {e}"));
    a.impact = true;
    a.pair_on = true;
    a.press = 0;
    a
}

/// Necromancer Teeth on a Fallen pack produces 19 registry hits on distinct victims and 15
/// missile-side contact reports one frame after them. HitSound paladin_holybolt_impact_1 -> HD group
/// paladin_holybolt_impact_hd_1..6, Compound 4.
const TEETH_REGISTRY: [u32; 19] = [234, 236, 243, 252, 261, 261, 262, 265, 269, 270, 271, 272, 282, 282, 285, 285, 290, 330, 331];
const TEETH_CONTACT: [u32; 15] = [235, 237, 244, 253, 262, 263, 266, 270, 271, 272, 283, 286, 291, 331, 332];
/// Compound 4 on 25 Hz ticks floor(frame * 25 / 30): instances at ticks 195, 202, 210, 217, 224, 235, 241, 275.
const TEETH_VOICES: [u32; 8] = [234, 243, 252, 261, 269, 282, 290, 330];
/// De-duplication by name and 25 Hz frame yields 14 voices.
const TEETH_OLD: [u32; 14] = [234, 236, 243, 252, 261, 263, 265, 269, 271, 282, 285, 290, 330, 332];

fn teeth(registry: bool, contact: bool) -> Vec<Report> {
    let mut r: Vec<Report> = Vec::new();
    if registry {
        r.extend(TEETH_REGISTRY.iter().map(|f| (*f, Side::Registry, "teeth", "registry")));
    }
    if contact {
        r.extend(TEETH_CONTACT.iter().map(|f| (*f, Side::Contact, "teeth", "contact")));
    }
    // In the same frame the earlier hit's contact report precedes the registry report.
    r.sort_by_key(|x| (x.0, x.1 == Side::Registry));
    r
}

/// Compound 4 yields eight instances for registry reports alone and for both routes
/// with pairing on or off. Distinct victims in one window share a voice.
#[test]
fn impact_grouped_teeth_r1() {
    let _serial = serial();
    let mut a = open("teeth");
    let name = a.missile_row("teeth").and_then(|r| r.hit).expect("missiles.txt teeth HitSound");
    assert_eq!(name, "paladin_holybolt_impact_1");
    let r = a.bank.resolve(&name).unwrap();
    assert_eq!(a.bank.rows[r.base].compound, 4, "HD group {} Compound", a.bank.rows[r.base].sound);
    let mut results = Vec::new();
    for (label, reg, con, pair) in [("registry only", true, false, true), ("both routes, pairing", true, true, true), ("both routes, no pairing", true, true, false)] {
        a.pair_on = pair;
        let got = run(&mut a, &name, &teeth(reg, con));
        let frames: Vec<u32> = got.iter().map(|g| g.0).collect();
        eprintln!("impact teeth {label}: {} voice(s) at frames {frames:?} rows {:?}", got.len(), got.iter().map(|g| &g.1).collect::<Vec<_>>());
        assert!(got.iter().all(|g| g.1.starts_with("paladin_holybolt_impact_hd")), "{got:?}");
        results.push((label, frames));
        // Let the voices of this pass end before the next pass (a fresh window).
        for _ in 0..90 {
            a.tick([1000.0, 0.0, 1000.0], 1.0 / 30.0);
        }
    }
    for (label, frames) in results {
        assert_eq!(frames, TEETH_VOICES, "{label}");
    }
}

/// The old name and 25 Hz frame rule restores the 14-voice result.
#[test]
fn impact_donor_old_dedup_switch() {
    let _serial = serial();
    let mut a = open("teeth-old");
    a.impact = false;
    let got = run(&mut a, "paladin_holybolt_impact_1", &teeth(true, true));
    let frames: Vec<u32> = got.iter().map(|g| g.0).collect();
    eprintln!("impact donor (switch off) teeth: {} voice(s) at frames {frames:?}", got.len());
    assert_eq!(frames, TEETH_OLD);
}

/// Grouped: the Fallen Shaman shafire1 HitSound sorceress_firebolt_impact_1 -> HD group
/// sorceress_firebolt_impact_hd1..7, Compound 3.
/// - Hostile Shamans produce three voices at frames 226, 266 and 270. Frame 271 joins 270.
/// - A revived Shaman's registry report at 549 and companion end at 551 share one voice.
/// - Separate registry reports at 549 and 720 produce two voices.
#[test]
fn impact_grouped_shaman_r1_r2() {
    let _serial = serial();
    let mut a = open("shaman");
    let name = a.missile_row("shafire1").and_then(|r| r.hit).expect("missiles.txt shafire1 HitSound");
    assert_eq!(name, "sorceress_firebolt_impact_1");
    let r = a.bank.resolve(&name).unwrap();
    assert_eq!(a.bank.rows[r.base].compound, 3, "HD group {} Compound", a.bank.rows[r.base].sound);
    let c = |f: u32| (f, Side::Contact, "shafire1", "contact");
    let g = |f: u32| (f, Side::Registry, "shafire1", "registry");
    let cases: [(&str, Vec<Report>, Vec<u32>, bool); 5] = [
        ("hostile r1/r2", vec![c(226), c(266), c(270), c(271)], vec![226, 266, 270], true),
        ("revived r1 (companion double), pairing", vec![g(549), c(551)], vec![549], true),
        ("revived r1 (companion double), no pairing", vec![g(549), c(551)], vec![549], false),
        ("revived r2 (producer fix)", vec![g(549), g(720)], vec![549, 720], true),
        ("revived r2 (producer fix), no pairing", vec![g(549), g(720)], vec![549, 720], false),
    ];
    let mut bad = Vec::new();
    for (label, reports, want, pair) in cases {
        a.pair_on = pair;
        let got = run(&mut a, &name, &reports);
        let frames: Vec<u32> = got.iter().map(|g| g.0).collect();
        eprintln!("impact shaman {label}: {} voice(s) at frames {frames:?} rows {:?}", got.len(), got.iter().map(|g| &g.1).collect::<Vec<_>>());
        if frames != want {
            bad.push(format!("{label}: {frames:?} != {want:?}"));
        }
        for _ in 0..90 {
            a.tick([1000.0, 0.0, 1000.0], 1.0 / 30.0);
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// Grouped: separate bolts and targets. The key is the sound group and the instance age, never the missile,
/// victim or contact: two Teeth bolts on two targets in one frame and a third 4 ticks later share one voice;
/// a fourth 5 ticks after the start opens a new instance (Compound 4). Frame 600 = tick 500.
#[test]
fn impact_grouped_separate_bolts_targets() {
    let _serial = serial();
    let mut a = open("bolts");
    let reports: Vec<Report> = vec![
        (600, Side::Contact, "teeth", "bolt A target 1"),
        (600, Side::Contact, "teeth", "bolt B target 2"),
        (605, Side::Registry, "teeth", "bolt C target 3 (tick 504)"),
        (606, Side::Registry, "teeth", "bolt D target 4 (tick 505)"),
        (606, Side::Wall, "teeth", "bolt E wall (tick 505)"),
    ];
    let got = run(&mut a, "paladin_holybolt_impact_1", &reports);
    let frames: Vec<u32> = got.iter().map(|g| g.0).collect();
    eprintln!("impact separate bolts/targets: {frames:?}");
    assert_eq!(frames, vec![600, 606], "A starts, B (same frame) and C (4 ticks) join; D (5 ticks) starts, E joins D");
}

/// Donor: a Compound 0 group never joins; a single-variant group's second report in the same tick is refused
/// by the normal admission (same variant, < 2 ticks, equal priority), a report 2 ticks later starts. Under
/// pressure the group-level window (10 ticks for impact names) refuses a report 5 ticks later.
#[test]
fn impact_donor_compound0_admission() {
    let _serial = serial();
    let mut a = open("compound0");
    let name = a
        .bank
        .rows
        .iter()
        .map(|r| r.sound.clone())
        .find(|n| {
            n.contains("impact")
                && a.bank.resolve(n).is_ok_and(|r| {
                    let b = &a.bank.rows[r.base];
                    r.count == 1 && b.compound == 0 && b.delay <= 0 && !b.looped && b.paths().iter().any(|p| (a.read)(p).is_ok())
                })
        })
        .expect("a single-variant impact row with Compound 0");
    eprintln!("impact donor compound 0 row {name}");
    // Distinct missiles: no pairing. Frame 600 = tick 500, 603 = 502, 606 = 505.
    let reports: Vec<Report> = vec![(600, Side::Registry, "m1", "first"), (600, Side::Registry, "m2", "same tick"), (603, Side::Registry, "m3", "2 ticks")];
    let got = run(&mut a, &name, &reports);
    let frames: Vec<u32> = got.iter().map(|g| g.0).collect();
    eprintln!("impact donor compound 0 normal: {frames:?}");
    assert_eq!(frames, vec![600, 603]);
    for _ in 0..150 {
        a.tick([1000.0, 0.0, 1000.0], 1.0 / 30.0);
    }
    a.press = 125; // decays by 1 per tick: still > 0 over the next frames
    a.press_tick = None; // the next tick only sets the step baseline
    let reports: Vec<Report> = vec![(900, Side::Registry, "m1", "first"), (906, Side::Registry, "m2", "5 ticks")];
    let got = run(&mut a, &name, &reports);
    let frames: Vec<u32> = got.iter().map(|g| g.0).collect();
    eprintln!("impact donor compound 0 pressure: {frames:?} (pressure now {})", a.press);
    assert_eq!(frames, vec![900], "pressure: group window 10 ticks refuses the second");
}

/// Pair a `Created` report with its hit exactly once in either order. Fire Ball's `Compound`
/// is zero, so pairing alone prevents a wall contact and its fireexplosion2 units from
/// starting two `sorceress_fireball_impact` voices. Separate the cases by 100 frames to
/// isolate both report orders, a three-report unit contact and an unpaired creation.
#[test]
fn impact_created_unit_pairs_with_its_hit() {
    let _serial = serial();
    let mut a = open("created");
    let name = "sorceress_fireball_impact_1";
    let compound = a.bank.resolve(name).map(|r| a.bank.rows[r.base].compound).expect("sounds.txt sorceress_fireball_impact_1");
    let reports: Vec<Report> = vec![
        (600, Side::Created, "fireball", "created (fireexplosion2) of the wall hit"),
        (600, Side::Wall, "fireball", "wall"),
        (700, Side::Wall, "fireball", "wall"),
        (700, Side::Created, "fireball", "created after the wall"),
        (800, Side::Registry, "fireball", "registry"),
        (801, Side::Contact, "fireball", "contact"),
        (801, Side::Created, "fireball", "created of the unit hit"),
        (900, Side::Created, "fireball", "created alone"),
    ];
    let got = run(&mut a, name, &reports);
    let frames: Vec<u32> = got.iter().map(|g| g.0).collect();
    eprintln!("impact created pairing (Compound {compound}): {got:?}");
    assert_eq!(compound, 0, "the control assumes Fire Ball's impact group does not join");
    assert_eq!(frames, vec![600, 700, 800, 900], "one voice per client hit");
}

/// Holy Bolt can report a single strike through the registry and hitend one frame apart.
/// Here the two reports of one contact arrive in consecutive ticks. At 30 Hz the seconds window pairs them. With
/// 0.25 s frames (over Compound 4 ticks, so no receiver join) only the tick window pairs them; without any pairing
/// they start two voices.
#[test]
fn impact_slow_frame_pairs_one_contact() {
    let _serial = serial();
    let mut a = open("slowframe");
    let name = a.missile_row("holybolt").and_then(|r| r.hit).expect("missiles.txt holybolt HitSound");
    assert_eq!(name, "paladin_holybolt_impact_1");
    let p = [1000.0f32, 0.0, 1000.0];
    let mut got = Vec::new();
    for (label, dt, pair, frames) in [("30 Hz, pairing", 1.0f32 / 30.0, true, true), ("0.25 s frames, pairing", 0.25, true, true), ("0.25 s frames, seconds window only", 0.25, true, false), ("0.25 s frames, no pairing", 0.25, false, false)] {
        a.pair_on = pair;
        a.pair_frames = frames;
        for _ in 0..90 {
            a.tick(p, 1.0 / 30.0);
        }
        a.pair.clear();
        HISTORY.lock().unwrap().clear();
        for (k, side) in [Side::Registry, Side::Contact].into_iter().enumerate() {
            a.pending.push((a.time, Then::Impact { what: format!("slow {label} #{k}"), name: name.clone(), emit: Some(Emit::At([1000.0, 0.0, 1020.0])), missile: "holybolt".into(), side }));
            a.tick(p, dt);
        }
        for _ in 0..3 {
            a.tick(p, 1.0 / 30.0);
        }
        let n = HISTORY.lock().unwrap().iter().filter(|(_, e, ..)| e.starts_with("slow ")).count();
        eprintln!("pairframe {label}: {n} voice(s)");
        got.push(n);
    }
    assert_eq!(got, [1, 1, 2, 2], "one voice per contact with the tick window; the seconds window alone splits a slow frame");
}
