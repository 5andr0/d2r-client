//! Installed CPU checks for Knight curses. The live view binds validity and targetability
//! together, so vary them independently at the playback boundary here.
// The library test build excludes the view. Exercise the same hand clock here.
#[path = "../src/bestiary_knight_hands/clock.rs"]
mod hand_clock;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use d2r_bestiary_view::bestiary_view::{
    knight_receiver_seam::{Binding, Effect, Fixture, Frame, Receiver, Run, curse_missile},
    monster_fx_seam::picker,
};
use d2r_render::map_units::D2Seed;
use d2r_ui::{
    assets::{Assets, GameReader},
    bestiary::{SelectedSkill, draw},
    text::Fonts,
    ui::{Input, Ui, UiState},
};
use glam::{Mat4, Quat, Vec3};

const KNIGHTS: [&str; 4] = ["doomknight3", "dkmag1", "dkmag2", "dkmag3"];
const OUTCOMES: [(u16, u32); 5] = [(66, 350), (72, 470), (82, 520), (87, 130), (91, 600)];
const ACTION: f64 = 11. / 25.;
const YAW: f32 = std::f32::consts::PI;
const RELATIVE: u64 = 1 << 63;

fn installed(test: &str) -> bool {
    if d2r_assets::gamefiles::init_from_env().expect("installed game files").is_some() {
        return true;
    }
    eprintln!("SKIP {test}: D2R_GAME_FILES unset");
    false
}

