//! The Bestiary callers of `clip_fx`, which reads a finite SpawnVFX `translationOffset`
//! into `ClipFx::translation_offset` instead of listing it in `unported`.
//!
//! - The Baal throne curse flash keeps its authored translation and loads again.
//! - The timed path carries the offset of an admitted SpawnVFX to its mount, in the frame of the socket (the engine's
//!   spawn transform: the attach bone, or the unit frame for a detached event).
//! - The exact detached admissions (Jamella runes, Fallen blood arc) still refuse an event with an offset.
//!
//! The `installed_*` tests read the installed game through `D2R_GAME_FILES`.

use d2r_bestiary_view::bestiary_view::clipfx_seam::{TimedPlacement, throne_flash, timed_placements};
use serde_json::{Value, json};

const THRONE: &str = "data/hd/character/enemy/baalthrone/animation/combined.timelines";
const JAMELLA: &str = "data/hd/character/npc/jamella/animation/combined.timelines";
const JAMELLA_RUNES: &str = "data/hd/vfx/particles/character/npc/jamella/vfx_jamella_writing_runes.particles";
const FALLEN: &str = "data/hd/character/enemy/fallen1/animation/combined.timelines";
const FALLEN_ARC: &str = "data/hd/vfx/particles/character/enemy/fallen1/death/vfx_fallen_bloodarc.particles";

struct Spawn<'a> {
    program: &'a str,
    bone: &'a str,
    orientation: &'a str,
    offset: [f64; 3],
    rotation: [f64; 3],
    attach: bool,
    time: f64,
}

impl Spawn<'_> {
    fn event(&self) -> Value {
        let v = |o: [f64; 3]| json!({"x": o[0], "y": o[1], "z": o[2]});
        json!({"type": "SpawnVFX", "eventTimestamp": self.time, "duration": 0.0, "eventParams": [
            {"parameterName": "filename", "value": self.program},
            {"parameterName": "attachToEntity", "value": self.attach},
            {"parameterName": "boneName", "value": self.bone},
            {"parameterName": "orientationBoneName", "value": self.orientation},
            {"parameterName": "translationOffset", "value": v(self.offset)},
            {"parameterName": "rotationOffset", "value": v(self.rotation)},
            {"parameterName": "hardKillOnTimeout", "value": false},
            {"parameterName": "attachToDeadBody", "value": false}
        ]})
    }
}

fn spawn<'a>(program: &'a str, bone: &'a str, offset: [f64; 3]) -> Spawn<'a> {
    Spawn { program, bone, orientation: "", offset, rotation: [0.; 3], attach: true, time: 0.25 }
}

fn timeline(clip: &str, events: &[Spawn<'_>]) -> Value {
    json!({"timelines": {clip: {"duration": 1.0, "animationEvents": events.iter().map(Spawn::event).collect::<Vec<_>>()}}})
}

/// The installed game files (`D2R_GAME_FILES`).
fn installed() -> &'static d2r_assets::gamefiles::GameFiles {
    d2r_assets::gamefiles::require()
}

