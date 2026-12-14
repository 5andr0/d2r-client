//! Timed Bestiary monster effects through the render view's producers (`bestiary_view::monster_fx_seam`):
//!
//! - Duriel Death: the six connected `duriel_death_gush` uses (liquid billboards between two sockets, soft timeout)
//!   and the separate time-zero root `duriel_death` program (projected blood-pool decals under monster state DT).
//! - Maggot Baby Attack 2: the FastLit spray on the moving head; its slime layer needs a scene contact, which the
//!   preview stage does not supply.
//! - Baal Nova and Inferno, Mephisto Prime Poison Nova, and the NPC roster and shared animation rigs.
//!
//! Tests read installed data via `D2R_GAME_FILES`. The time-zero projection test requires it. Other tests may skip without it.
//! They print the measured values
//! (`DURIEL_*`, `MAGGOT_*`).

#[path = "monster_fx/identity.rs"]
mod identity;
#[path = "monster_fx/duriel_time_zero.rs"]
mod duriel_time_zero;
#[path = "monster_fx/helm_fx.rs"]
mod helm_fx;
#[path = "monster_fx/boss_skills.rs"]
mod boss_skills;
#[path = "monster_fx/npc_census.rs"]
mod npc_census;

use d2r_bestiary_view::bestiary_view::monster_fx_seam as seam;

/// The installed game, or None (the test prints SKIP).
fn installed(test: &str) -> Option<&'static d2r_assets::gamefiles::GameFiles> {
    match d2r_assets::gamefiles::init_from_env() {
        Ok(Some(game)) => Some(game),
        Ok(None) => {
            eprintln!("SKIP {test}: no installed game (D2R_GAME_FILES unset)");
            None
        }
        Err(e) => {
            eprintln!("SKIP {test}: installed game unavailable ({e})");
            None
        }
    }
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

// Keep the raw pin mandatory, but report independent CPU failures in the same run.
fn check_program(game: &d2r_assets::gamefiles::GameFiles, path: &str, expected: &str, check: fn()) {
    let bytes = game.read(path).unwrap();
    let actual = sha256(&bytes);
    eprintln!("FX_PROGRAM path={path} bytes={} ckey={:?} sha256={actual} expected={expected}",
        bytes.len(), game.content_key(path));
    assert!(game.holds_bytes(path, &bytes), "installed catalogue mismatch for {path}");
    if actual != expected {
        match d2r_particles::pvm::EffectProgram::bind(&bytes) {
            Ok(p) => eprintln!("FX_BIND path={path} renderers={:?} unresolved={:?}",
                p.layers.iter().map(|l| l.renderers.len()).collect::<Vec<_>>(), p.unresolved_functions),
            Err(e) => eprintln!("FX_BIND path={path} error={e}"),
        }
    }
    check();
    eprintln!("FX_CPU_ASSERTIONS_COMPLETE path={path}");
    assert_eq!(actual, expected, "unverified installed program {path}");
}

/// The view loads extracted files only when no installed game is active; the tests always have one.
fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Installed Duriel Death: (source socket, target socket, start, soft timeout interval) of uses 276..281, file order.
const GUSH: [(&str, &str, f32, f32); 6] = [
    ("smintestine_05", "R_lintestine_b_04", 0.233333379, 0.5),
    ("smintestine_06", "legC_main_02_R_JNT", 0.100000016, 0.5333334),
    ("smintestine_01", "L_lintestine_a_03", 0.200000033, 0.4),
    ("smintestine_02", "L_lintestine_c_leaf_inner", 0.300000042, 0.45),
    ("smintestine_03", "L_lintestine_e_leaf_inner_01", 0.50000006, 0.33),
    ("smintestine_04", "R_lintestine_c_02", 0.366666734, 0.4),
];

#[test]
fn installed_duriel_death_effects() {
    let Some(game) = installed("installed_duriel_death_effects") else { return };
    check_program(game, seam::DURIEL_GUSH_PROGRAM,
        "7ddf3e075d3a608d9330144b9d0ad849609fbf644847bb0f86467f03ca65b828", check_duriel_death_effects);
}