fn missile_fixture(entities: &[serde_json::Value], source: &str) -> Result<(String, [f32; 3]), String> {
    let read = |path: &str| match path {
        d2r_render::map_particles::cast::MISSILES_JSON => Ok(br#"{"cursecast":"fixture"}"#.to_vec()),
        "data/hd/missiles/fixture.json" => serde_json::to_vec(&serde_json::json!({"entities": entities})).map_err(|e| e.to_string()),
        _ => Err(format!("unexpected read {path}")),
    };
    curse_missile(&read, "cursecast", source)
}

fn missile_entity(source: &str, filename: &str, x: i32) -> serde_json::Value {
    serde_json::json!({"components": [
        {"type": "UnitSourceSkillFilterComponent", "sourceSkill": source},
        {"type": "VfxDefinitionComponent", "filename": filename},
        {
            "type": "TransformDefinitionComponent",
            "position": {"x": x, "y": 0, "z": 0},
            "orientation": {"x": 0, "y": 0, "z": 0, "w": 1},
            "scale": {"x": 1, "y": 1, "z": 1}
        }
    ]})
}

#[test]
fn curse_missile_selects_exact_source() {
    let default = missile_entity("", "default.particles", 1);
    let blood = missile_entity("Blood Mana", "blood.particles", 2);
    for pair in [[blood.clone(), default.clone()], [default.clone(), blood.clone()]] {
        assert_eq!(missile_fixture(&pair, "").unwrap(), (String::from("default.particles"), [1., 0., 0.]));
        assert_eq!(missile_fixture(&pair, "Blood Mana").unwrap(), (String::from("blood.particles"), [2., 0., 0.]));
        assert!(missile_fixture(&pair, "blood mana").is_err());
    }
    assert!(missile_fixture(&[default], "Blood Mana").is_err());
    assert!(missile_fixture(&[blood], "").is_err());
}

#[test]
fn curse_missile_rejects_ambiguous_or_invalid_source() {
    use serde_json::json;
    for source in ["", "Blood Mana"] {
        let entity = missile_entity(source, "cast.particles", 1);
        assert!(missile_fixture(&[entity.clone(), entity.clone()], source).is_err());
        for extra in [
            json!({"type": "UnitSourceSkillFilterComponent", "sourceSkill": source}),
            json!({"type": "UnitSourceSkillFilterComponent", "sourceSkill": "other"}),
            json!({"type": "VfxDefinitionComponent", "filename": "other.particles"}),
        ] {
            let mut duplicate = entity.clone();
            duplicate["components"].as_array_mut().unwrap().push(extra);
            assert!(missile_fixture(&[duplicate], source).is_err());
        }
        let mut missing = entity.clone();
        missing["components"].as_array_mut().unwrap().remove(0);
        assert!(missile_fixture(&[missing], source).is_err());
        let mut invalid = entity.clone();
        invalid["components"][0]["sourceSkill"] = json!(null);
        assert!(missile_fixture(&[invalid], source).is_err());
        let mut scaled = entity.clone();
        scaled["components"][2]["scale"] = json!({"x": 2, "y": 1, "z": 1});
        assert!(missile_fixture(&[scaled], source).is_err());
        let mut hard = entity;
        hard["components"][1]["hardKillOnDestroy"] = json!(true);
        assert!(missile_fixture(&[hard], source).is_err());
    }
}

#[test]
fn installed_curse_missile_sources() {
    if !installed("installed_curse_missile_sources") {
        return;
    }
    let game = d2r_assets::gamefiles::require();
    let read = |path: &str| game.read(path).map_err(|e| format!("{path}: {e}"));
    for (missile, offset) in [("cursecast", [0., 4., 0.5]), ("curseeffectred", [0., 3., 0.])] {
        let default = curse_missile(&read, missile, "").unwrap();
        let blood = curse_missile(&read, missile, "Blood Mana").unwrap();
        assert_eq!(default.1, offset);
        assert_eq!(blood.1, offset);
        assert_ne!(default.0, blood.0);
    }
}

#[test]
fn installed_be5_knight_picker() {
    if !installed("installed_be5_knight_picker") {
        return;
    }
    let mut picker = picker().unwrap();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let mut fonts = Fonts::new(&assets).unwrap();
    let mut ui = UiState::default();
    let input = Input::default();
    for monster in std::iter::once("doomknight2").chain(KNIGHTS) {
        assert!(picker.select_by_name(monster), "{monster}");
        for (slot, skill) in [(3, 211), (4, 87), (6, 212)] {
            let available = slot == 3 || monster != "doomknight2";
            for _ in 0..2 {
                assert!(picker.pick_anim("NU"));
                draw(&mut Ui::new(&assets, &mut fonts, &input, &mut ui, 1920, 1080), &mut picker, &[]);
                let neutral = picker.view().unwrap();
                assert_eq!(neutral.monstats_id, monster);
                assert_eq!(neutral.hd_dir, if monster == "doomknight2" { "doomknight2" } else { "doomknight3" });
                assert!(neutral.selected_skill.is_none());
                let serial = neutral.serial;
                assert_eq!(picker.pick_skill(slot), available, "{monster} slot {slot}");
                draw(&mut Ui::new(&assets, &mut fonts, &input, &mut ui, 1920, 1080), &mut picker, &[]);
                let view = picker.view().unwrap();
                assert_eq!(view.monstats_id, monster);
                assert_eq!(
                    view.selected_skill,
                    available.then_some(SelectedSkill { skill_id: skill, monstats_slot: slot })
                );
                assert_eq!(view.serial != serial, available);
                if available && slot != 3 {
                    assert_eq!(view.mode, "S2");
                }
            }
        }
        println!("BE5_KNIGHT_PICKER {monster} curses={}", monster != "doomknight2");
    }
    picker.close();
    assert!(picker.preview_request().is_none());
}

fn bindings(fixture: &Fixture) -> Vec<Binding> {
    let rows = fixture.bindings(KNIGHTS[0]).unwrap();
    assert_eq!(rows.len(), 6);
    let mut programs = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        let (slot, skill, area, outcome, ticks) = if i == 0 {
            (4, 87, 189, 87, 130)
        } else {
            let (outcome, ticks) = OUTCOMES[i - 1];
            (6, 212, 142, outcome, ticks)
        };
        assert_eq!((row.slot, row.skill, row.area, row.outcome, row.ticks), (slot, skill, area, outcome, ticks));
        assert_eq!((row.clip.as_str(), row.action), ("skill2", ACTION));
        assert_eq!(row.waves, [0, 3, 6]);
        assert!(!row.application_hard && !row.application.is_empty());
        assert_eq!(row.application, rows[0].application);
        assert!(!row.state.is_empty());
        if outcome == 91 {
            assert!(row.state_hard, "Lower Resist must release both draw keys at expiry");
        }
        if i != 0 {
            assert!(programs.insert(&row.state));
        }
    }
    assert_eq!(rows[0].state, rows[4].state, "both Decrepify paths");
    for alias in &KNIGHTS[1..] {
        assert_eq!(fixture.bindings(alias).unwrap(), rows, "{alias}");
    }
    println!("BE5_KNIGHT_BINDINGS aliases={KNIGHTS:?} outcomes={OUTCOMES:?} fixed=130");
    rows
}