fn read_json(game: &d2r_assets::gamefiles::GameFiles, path: &str) -> Value {
    let bytes = game.read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The authored (program, bone, timestamp, translation) of every SpawnVFX in `clip`, straight from the JSON.
fn authored(source: &Value, clip: &str) -> Vec<(String, String, f64, [f32; 3], String)> {
    source["timelines"][clip]["animationEvents"].as_array().into_iter().flatten().filter(|e| e["type"] == "SpawnVFX").map(|e| {
        let p = |name: &str| e["eventParams"].as_array().into_iter().flatten().find(|p| p["parameterName"] == name).map(|p| p["value"].clone()).unwrap_or(Value::Null);
        let o = p("translationOffset");
        let offset = ["x", "y", "z"].map(|c| o[c].as_f64().unwrap_or(0.) as f32);
        (p("filename").as_str().unwrap_or("").to_ascii_lowercase(), p("boneName").as_str().unwrap_or("").to_string(),
            f64::from(e["eventTimestamp"].as_f64().unwrap() as f32), offset, p("orientationBoneName").as_str().unwrap_or("").to_string())
    }).collect()
}

#[test]
fn throne_flash_keeps_its_authored_translation() {
    let program = "data/hd/vfx/particles/test/throne_flash.particles";
    let flash = |s: Spawn<'_>| throne_flash(&timeline("skill3", &[s]), "skill3");
    let necklace = || Spawn { orientation: "necklace", ..spawn(program, "necklace", [1.5, -0.25, 3.0]) };
    assert_eq!(flash(necklace()), Ok((program.to_string(), "necklace".to_string(), [1.5, -0.25, 3.0], 0.75)));
    // Still refused: a rotation offset, a detached owner, another socket, no orientation socket.
    for refused in [Spawn { rotation: [0., 90., 0.], ..necklace() }, Spawn { attach: false, ..necklace() },
        Spawn { bone: "head", orientation: "head", ..necklace() }, Spawn { orientation: "", ..necklace() }]
    {
        assert!(flash(refused).is_err());
    }
    // An unreadable authored translation (clip_fx reads it as zero) is refused, not drawn at the socket.
    let mut unreadable = timeline("skill3", &[necklace()]);
    unreadable["timelines"]["skill3"]["animationEvents"][0]["eventParams"][4]["value"]["x"] = json!("one");
    assert_eq!(throne_flash(&unreadable, "skill3"), Err("invalid original Baal throne curse flash duration or offset".into()));
}

#[test]
fn installed_throne_flash() {
    let game = installed();
    let source = read_json(game, THRONE);
    let (program, bone, offset, active) = throne_flash(&source, "skill3").unwrap();
    let [(authored_program, authored_bone, time, authored_offset, orientation)] = authored(&source, "skill3").try_into().unwrap();
    assert_eq!((program.to_ascii_lowercase(), bone.as_str(), offset, orientation.as_str()), (authored_program, authored_bone.as_str(), authored_offset, "necklace"));
    assert_ne!(offset, [0.; 3]);
    assert!((f64::from(active) - (1.0 - time)).abs() < 1e-6);
    println!("CLIPFX throne {program} on {bone} translation {offset:?} active {active}");
}

#[test]
fn timed_placements_carry_the_translation_offset() {
    let reference = "data/hd/character/enemy/test/animation/combined.timelines";
    let debris = "data/hd/vfx/particles/test/debris.particles";
    let source = timeline("skill1", &[
        spawn(debris, "root", [-2.75, 0., -0.4]),
        // Same program, socket and time with another offset: a second placement, not a duplicate.
        spawn(debris, "root", [-0.72, 0., 4.1]),
        spawn("data/hd/vfx/particles/test/flash.particles", "root", [0., 2., 0.]),
        spawn("data/hd/vfx/particles/test/plain.particles", "head", [0.; 3]),
        // Still withheld: an orientation socket or a rotation offset.
        Spawn { orientation: "root", ..spawn("data/hd/vfx/particles/test/oriented.particles", "root", [0., 0., 8.]) },
        Spawn { rotation: [0., 0., 45.], ..spawn("data/hd/vfx/particles/test/rotated.particles", "root", [1., 0., 0.]) },
    ]);
    let placed: Vec<_> = timed_placements(reference, &source, "skill1").into_iter().map(|p| (p.program, p.offset)).collect();
    assert_eq!(placed, [
        (debris.to_string(), [-2.75, 0., -0.4]),
        (debris.to_string(), [-0.72, 0., 4.1]),
        ("data/hd/vfx/particles/test/flash.particles".to_string(), [0., 2., 0.]),
        ("data/hd/vfx/particles/test/plain.particles".to_string(), [0.; 3]),
    ]);
}

#[test]
fn exact_detached_admissions_refuse_an_offset() {
    let runes = |offset| Spawn { attach: false, time: 2.1, ..spawn(JAMELLA_RUNES, "root", offset) };
    let admitted = timed_placements(JAMELLA, &timeline("skill2", &[runes([0.; 3])]), "skill2");
    assert_eq!(admitted.iter().map(|p| (p.detached, p.offset)).collect::<Vec<_>>(), [(true, [0.; 3])]);
    assert_eq!(timed_placements(JAMELLA, &timeline("skill2", &[runes([1., 0., 0.])]), "skill2"), Vec::<TimedPlacement>::new());

    let arc = |offset| Spawn { attach: false, time: 0.3, ..spawn(FALLEN_ARC, "neck_bind_jnt", offset) };
    assert_eq!(timed_placements(FALLEN, &timeline("death", &[arc([0.; 3])]), "death").len(), 1);
    assert_eq!(timed_placements(FALLEN, &timeline("death", &[arc([0., 0., 1.])]), "death"), Vec::<TimedPlacement>::new());
}

#[test]
fn detached_monster_guards() {
    const PATH: &str = "data/hd/character/enemy/barricadetower/animation/combined.timelines";
    const HIT: &str = "data/hd/vfx/particles/character/enemy/barricadetower/barricadetower_gethit.particles";
    let hit = || Spawn { attach: false, ..spawn(HIT, "", [0., 2., 0.]) };
    let clip = |event: Spawn<'_>| timeline("gethit", &[event]);
    let placed = |source: &Value| timed_placements(PATH, source, "gethit");
    let single = placed(&clip(hit()));
    assert_eq!(single, vec![TimedPlacement {
        program: HIT.into(), bone: String::new(), time: 0.25, offset: [0., 2., 0.], detached: true,
    }]);
    assert_eq!(placed(&timeline("gethit", &[hit(), hit()])), single);
    let shifted = Spawn { offset: [0., 3., 0.], ..hit() };
    assert_eq!(placed(&timeline("gethit", &[hit(), shifted])).len(), 2);

    for refused in [
        Spawn { attach: true, ..hit() },
        Spawn { bone: "root", ..hit() },
        Spawn { orientation: "root", ..hit() },
        Spawn { rotation: [0., 90., 0.], ..hit() },
        Spawn { time: -0.5, ..hit() },
        Spawn { program: "another.particles", ..hit() },
    ] {
        assert!(placed(&clip(refused)).is_empty());
    }
    assert!(timed_placements(PATH, &timeline("death", &[hit()]), "death").is_empty());
    assert!(timed_placements(&PATH.replace("/enemy/", "/player/"), &clip(hit()), "gethit").is_empty());
    let mut invalid = clip(hit());
    invalid["timelines"]["gethit"]["animationEvents"][0]["duration"] = json!(0.5);
    assert!(placed(&invalid).is_empty());
    let mut invalid = clip(hit());
    invalid["timelines"]["gethit"]["animationEvents"][0]["eventParams"][4]["value"]["x"] = json!(1e100);
    assert!(placed(&invalid).is_empty());
}

#[test]
fn installed_detached_monster_effects() {
    use d2r_particles::pvm::{EffectInstance, EffectProgram, InstanceConfig, capture};
    use std::sync::Arc;

    let game = installed();
    for (actor, clip, bone_name, file) in [
        ("barricadetower", "death", "root", "barricadetower_death"),
        ("barricadetower", "gethit", "", "barricadetower_gethit"),
        ("darkelder", "death", "root", "fx_darkwanderer_death"),
        ("fallen1", "skill1", "spine_03_bind_jnt", "vfx_fallen_skill1"),
        ("mephisto", "death", "root", "vfx_mephisto_death"),
        ("mephistospirit", "attack1", "", "vfx_mephisto_spirit_attack_bottom"),
        ("nihlathakboss", "death", "root", "vfx_nihlathakboss_death_eruption_crack"),
        ("nihlathakboss", "death", "root", "vfx_nihlathakboss_death_lightrays"),
        ("sandmaggot1", "skill1", "root", "vfx_sandmaggot_skill1"),
        ("sandmaggot1", "skill2", "root", "vfx_sandmaggot_skill1"),
    ] {
        let path = format!("data/hd/character/enemy/{actor}/animation/combined.timelines");
        let source = read_json(game, &path);
        let suffix = format!("/{file}.particles");
        let expected: Vec<_> = authored(&source, clip).into_iter()
            .filter(|(program, bone, _, _, orient)| program.ends_with(&suffix) && bone == bone_name && orient.is_empty())
            .map(|(program, bone, time, offset, _)| TimedPlacement { program, bone, time, offset, detached: true })
            .collect();
        assert_eq!(expected.len(), 1, "{actor} {clip}");
        let placed = timed_placements(&path, &source, clip);
        let actual: Vec<_> = placed.iter().filter(|p| p.program.ends_with(&suffix)).cloned().collect();
        assert_eq!(actual, expected, "{actor} {clip}");
        // Nihlathak also declares blood and vortex, which need separate renderer support.
        let count = if actor == "nihlathakboss" { 2 } else { 1 };
        assert_eq!(placed.iter().filter(|p| p.detached).count(), count, "{actor} {clip}");
        let event = &actual[0];
        let duration = source["timelines"][clip]["duration"].as_f64().unwrap();
        assert!(event.time >= 0. && event.time < duration, "{event:?}");
        let bytes = game.read(&event.program).unwrap();
        let program = Arc::new(EffectProgram::bind(&bytes).unwrap());
        let plans = capture::plan(&program).unwrap();
        let mut vm = EffectInstance::new(Arc::clone(&program), InstanceConfig { native_axes: true, ..Default::default() }).unwrap();
        vm.set_object_context(false);
        assert_eq!(plans.len(), vm.layer_count());
        let ticks = ((duration - event.time) * 60.).ceil() as usize;
        let live = (0..ticks).any(|_| {
            vm.tick_frame(1. / 60.).unwrap();
            program.layers.iter().enumerate().any(|(i, layer)| !layer.renderers.is_empty() && vm.alive(i) != 0)
        });
        assert!(live, "{actor} {clip} {event:?}");
        println!("DETACHED {actor} {clip} {event:?} layers={}", plans.len());
    }
}

#[test]
fn installed_timed_translation_offsets() {
    let game = installed();
    for (monster, clip, admitted) in [("boneprison1", "skill1", 3), ("bear", "skill1", 1), ("councilmember1", "skill1", 1), ("siegebeast1", "attack2", 0)] {
        let path = format!("data/hd/character/enemy/{monster}/animation/combined.timelines");
        let source = read_json(game, &path);
        // The timed path admits the attached events without an orientation socket and carries their translation.
        let expected: Vec<_> = authored(&source, clip).into_iter().filter(|(.., orientation)| orientation.is_empty())
            .map(|(program, bone, time, offset, _)| (program, bone, time, offset)).collect();
        let placed: Vec<_> = timed_placements(&path, &source, clip).into_iter().map(|p| (p.program, p.bone, p.time, p.offset)).collect();
        assert_eq!(placed, expected, "{monster} {clip}");
        assert_eq!(placed.len(), admitted, "{monster} {clip}");
        assert!(placed.iter().all(|(.., offset)| *offset != [0.; 3]), "{monster} {clip}");
        println!("CLIPFX timed {monster} {clip}: {placed:?}");
    }
}

#[test]
fn timed_mount_places_the_offset_in_the_socket_frame() {
    use d2r_bestiary_view::bestiary_view::clipfx_seam::socket_offset_in_actor_space;
    use glam::{Mat4, Quat, Vec3};
    let close = |a: Vec3, b: Vec3| a.abs_diff_eq(b, 1e-4);
    // A turned, scaled and moved actor world (the Bestiary's world0 turns the rig to its facing).
    let world = Mat4::from_scale_rotation_translation(Vec3::splat(1.25), Quat::from_rotation_y(0.7) * Quat::from_rotation_x(-0.2), Vec3::new(3., -1., 9.));
    // An attach bone in actor space: turned, scaled, away from the root.
    let bone = Mat4::from_scale_rotation_translation(Vec3::splat(0.8), Quat::from_rotation_y(0.9) * Quat::from_rotation_z(0.3), Vec3::new(0.5, 4., -1.));
    for offset in [[0., 2., 0.], [-2.75, 0., -0.4], [1., 2., 3.]] {
        let o = Vec3::from_array(offset);
        let shift = Vec3::from_array(socket_offset_in_actor_space(&bone.to_cols_array(), offset));
        // The spawn point is T(offset) x bone x world: the offset in the bone frame, with the bone and world scale.
        let at = world.transform_point3(bone.w_axis.truncate() + shift);
        assert!(close(at, world.transform_point3(bone.transform_point3(o))), "{offset:?}: {at}");
        assert!(close(shift, bone.transform_vector3(o)), "{offset:?}: {shift}");
        // Not world axes: the world displacement is not the authored offset.
        assert!(!close(at - world.transform_point3(bone.w_axis.truncate()), o), "{offset:?}");
    }
    // A half turn of the bone flips a horizontal offset.
    let turned = Mat4::from_rotation_y(std::f32::consts::PI);
    let flipped = Vec3::from_array(socket_offset_in_actor_space(&turned.to_cols_array(), [-2.75, 0., -0.4]));
    assert!(close(flipped, Vec3::new(2.75, 0., 0.4)), "{flipped}");
    // Detached (the identity socket at the unit origin): the offset is in the unit frame, so the actor world turns it.
    let unit = Mat4::IDENTITY.to_cols_array();
    assert_eq!(socket_offset_in_actor_space(&unit, [-2.75, 0., -0.4]), [-2.75, 0., -0.4]);
    assert_eq!(socket_offset_in_actor_space(&bone.to_cols_array(), [0.; 3]), [0.; 3]);
}

#[test]
fn same_socket_monster_guards() {
    const PATH: &str = "data/hd/character/enemy/baalcrab/animation/combined.timelines";
    const CAST: &str = "data/hd/vfx/particles/character/enemy/baalcrab/baal_handcast.particles";
    let wrist = || Spawn { orientation: "r_wrist_end", ..spawn(CAST, "R_Wrist_END", [-2., 0., 0.]) };
    let clip = |event: Spawn<'_>| timeline("skill1", &[event]);
    let placed = |source: &Value| timed_placements(PATH, source, "skill1");
    let single = placed(&clip(wrist()));
    assert_eq!(single.len(), 1);
    assert!(!single[0].detached);
    assert_eq!(single[0].offset, [-2., 0., 0.]);
    // The explicit identity frame and the default frame represent the same dispatch.
    assert_eq!(placed(&timeline("skill1", &[wrist(), Spawn { orientation: "", ..wrist() }])), single);
    let shifted = Spawn { offset: [-1., 0., 0.], ..wrist() };
    assert_eq!(placed(&timeline("skill1", &[wrist(), shifted])).len(), 2);

    for refused in [
        Spawn { orientation: "root", ..wrist() },
        Spawn { attach: false, ..wrist() },
        Spawn { rotation: [0., 90., 0.], ..wrist() },
        Spawn { program: "another.particles", ..wrist() },
    ] {
        assert!(placed(&clip(refused)).is_empty());
    }
    assert!(timed_placements(PATH, &timeline("death", &[wrist()]), "death").is_empty());
    assert!(timed_placements(&PATH.replace("/enemy/", "/player/"), &clip(wrist()), "skill1").is_empty());
    let mut invalid = clip(wrist());
    invalid["timelines"]["skill1"]["animationEvents"][0]["eventParams"][4]["value"]["x"] = json!(1e100);
    assert!(placed(&invalid).is_empty());
}

#[test]
fn installed_same_socket_monster_effects() {
    use d2r_particles::pvm::{EffectInstance, EffectProgram, InstanceConfig, capture};
    use std::sync::Arc;

    let game = installed();
    for (actor, clip, socket, file) in [
        ("baalcrab", "death", "Bone_C_mouth_up", "baal_mouthfluids"),
        ("baalcrab", "skill1", "R_Wrist_END", "baal_handcast"),
        ("baalthrone", "skill3", "necklace", "baalthrone_skill3"),
        ("catapult1", "attack1", "root", "vfx_catapult1_attack_light"),
        ("catapult1", "death", "root", "vfx_catapult1_death_debris"),
        ("evilhut", "gethit", "root", "vfx_evilhut_gethit"),
        ("minionspawner1", "attack1", "root", "vfx_minionspawner_attack1"),
        ("scarab1", "death", "L_Calf_no_chunk", "vfx_scarab_bloodspray"),
        ("siegebeast1", "death", "root", "vfx_siegebeast_death_dirtspray"),
        ("vilemother1", "skill1", "chest", "vfx_vilemother_skill1_blood"),
    ] {
        let path = format!("data/hd/character/enemy/{actor}/animation/combined.timelines");
        let source = read_json(game, &path);
        let suffix = format!("/{file}.particles");
        let expected: Vec<_> = authored(&source, clip).into_iter()
            .filter(|(program, bone, _, _, orient)| program.ends_with(&suffix) && bone == socket && orient == socket)
            .map(|(program, bone, time, offset, _)| TimedPlacement { program, bone, time, offset, detached: false })
            .collect();
        assert_eq!(expected.len(), 1, "{actor} {clip}");
        let placed = timed_placements(&path, &source, clip);
        let actual: Vec<_> = placed.iter().filter(|p| p.program.ends_with(&suffix)).cloned().collect();
        assert_eq!(actual, expected, "{actor} {clip}");
        // The second Scarab spray uses another orientation bone. Siege Beast dust
        // is a separate program even though it also attaches to root.
        if actor == "siegebeast1" || actor == "scarab1" {
            assert_eq!(placed, expected, "{actor} {clip}");
        }
        let event = &actual[0];
        let duration = source["timelines"][clip]["duration"].as_f64().unwrap();
        assert!(event.time >= 0. && event.time < duration, "{event:?}");
        // Probe the original program without a renderer or a synthetic mesh.
        let bytes = game.read(&event.program).unwrap();
        let program = Arc::new(EffectProgram::bind(&bytes).unwrap());
        let plans = capture::plan(&program).unwrap();
        let mut vm = EffectInstance::new(program, InstanceConfig { native_axes: true, ..Default::default() }).unwrap();
        vm.set_object_context(false);
        assert_eq!(plans.len(), vm.layer_count());
        let ticks = ((duration - event.time) * 60.).ceil() as usize;
        let live = (0..ticks).any(|_| {
            vm.tick_frame(1. / 60.).unwrap();
            (0..vm.layer_count()).any(|i| vm.alive(i) != 0)
        });
        assert!(live, "{actor} {clip} {event:?}");
        println!("CLIPFX {actor} {clip} {event:?} layers={}", plans.len());
    }
}

fn check_socket_records(actor: &str, mode: &str, clip: &str, socket: &str, time: f32, channels: [bool; 3]) {
    use d2r_bestiary_view::bestiary_view::monster_fx_seam::socket_records;
    let _ = installed();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let sample = socket_records(root, actor, mode, clip).unwrap();
    let peak = [0, 1, 2].map(|i| sample.counts.iter().map(|n| n[i]).max().unwrap());
    let first = sample.counts.iter().position(|row| *row != [0; 3]).map(|i| i + 1);
    println!("SOCKET {actor} {mode} {:?} generic={} first={first:?} peak_points_quads_decals={peak:?} alive={:?}",
        sample.event, sample.before, sample.peaks);
    // Geometry-only packing refuses the light, and returns an empty list for the omitted liquid renderers.
    let expected = if actor == "catapult1" { "no renderable mesh/billboard samples" } else { "no original visual draws" };
    assert!(sample.before.contains(expected), "{}", sample.before);
    assert_eq!(sample.event.bone, socket);
    assert_eq!(sample.event.time, f64::from(time));
    assert!(!sample.event.detached && sample.event.target.is_none());
    assert_eq!(peak.map(|n| n > 0), channels);
    // The preview has no scene collision. These child layers require an actual hit.
    match actor {
        "baalcrab" => assert_eq!(sample.peaks[7], 0),
        "scarab1" => assert_eq!([sample.peaks[5], sample.peaks[6]], [0, 0]),
        "vilemother1" => assert_eq!(sample.peaks[8], 0),
        _ => {}
    }
}

#[test]
fn installed_socket_baal_mouth() {
    let machine = read_json(installed(), "data/hd/character/enemy/baalcrab/baalcrab_state_machine.json");
    let death = machine["states"].as_array().unwrap().iter().find(|state| state["name"] == "State_Death").unwrap();
    assert_eq!(death["modeId"], 0);
    assert_eq!(death["enableVfxAttributes"], false);
    assert_eq!(death["animationBindings"]["hth"], json!(["death"]));
    check_socket_records("baalcrab", "DT", "death", "Bone_C_mouth_up", 3.46666718, [false, true, false]);
}

#[test]
fn installed_socket_catapult_light() {
    check_socket_records("catapult1", "A1", "attack1", "root", 0.166666687, [true, false, false]);
}

#[test]
fn installed_socket_scarab_spray() {
    check_socket_records("scarab1", "DT", "death", "L_Calf_no_chunk", 0.13333334, [false, true, false]);
}

#[test]
fn installed_socket_vilemother_decal() {
    check_socket_records("vilemother1", "S1", "skill1", "chest", 0., [false, false, true]);
}