fn check_duriel_death_effects() {
    // Both picker rows (Duriel and Uber Duriel share the rig) select Death and replay it through Neutral.
    let mut ui = seam::picker().unwrap();
    for id in ["duriel", "uberduriel"] {
        assert!(ui.select_by_name(id) && ui.pick_anim("DT"), "{id} DT");
        let serial = ui.preview_serial();
        assert!(ui.pick_anim("NU") && ui.pick_anim("DT"), "{id} replay");
        assert!(ui.preview_serial() > serial, "{id} replay serial");
    }

    let r = seam::duriel_death(&root(), "duriel").unwrap();
    println!("DURIEL_DT clip_seconds={}", r.clip_seconds);
    assert!(r.neutral_events.iter().all(|e| e.program != seam::DURIEL_GUSH_PROGRAM && e.program != seam::DURIEL_DEATH));
    assert!(r.ambient_programs.iter().all(|p| !p.eq_ignore_ascii_case(seam::DURIEL_GUSH_PROGRAM)));

    // Use 282: one root SpawnVFX at time zero, unconnected, attached, soft.
    let zero: Vec<_> = r.death_events.iter().filter(|e| e.program == seam::DURIEL_DEATH).collect();
    assert_eq!(zero.len(), 1);
    let z = zero[0];
    assert_eq!((z.bone.as_str(), z.time, z.end, z.hard_kill, z.target.is_none(), z.detached, z.identity_local),
        ("root", 0.0, None, false, true, false, true));

    // Uses 276..281 on the connected liquid route.
    assert!(r.liquid_sources_loaded, "Diablo_Liquid sources");
    assert_eq!(r.liquid_renderers_by_layer, [0, 0, 1]);
    assert_eq!(r.gush.len(), GUSH.len());
    for (i, (u, (source, target, start, interval))) in r.gush.iter().zip(GUSH).enumerate() {
        let e = &u.event;
        assert_eq!((e.bone.as_str(), e.target.as_deref(), e.time, e.hard_kill), (source, Some(target), f64::from(start), false), "use {}", 276 + i);
        assert_eq!(e.end, Some(f64::from(start) + f64::from(interval)));
        println!("DURIEL_GUSH use={} source={source} target={target} start={start} ticks={} peak_rows={} ticks_with_rows={} rows_after_timeout={} rows_at_clip_end={} source_travel={:.4} target_travel={:.4} emitter_drift={:.6}",
            276 + i, u.ticks, u.peak_rows, u.ticks_with_rows, u.rows_after_timeout, u.rows_at_clip_end, u.socket_travel[0], u.socket_travel[1], u.emitter_drift);
        assert!(u.packets_match_rows, "use {}: liquid packets", 276 + i);
        assert!(u.peak_rows > 0 && u.ticks_with_rows > 0, "use {}: no enabled liquid row", 276 + i);
        // Soft timeout: born particles outlive the authored interval.
        assert!(u.rows_after_timeout > 0, "use {}: nothing alive after the soft timeout", 276 + i);
        // The emitter stays at the source socket's birth position; the sockets themselves move.
        assert!(u.emitter_drift < 1e-3, "use {}: emitter drift {}", 276 + i, u.emitter_drift);
        assert!(u.socket_travel[0] > 0. && u.socket_travel[1] > 0., "use {}: static sockets", 276 + i);
    }

    // Use 282 on the projected terrain-decal producer.
    assert_eq!(r.decals.len(), 1, "Duriel time-zero decal did not bind");
    let d = &r.decals[0];
    println!("DURIEL_DEATH_DECAL state=DT renderers={:?} socket_samples={} first_sample_vm_frame={:?} peak_samples_by_layer={:?} peak_enabled_handles={} replay_frame={}",
        d.renderers, d.socket_samples, d.first_sample_frame, d.peak_by_layer, d.peak_handles, d.replay_frame);
    println!("DURIEL_DEATH_DECAL state=DD(12) probe first_sample_vm_frame={:?} peak_samples_by_layer={:?}", d.dd_first_sample_frame, d.dd_peak_by_layer);
    for (frame, world, samples) in &d.sample_trace {
        println!("DURIEL_DEATH_DECAL_TRACE vm_frame={frame} world_translation={:?}", &world[12..15]);
        for sample in samples {
            println!("DURIEL_DEATH_DECAL_SAMPLE vm_frame={frame} layer={} renderer={} particle={} handle={:?} inputs={:?}",
                sample.layer, sample.renderer, sample.particle, sample.handle, sample.inputs);
        }
    }
    assert!(!d.sample_trace.is_empty(), "no traced DeathDecal samples");
    assert_eq!((d.key.as_str(), d.monster_state, d.first), (seam::DURIEL_DEATH, Some(0), 0.0));
    assert_eq!(d.socket_samples, (r.clip_seconds * 60.).floor() as usize + 1, "one root pose per 60 Hz tick");
    assert_eq!(d.renderers, [(3, 0), (5, 0)], "class-5 decal renderers");
    assert!(d.clock_exact, "one VM tick per 60 Hz tick from birth");
    assert_eq!((d.first_sample_frame, d.peak_handles), (Some(2), 3));
    assert_eq!(d.peak_by_layer, std::collections::BTreeMap::from([(3, 3)]));
    // The corpse branch is a separate state probe. DT must never emit its layer.
    assert_eq!(d.dd_first_sample_frame, Some(2));
    assert_eq!(d.dd_peak_by_layer, std::collections::BTreeMap::from([(5, 3)]));
    assert_eq!(d.replay_frame, 7, "a new replay restarts from event birth");
    assert_eq!((d.after_clip, d.no_clock), (0, 0));
}