// Select every outcome through the actual group and check the next roll against the unit seed.
fn rolls(serial: u64) -> [u16; 2] {
    let mut seed = D2Seed::for_unit(serial, 212);
    std::array::from_fn(|_| OUTCOMES[(seed.roll() as u32 % 5) as usize].0)
}

fn serial_for(outcome: u16) -> u64 {
    (1..=256).find(|&serial| rolls(serial)[0] == outcome).unwrap()
}

fn step<'a>(run: &'a mut Run<'_>, elapsed: f64, receiver: Receiver) -> Frame<'a> {
    run.advance(elapsed, Vec3::ZERO, YAW, receiver).unwrap()
}

fn ids(id: u64) -> [u64; 2] {
    [id, id | RELATIVE]
}

fn assert_retired(frame: &Frame<'_>, id: u64) {
    assert!(!frame.effects.iter().any(|e| e.id == id));
    for key in ids(id) {
        assert!(!frame.instances.contains_key(&key), "stale placement {key}");
        assert!(!frame.draws.iter().any(|d| d.instance == key), "stale draw {key}");
    }
}

fn lifetime(fixture: &Fixture, row: &Binding) {
    let serial = serial_for(row.outcome);
    let mut run = fixture.start(row.slot, serial).unwrap();
    let end = ACTION + f64::from(row.ticks) / 25.;
    let mut roles = BTreeSet::new();
    let mut state = None;
    let mut moved = false;
    let mut anchor = None;
    for tick in 0..(end * 60.).ceil() as u32 {
        let elapsed = f64::from(tick) / 60.;
        let frame = step(&mut run, elapsed, Receiver::Present);
        assert_eq!(frame.outcome, row.outcome);
        for effect in &frame.effects {
            let key = &effect.original.effect.key;
            match effect.role {
                "state" => assert_eq!(key, &row.state),
                "application" => assert_eq!(key, &row.application),
                _ => {}
            }
            for draw in frame.draws.iter().filter(|d| ids(effect.id).contains(&d.instance)) {
                assert_eq!(&frame.instances[&draw.instance].key, key);
                roles.insert(effect.role);
            }
        }
        let mut states = frame.effects.iter().filter(|e| e.role == "state");
        if elapsed < ACTION {
            assert!(states.next().is_none() && !frame.effects.iter().any(|e| e.role == "application"));
            continue;
        }
        let e = states.next().expect("state through its last scheduled tick");
        assert!(states.next().is_none());
        assert_eq!((e.cycle, e.born, e.ends), (0, ACTION, end));
        assert_eq!(*state.get_or_insert(e.id), e.id);
        assert_eq!(e.anchor, frame.anchor);
        moved |= *anchor.get_or_insert(e.anchor) != e.anchor;
    }
    assert!(moved);
    assert_eq!(roles, BTreeSet::from(["cast", "area", "application", "state"]));
    let old = state.unwrap();
    let next = if row.slot == 4 { 87 } else { rolls(serial)[1] };
    let expired = step(&mut run, end, Receiver::Present);
    assert_eq!(expired.outcome, next);
    if row.state_hard {
        assert_retired(&expired, old);
    } else {
        let tail = step(&mut run, end + 2. / 60., Receiver::Present);
        assert!(tail.effects.iter().filter(|e| e.id == old).all(|e| e.inst.is_stopped()));
    }
    let entered = step(&mut run, end + ACTION, Receiver::Present);
    if row.state_hard {
        assert_retired(&entered, old);
    }
    for role in ["state", "application"] {
        let e = entered.effects.iter().find(|e| e.role == role && e.cycle == 1).unwrap();
        assert_eq!((e.cycle, e.born), (1, end + ACTION));
    }
    println!(
        "BE5_KNIGHT_LIFE slot={} outcome={} ticks={} roles={roles:?} next={next}",
        row.slot, row.outcome, row.ticks
    );
}