#[test]
fn installed_maggot_attack2_effects() {
    let Some(game) = installed("installed_maggot_attack2_effects") else { return };
    check_program(game, seam::MAGGOT_ATTACK2,
        "48ff6169c313c6e53c1d754c8dbe46fe8e614a04ce958ba89ce8cb61e6af59d6", check_maggot_attack2_effects);
}

fn check_maggot_attack2_effects() {
    let mut ui = seam::picker().unwrap();
    for id in ["maggotbaby1", "maggotbaby2", "maggotbaby3", "maggotbaby4", "maggotbaby5", "maggotbaby6"] {
        assert!(ui.select_by_name(id) && ui.pick_anim("A2"), "{id} A2");
        let serial = ui.preview_serial();
        assert!(ui.pick_anim("A1") && ui.pick_anim("A2"), "{id} replay");
        assert!(ui.preview_serial() > serial, "{id} replay serial");
    }

    let r = seam::maggot_attack2(&root(), "maggotbaby1").unwrap();
    println!("MAGGOT_A2 clip_seconds={} events={:?} sources={} follows={:?} records={} visible={:?} contact_layer_alive={}",
        r.clip_seconds, r.events, r.sources, r.follows, r.records.len(), r.visible, r.contact_layer_alive);
    assert_eq!(r.clip_seconds, 0.5);
    assert_eq!(r.events.len(), 1);
    let e = &r.events[0];
    assert_eq!((e.program.as_str(), e.bone.as_str(), e.time), (seam::MAGGOT_ATTACK2, "head", f64::from(0.22_f32)));
    assert!(e.identity_local && !e.hard_kill && e.target.is_none() && !e.detached && e.end.is_none());
    assert_eq!(r.other_clip_events, 0, "A1 and NU have no timed effect");
    assert_eq!(r.sources, 1);
    assert_eq!(r.follows.as_deref().map(str::to_ascii_lowercase).as_deref(), Some("head"), "A2 follows the moving head");
    println!("MAGGOT_A2 direct={} records={:?} spray_alive={:?}", r.direct, r.records, r.spray_alive);
    // The prepared bundle holds one record per drawn particle slot; the direct binding holds one template record
    // per active renderer and draws every live particle through it.
    if r.direct { assert_eq!(r.records.len(), 1) } else { assert_eq!(r.records.len(), 10) }
    for record in &r.records {
        assert_eq!((record.layer, record.renderer), (2, 0));
        assert_eq!(record.shaders, [
            "b4ad3056044332eda0d51cee54df46f20f535aac4188cde206e52846100a46a7",
            "e2d7c3d6acc2e1701c7ecfaf39f60ecfa57e0f1497f5f0eb292911fd2fd19d61",
        ]);
    }
    assert!(r.head_moved);
    assert_eq!(r.visible[0], 0);
    assert!(r.visible[1..15].iter().all(|&n| n == r.records.len()), "every record draws from tick 2");
    assert_eq!(r.spray_alive[0], 0);
    assert_eq!(&r.spray_alive[1..15], &[10; 14], "ten spray particles");
    assert_eq!(r.replay_visible, r.visible, "a fresh VM replays the same spray");
    // No scene contact is supplied, so the slime layer never spawns (its decal stays withheld).
    assert_eq!(r.contact_layer_alive, 0);
    println!("MAGGOT_A2 decal: {}", seam::MAGGOT_DECAL_OMISSION);
}

/// BE5 re-triage in the client: the installed monstats skill slots of the BE5 monsters and which of them the
/// client Bestiary picker exposes (under the view's preview-skill filter). Every exposed slot must replay. The
/// printed `BE5_CENSUS` lines are the client record for the BE5 rows.
#[test]
fn installed_be5_picker_census() {
    if installed("installed_be5_picker_census").is_none() { return }
    let mut ui = seam::picker().unwrap();
    let monsters = [
        "doomknight1", "doomknight2", "doomknight3", "summoner", "andariel", "mephisto", "ubermephisto", "duriel",
        "uberduriel", "baalcrab", "baalclone", "uberbaal", "vampire1", "vampire2", "vampire3", "vampire4", "vampire5",
        "vampire6", "vampire7", "vampire8", "vampire9", "cr_archer6", "cr_archer7", "cr_archer8",
    ];
    let mut exposed_total = 0;
    for id in monsters {
        let catalogue = ui.catalogue().expect("loaded catalogue");
        let Some(entry) = catalogue.entries.iter().find(|e| e.id.eq_ignore_ascii_case(id)) else {
            println!("BE5_CENSUS {id} absent");
            continue;
        };
        let row = entry.row;
        let slots = catalogue.tables.skill_slots(row);
        let selected = ui.select_by_name(id);
        println!("BE5_CENSUS {id} row={row} selected={selected} slots={}", slots.len());
        for s in &slots {
            let exposed = selected && ui.pick_skill(s.slot);
            let mut replays = None;
            if exposed {
                let serial = ui.preview_serial();
                if ui.pick_anim("NU") || ui.pick_anim("A1") {
                    replays = Some(ui.pick_skill(s.slot) && ui.preview_serial() > serial);
                }
            }
            println!("BE5_CENSUS {id} slot={} skill={:?} mode={:?} level={} srvdofunc={:?} missiles={:?} exposed={exposed} replays={replays:?}",
                s.slot, s.skill, s.mode, s.level, s.srvdofunc, s.missiles);
            if exposed {
                exposed_total += 1;
                assert_eq!(replays, Some(true), "{id} slot {} replays", s.slot);
            }
        }
    }
    println!("BE5_CENSUS exposed_total={exposed_total}");
    assert_eq!(exposed_total, 79, "58 earlier picks, ten walls, nine missiles and two cold arrows");
}

const VAMPIRES: [&str; 9] = ["vampire1", "vampire2", "vampire3", "vampire4", "vampire5", "vampire6", "vampire7", "vampire8", "vampire9"];