// Position inputs are indexed by original layer, renderer and live particle identity.
// Keep raw world-space rows separate from owner-relative rows even when both draw.
fn positions(e: &Effect<'_>) -> BTreeMap<(usize, usize, u64), Vec3> {
    let mut result = BTreeMap::new();
    for (layer, (pool, plan)) in e.inst.pools.iter().zip(&e.original.plans).enumerate() {
        for input in plan.inputs.iter().filter(|i| i.semantic == 0 && i.name.is_empty()) {
            for (row, p) in pool.particles.iter().enumerate().filter(|(_, p)| !p.is_dead()) {
                let value = input
                    .slot
                    .filter(|s| usize::from(*s) < pool.ext_count)
                    .map(|s| pool.ext[row * pool.ext_count + usize::from(s)].l)
                    .or(input.constant)
                    .unwrap();
                result.insert(
                    (layer, input.renderer, p.self_id),
                    Vec3::from_array([0, 1, 2].map(|i| f32::from_bits(value[i]))),
                );
            }
        }
    }
    result
}

fn mounted(fixture: &Fixture) {
    let serial = serial_for(91);
    let mut runs = [fixture.start(6, serial).unwrap(), fixture.start(6, serial).unwrap()];
    let delta = Vec3::new(14., 1.5, -21.);
    let mut seen = BTreeSet::new();
    let mut drawn = BTreeSet::new();
    let mut keys = [BTreeSet::new(), BTreeSet::new()];
    let mut last = [None; 2];
    let mut pairs = 0;
    for tick in 0..=155 {
        // Sample just inside the VM tick to avoid rounding an exact boundary down.
        let elapsed = ACTION + f64::from(tick) / 60. + 1e-8;
        let mut rows = Vec::new();
        for (i, run) in runs.iter_mut().enumerate() {
            let frame = run.advance(elapsed, delta * i as f32, YAW, Receiver::Present).unwrap();
            let state = frame.effects.iter().find(|e| e.role == "state").unwrap();
            let owner = state.inst.source_provider().unwrap().transform().frame().owner().unwrap();
            if let Some(previous) = last[i] {
                assert_eq!(owner.previous.pose, previous);
            }
            last[i] = Some(owner.current.pose);
            assert!(
                (Vec3::from_array(owner.current.pose.t)
                    - Vec3::from_array(frame.anchor)
                    - Vec3::from_array(state.offset))
                .length()
                    < 1e-4
            );
            for draw in frame.draws.iter().filter(|d| ids(state.id).contains(&d.instance)) {
                let cfg = &state.original.configs[draw.record];
                let relative = matches!(cfg.layer, 6 | 8);
                let world = if relative {
                    Mat4::from_translation(Vec3::from_array(owner.current.pose.t))
                } else {
                    Mat4::IDENTITY
                };
                assert_eq!(draw.instance, ids(state.id)[usize::from(relative)]);
                assert_eq!(frame.instances[&draw.instance].world, world.to_cols_array());
                keys[i].insert(draw.instance);
                drawn.insert((cfg.layer, cfg.renderer as usize));
            }
            rows.push(positions(state));
        }
        assert!(rows[0].keys().eq(rows[1].keys()));
        for (&key, &before) in &rows[0] {
            let (layer, renderer, _) = key;
            let expected = if matches!(layer, 6 | 8) { Vec3::ZERO } else { delta };
            assert!((rows[1][&key] - before - expected).length() < 1e-3, "tick={tick} row={key:?}");
            seen.insert((layer, renderer));
            pairs += 1;
        }
    }
    let relative = BTreeSet::from([(6, 0), (8, 0), (8, 1)]);
    assert_eq!(seen, BTreeSet::from([(2, 0), (2, 1), (4, 0), (6, 0), (8, 0), (8, 1)]));
    assert!(relative.is_subset(&drawn) && drawn.iter().any(|key| !relative.contains(key)));
    // Skip two render samples while turning. The penultimate published pose should
    // be the interpolated VM step, not either endpoint of the render interval.
    let before = last[0].unwrap();
    let yaw = YAW - 1.;
    let turn = runs[0].advance(ACTION + 158. / 60. + 1e-8, Vec3::ZERO, yaw, Receiver::Present).unwrap();
    let state = turn.effects.iter().find(|e| e.role == "state").unwrap();
    let owner = state.inst.source_provider().unwrap().transform().frame().owner().unwrap();
    let start = Quat::from_array(before.q);
    let end = Quat::from_rotation_y(yaw);
    assert!(start.angle_between(end) > 0.9);
    assert!(Quat::from_array(owner.current.pose.q).abs_diff_eq(end, 1e-5));
    assert!(Quat::from_array(owner.previous.pose.q).abs_diff_eq(start.slerp(end, 2. / 3.), 1e-5));
    let expected = Vec3::from_array(turn.anchor) + Vec3::from_array(state.offset);
    assert!(Vec3::from_array(owner.current.pose.t).abs_diff_eq(expected, 1e-4));
    assert!(
        Vec3::from_array(owner.previous.pose.t).abs_diff_eq(Vec3::from_array(before.t).lerp(expected, 2. / 3.), 1e-4)
    );
    // Early loss can precede the first mounted draw. Also lose each receiver
    // after its world and owner-relative records have both been in use.
    let id = state.id;
    for (i, flag) in [Receiver::Removed, Receiver::Dead].into_iter().enumerate() {
        assert_eq!(keys[i], BTreeSet::from(ids(id)));
        let frame = runs[i].advance(ACTION + 159. / 60., delta * i as f32, YAW, flag).unwrap();
        assert_retired(&frame, id);
    }
    println!("BE5_KNIGHT_MOUNT pairs={pairs} layers={seen:?} drawn={drawn:?}");
}