/// Picker exposure, the reused VampireFireball / VampireMissile /
/// MonColdArrow casts at 60 Hz with a receiver, and VampireFirewall on the wall route. Prints `BE5S5_*` lines.
#[test]
fn installed_be5_skills5_casts() {
    use d2r_game::missile_collision::EndKind::{Barrier, RangeEnd, Unit};
    if installed("installed_be5_skills5_casts").is_none() { return }
    let mut failures = Vec::new();
    // Picker: every new slot is offered; the earlier BE5 rows stay offered; VampireMeteor stays hidden.
    let mut ui = seam::picker().unwrap();
    let mut expect = vec![("summoner", 4u8, true), ("cr_archer7", 2, true), ("cr_archer8", 2, true),
        ("cr_archer6", 2, true), ("cr_archer7", 3, false), ("cr_archer8", 3, false), ("mephisto", 3, true),
        ("duriel", 1, true), ("baalcrab", 1, true), ("baalcrab", 2, true), ("andariel", 1, true)];
    for v in VAMPIRES { expect.extend([(v, 1, true), (v, 2, true), (v, 3, false), (v, 4, true)]); }
    for (id, slot, offered) in expect {
        let picked = ui.select_by_name(id) && ui.pick_skill(slot);
        println!("BE5S5_PICKER {id} slot={slot} offered={picked}");
        if picked != offered { failures.push(format!("{id} slot {slot} offered={picked}, expected {offered}")); }
    }
    let root = root();
    let mut runs = Vec::new();
    for v in VAMPIRES { runs.extend([(v, 169u16), (v, 333)]); }
    runs.extend([("cr_archer7", 341), ("cr_archer8", 341)]);
    for (monster, id) in runs {
        let run = match seam::reuse_run(&root, monster, id) {
            Ok(run) => run,
            Err(e) => { failures.push(format!("{monster} {id}: {e}")); continue; }
        };
        println!("BE5S5_REUSE {monster} {id} {} slot={} duration={:.4} launch={:.6} flight={:?} start={:?} flash={:?} children={:?} withheld={:?} model={:?} launches={:?} contacts={:?} start_sounds={} peaks[flash,overlay,flight,children]={:?} spawned={:?} light_frames={} peak_lights={} wrist_ticks={}",
            run.name, run.slot, run.duration, run.launch_s, run.flight, run.flight_start, run.flash, run.children, run.withheld, run.model,
            run.launches, run.contacts, run.start_sounds, run.peaks, run.spawned, run.light_frames, run.peak_lights, run.wrist_ticks);
        for omission in &run.omissions { println!("BE5S5_OMISSION {monster} {id}: {omission}"); }
        let mut check = |ok: bool, what: &str| if !ok { failures.push(format!("{monster} {id}: {what}")); };
        check(run.launches.len() == 2, "two launches (cast and replay)");
        check(run.contacts == [0, 1] && run.receiver_hits == 2, "one actor contact per cast");
        let (slot, range, program) = match id {
            169 => (1, 30, "/vfx_exp_arrow_explode_vampire_fireball.particles"),
            333 => (4, 40, "/vfx_exp_arrow_explode_vampire_missile.particles"),
            341 => (2, 20, "/fx_ice_arrow_explode.particles"),
            _ => unreachable!(),
        };
        check(run.slot == slot, "prepared slot");
        check(run.ends.iter().map(|end| end.end).eq([Unit, Barrier, RangeEnd]), "actor, barrier and open range");
        for end in &run.ends {
            println!("BE5S5_END {monster} {id} {end:?}");
            check(if end.end == RangeEnd { end.tick == range } else { end.tick < range }, "termination tick");
            if id == 341 && end.end == RangeEnd {
                check(end.spawns.is_empty(), "no open-range cold impact");
                continue;
            }
            check(end.spawns.len() == 1 && end.spawns[0].0.ends_with(program), "one source-filtered impact");
            if id == 333 {
                let centre = |x: f32| (x / 2.).floor() * 2. + 1.;
                let [x, y, z] = end.impact;
                check(end.spawns.first().is_some_and(|(_, at)| at.iter().zip([centre(x), y, centre(z)])
                    .all(|(v, expected)| (v - expected).abs() < 1e-4)), "child 42 at parent cell centre");
                check(end.empty[0] == [([0, -1], 1), ([0, 0], 0), ([1, 0], 2)]
                    && end.empty[1] == [([-1, 0], 4)], "child 265 seeded offsets and RandStart");
            }
        }
        check(run.peaks[2] > 0, "the flight draws");
        check(run.peaks[3] > 0, "the contact children draw");
        match id {
            169 | 333 => {
                check(run.flash.as_ref().is_some_and(|(bone, time, wrist)| bone == "L_Wrist" && *time == 0.0 && *wrist), "the wrist mount");
                check(run.peaks[0] > 0 && run.wrist_ticks > 0, "the wrist draws");
                check((run.launch_s - 0.2).abs() < 1e-5, "Vampire cast action");
                check(run.spawned.len() == 1 && run.spawned.get("explodingarrowexp") == Some(&2), "only centre children draw");
                check(run.light_frames > 0, "the wrist light is admitted");
            }
            _ => {
                check(run.flash.is_none(), "no cast flash");
                check(run.flight.0 == "coldarrow" && run.flight.1 == "ice_arrow" && run.flight.2.is_none(), "the untracked coldarrow flight");
                check(run.model.as_ref().is_some_and(|(_, track)| track.is_none()) && run.model_frames > 0, "the untracked arrow model");
                check(run.flight_start.is_some_and(|at| at.iter().zip([0., 5., 2.]).all(|(v, expected)| (v - expected).abs() < 1e-4)),
                    "cold trail starts at the installed entity offset");
                check(run.spawned.get("iceexplode") == Some(&2), "one iceexplode per contact");
                check((run.launch_s - 0.166_666_7).abs() < 1e-4, "release at 0.1667 s");
            }
        }
        if id == 333 {
            check(run.flight.0 == "firehead" && run.flight.1 == "vampire_missile", "the firehead flight");
            check(run.withheld.iter().any(|w| w == "fireexplosion2"), "fireexplosion2 withheld (empty entry)");
        }
    }
    for monster in std::iter::once("summoner").chain(VAMPIRES) {
        match seam::vampire_firewall(&root, monster) {
            Ok(wall) => {
                println!("BE5S5_WALL {monster} {} clip={} release={:.4} programs={:?} units={} pulse_peak={}", wall.label, wall.clip, wall.release_s, wall.programs, wall.units.len(), wall.pulse_peak);
                for (label, program, delay, anchor) in &wall.units { println!("BE5S5_WALL_UNIT {monster} {label} {program} delay={delay:.4} at={anchor:?}"); }
                for policy in wall.policies.iter().take(8) { println!("BE5S5_WALL_POLICY {monster} {policy}"); }
                let (clip, release, mount) = if monster == "summoner" {
                    ("skill1", 8. / 25., "/fx_sommoner_skill1_obj.particles")
                } else {
                    ("cast", 5. / 25., "/vfx_vampire1_cast.particles")
                };
                let flames: Vec<_> = wall.units.iter().filter(|u| u.1.ends_with("/vfx_ground_fire_firewall_vampire.particles")).collect();
                if wall.label != "VampireFirewall" || wall.clip != clip || (wall.release_s - release).abs() > 1e-5
                    || (wall.flame_life_s - 90. / 25.).abs() > 1e-5
                    || !wall.units.iter().all(|u| wall.programs.contains(&u.1))
                    || !wall.programs.iter().any(|key| key.ends_with(mount))
                    || (monster == "summoner" && wall.pulse_peak == 0)
                    || (monster != "summoner" && wall.units.iter().filter(|u| u.1.ends_with(mount) && u.2 == 0.).count() != 1)
                    || flames.len() < 3 || flames[0].0 != "VampireFirewall centre flame" || flames[0].2 != wall.release_s
                    || !flames[1..].iter().all(|u| u.2 > wall.release_s && u.2 <= wall.release_s + 10. / 25. && u.3 != flames[0].3)
                {
                    failures.push(format!("{monster} VampireFirewall timing, flame schedule or mounted program"));
                }
            }
            Err(e) => failures.push(format!("{monster} VampireFirewall: {e}")),
        }
    }
    for failure in &failures { println!("BE5S5_FAIL {failure}"); }
    assert!(failures.is_empty(), "{failures:#?}");
}