#[derive(Debug, PartialEq)]
struct ApplicationSample {
    live: Option<(u64, bool, [f32; 3])>,
    records: Vec<usize>,
}

fn receiver_loss(fixture: &Fixture, slot: u8, receiver: Receiver) -> Vec<ApplicationSample> {
    let serial = serial_for(91);
    let lost = matches!(receiver, Receiver::Dead | Receiver::Removed);
    // Loss at action rejects both bindings, including after the receiver returns.
    if !matches!(receiver, Receiver::Present) {
        let mut rejected = fixture.start(slot, serial).unwrap();
        for (time, flag) in [(ACTION, receiver), (ACTION + 0.2, Receiver::Present)] {
            let frame = step(&mut rejected, time, flag);
            assert!(frame.effects.iter().all(|e| !matches!(e.role, "state" | "application")));
            assert!(frame.effects.iter().any(|e| e.role == "area"));
        }
    }

    // Interrupt while curse_hit still draws. Ground fallback and death end the
    // mount, whereas admission flags alone do not evict an existing receiver.
    let mut run = fixture.start(slot, serial).unwrap();
    let before = step(&mut run, ACTION + 0.18, Receiver::Present);
    let state_end = ACTION + if slot == 4 { 130. / 25. } else { 600. / 25. };
    let state = before.effects.iter().find(|e| e.role == "state").unwrap().id;
    let hit = before.effects.iter().find(|e| e.role == "application").unwrap();
    let (application, frozen) = (hit.id, hit.anchor);
    assert_eq!(hit.ends, ACTION + f64::from(0.4_f32));
    assert!(!hit.inst.is_stopped());
    assert!(before.draws.iter().any(|d| d.instance == application));
    let loss = ACTION + 0.2;
    let end = if lost { loss } else { hit.ends };
    let mut trace = Vec::new();
    let mut tail = false;
    let mut retained_draws = BTreeSet::new();
    for tick in 0..=270 {
        let time = loss + f64::from(tick) / 60.;
        let flag = if matches!(receiver, Receiver::Untargetable) && tick >= 6 { Receiver::Present } else { receiver };
        let frame = step(&mut run, time, flag);
        if lost {
            assert_retired(&frame, state);
            assert!(frame.effects.iter().all(|e| e.role != "state"));
        } else {
            let current = frame.effects.iter().find(|e| e.role == "state").unwrap();
            assert_eq!((current.id, current.anchor, current.ends), (state, frame.anchor, state_end));
            assert!(!current.inst.is_stopped());
            retained_draws.extend(frame.draws.iter().map(|d| d.instance).filter(|id| ids(state).contains(id)));
        }
        let records: Vec<_> = frame.draws.iter().filter(|d| d.instance == application).map(|d| d.record).collect();
        let mut hits = frame.effects.iter().filter(|e| e.role == "application");
        let hit = hits.next();
        assert!(hits.next().is_none());
        assert!(hit.is_some() || (time >= end && records.is_empty()), "{receiver:?} tick={tick}");
        let live = hit.map(|hit| {
            assert_eq!((hit.id, hit.ends), (application, end));
            if lost {
                assert_eq!(hit.anchor, frozen);
            } else if time < end {
                assert_eq!(hit.anchor, frame.anchor);
                assert!(!hit.inst.is_stopped());
            }
            if time > end + 1. / 60. {
                assert!(hit.inst.is_stopped());
                tail |= !records.is_empty();
            }
            (hit.inst.frame, hit.inst.is_stopped(), hit.anchor)
        });
        trace.push(ApplicationSample { live, records });
        if tick == 270 {
            assert_retired(&frame, application);
        }
    }
    if lost {
        assert!(tail, "{receiver:?} no application draws after early soft stop");
    } else if slot == 6 {
        assert_eq!(retained_draws, BTreeSet::from(ids(state)));
    } else {
        assert_eq!(retained_draws, BTreeSet::from([state]));
    }
    println!(
        "BE5_KNIGHT_LOSS {receiver:?} slot={slot} state_retired={} retained_state_keys={retained_draws:?} application_tail={tail}",
        retained_draws.is_empty()
    );
    drop(run);

    let mut fresh = fixture.start(slot, serial + 1).unwrap();
    let first = step(&mut fresh, 0., Receiver::Present);
    assert_eq!(first.outcome, if slot == 4 { 87 } else { rolls(serial + 1)[0] });
    assert!(first.effects.iter().all(|e| e.role == "cast"));
    assert_retired(&first, state);
    assert_retired(&first, application);
    let applied = step(&mut fresh, ACTION, Receiver::Present);
    for role in ["state", "application"] {
        let mut entries = applied.effects.iter().filter(|e| e.role == role);
        let e = entries.next().unwrap();
        assert_eq!((e.cycle, e.born, e.inst.frame), (0, ACTION, 1));
        assert!(entries.next().is_none());
    }
    trace
}

fn check_loss(fixture: &Fixture, slot: u8) {
    // A soft stop lets surviving particles finish. At the full 0.4 s lifetime
    // the burst may already be drained. Compare every VM sample and draw record
    // to the uninterrupted cast, and both early stops to each other.
    let present = receiver_loss(fixture, slot, Receiver::Present);
    let dead = receiver_loss(fixture, slot, Receiver::Dead);
    assert!(matches!(present[2].live, Some((_, false, _))));
    assert!(matches!(dead[2].live, Some((_, true, _))));
    for (receiver, expected) in
        [(Receiver::Invalid, &present), (Receiver::Untargetable, &present), (Receiver::Removed, &dead)]
    {
        let actual = receiver_loss(fixture, slot, receiver);
        assert_eq!(actual.len(), expected.len());
        for (tick, (sample, control)) in actual.iter().zip(expected).enumerate() {
            assert_eq!(sample, control, "slot={slot} {receiver:?} tick={tick}");
        }
    }
}

#[test]
fn installed_be5_knight_receiver() {
    if !installed("installed_be5_knight_receiver") {
        return;
    }
    let fixture = Fixture::load(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    for row in bindings(&fixture) {
        lifetime(&fixture, &row);
    }
    mounted(&fixture);
    for slot in [6, 4] {
        check_loss(&fixture, slot);
    }
}

/// Exercise actual dropdown dispatch as well as the slot API covered above.
#[test]
fn installed_be5_knight_curses_from_dropdown() {
    use d2r_ui::{bestiary::LAYOUT, jsonc::rect_of};

    d2r_assets::gamefiles::require();
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let mut fonts = Fonts::new(&assets).unwrap();
    let mut book = picker().unwrap();
    for monster in KNIGHTS {
        assert!(book.select_by_name(monster));
        let mut state = UiState::default();
        let input = Input::default();
        let (x, center_y, bottom, row, height) = {
            let mut ui = Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080);
            // The first draw registers the Bestiary layout. A fresh selection starts at scroll zero.
            draw(&mut ui, &mut book, &[]);
            let anchor = rect_of(Some(&assets.var("SettingsPanelAnchorRect")));
            let field = rect_of(assets.fields(LAYOUT, "AnimDropdown").get("rect"));
            assert!(field.w > 0. && field.h > 0., "{monster}: missing AnimDropdown bounds");
            let row = ui.px(assets.fields(LAYOUT, "FilterDropdown")["itemHeight"].as_f64().unwrap() as f32);
            assert!(row.is_finite() && row > 0.);
            let [x, y] = ui.anchored([0.5, 0.5], [anchor.x + field.x + field.w / 2., anchor.y + field.y + field.h / 2.]);
            (x, y, y + ui.px(field.h / 2.), row, ui.h)
        };
        let mut seen = BTreeSet::new();
        for index in 0..32 {
            let y = bottom + (index as f32 + 0.5) * row;
            if y >= height || seen.len() == 2 {
                break;
            }
            // A divider leaves the list open. Reopen only after a selectable row.
            let mut click = |y: f32, book: &mut d2r_ui::bestiary::Bestiary, state: &mut UiState| {
                for down in [true, false] {
                    let input = Input {
                        cursor: [x, y], down, pressed: down, released: !down, ..Input::default()
                    };
                    let mut ui = Ui::new(&assets, &mut fonts, &input, state, 1920, 1080);
                    draw(&mut ui, book, &[]);
                }
            };
            if state.open_dropdown.is_none() {
                click(center_y, &mut book, &mut state);
                assert_eq!(state.open_dropdown, Some(d2r_ui::ui::id(&["bestiary/anim"])), "{monster}: animation list did not open");
            }
            click(y, &mut book, &mut state);
            let view = book.view().unwrap();
            assert_eq!(view.monstats_id, monster);
            if let Some(skill) = &view.selected_skill
                && matches!(skill.monstats_slot, 4 | 6)
            {
                assert_eq!(view.mode, "S2");
                seen.insert((skill.monstats_slot, skill.skill_id));
            }
        }
        assert_eq!(seen, BTreeSet::from([(4, 87), (6, 212)]), "{monster}");
    }
}
