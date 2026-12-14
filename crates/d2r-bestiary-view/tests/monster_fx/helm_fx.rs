//! Installed mounted item controls. The view and VM run on CPU here; the item pass's
//! successful/failed staging decision is supplied explicitly.
use d2r_bestiary_view::bestiary_view::helm_fx::{Frame, Preview, validate_helm_mesh};
use d2r_render::map_cows::{attachment, item_models};
use d2r_render::map_particles::castapi::diabclip::{OBJFX_SIDE, objfx_side};
use std::{path::Path, sync::Arc};

fn load(hd: &str, head: Option<&str>) -> Preview {
    d2r_assets::gamefiles::require();
    Preview::load(Path::new(env!("CARGO_MANIFEST_DIR")), hd, head).unwrap_or_else(|e| panic!("{hd} head={head:?}: {e}"))
}

fn walk(preview: &mut Preview, phase: f32, elapsed: f64, staged: bool) -> Frame {
    preview.walk(phase, elapsed, staged).unwrap_or_else(|e| {
        panic!(
            "head={:?} phase={phase} elapsed={elapsed} staged={staged}: {e}",
            preview.head()
        )
    })
}

fn mounted(frame: &Frame, tick: u64) {
    let status = &frame.status;
    assert_eq!(frame.tick, Some(tick), "{status}");
    assert_eq!(frame.refusals, 0, "{status}");
    assert!(frame.staged.is_some(), "{status}");
    assert_eq!(frame.emitter, frame.staged, "{status}");
}

fn visible(frame: &Frame, tick: u64) {
    mounted(frame, tick);
    let status = &frame.status;
    assert!(matches!(frame.live.as_slice(), [(_, true)]), "{status}");
    assert_eq!(frame.draws.len(), 1, "{status}");
    assert_eq!(frame.draws[0].frame, tick as usize, "{status}");
}

fn startup(preview: &mut Preview, phase: f32, elapsed: f64) -> Frame {
    let init = walk(preview, phase, elapsed, true);
    mounted(&init, 1);
    assert!(init.live.is_empty() && init.draws.is_empty(), "{}", init.status);
    // Sample mid-tick to avoid rounding down at the 1/60 s boundary after a long idle.
    let first = walk(preview, phase, elapsed + 1.5 / 60., true);
    visible(&first, 2);
    first
}

fn absent(frame: &Frame) {
    let status = &frame.status;
    assert!(
        frame.staged.is_none() && frame.emitter.is_none() && frame.tick.is_none(),
        "{status}"
    );
    assert!(frame.draws.is_empty() && frame.live.is_empty(), "{status}");
    assert_eq!(frame.refusals, 0, "{status}");
}

fn check_bytes(actual: &[u8], expected: &[u8], label: &str, status: &str) {
    assert_eq!(actual.len(), expected.len(), "{label} byte count: {status}");
    if let Some(i) = actual.iter().zip(expected).position(|(a, b)| a != b) {
        panic!("{label} byte {i}: got {} expected {}: {status}", actual[i], expected[i]);
    }
}

fn installed_context(hd: &str, owner: &str, mesh_name: &str, bone_name: &str, program: &str) {
    let mut preview = load(hd, None);
    assert_eq!(preview.head(), Some("lit"), "{hd} default head");
    let game = d2r_assets::gamefiles::require();
    let unit = game.read(&format!("data/hd/character/enemy/{hd}.json")).unwrap();
    let (path, socket, transform) = attachment(&unit, "head", "lit").unwrap();
    assert_eq!(socket, "helmet");
    let item = game.read(&path).unwrap();
    let definition = d2r_assets::actor::read_actor_definition(&item, "lit").unwrap();
    let visible_layers = definition.models[0].visible_layers;
    let paths = item_models(&item).unwrap();
    let bytes = game.read(&paths[0]).unwrap();
    let mut reader = d2r_assets::gr2::Reader::new(&bytes).unwrap();
    let model = d2r_assets::model::read_model(&mut reader).unwrap();
    let mesh = &model.meshes[0];
    println!(
        "BE6_HELM actor={hd} skinned={} rigid_bone={:?} bone_names={:?} render_layer={} visible_layers={visible_layers} vertices={}",
        mesh.skinned,
        mesh.rigid_bone,
        mesh.bone_names,
        mesh.render_layer,
        mesh.vertices.len()
    );
    assert!(!mesh.skinned && mesh.bone_names.is_empty());
    assert_eq!(mesh.rigid_bone.as_deref(), Some(bone_name));
    assert_ne!(mesh.render_layer & visible_layers, 0);
    let rig = d2r_assets::model::embedded_rigid_binding(&mut reader, 0).unwrap();
    assert_eq!(rig.0.name, bone_name);
    validate_helm_mesh(mesh, visible_layers, Some(&rig)).unwrap();
    let (entity, name, local, effect) = preview
        .binding()
        .unwrap_or_else(|| panic!("{hd} {path} {program}: missing mounted bank"));
    assert_eq!((entity, name), (owner, mesh_name), "{hd} {path} {program}");
    assert_eq!(name, mesh.name, "{hd} {path}");
    assert_eq!(local, transform, "{hd} {socket} mount");
    assert!(
        effect.key.to_ascii_lowercase().ends_with(program),
        "{hd} expected {program}, got {}",
        effect.key
    );
    let original: Vec<_> = mesh.vertices.iter().map(|v| (v.position, v.normal)).collect();
    let effect = effect.clone();
    let start = startup(&mut preview, 0., 10.);
    let later = walk(&mut preview, 0.35, 10.125, true);
    visible(&later, 8);
    assert_eq!(
        start.live, later.live,
        "context changed: {} -> {}",
        start.status, later.status
    );
    assert_ne!(
        start.emitter, later.emitter,
        "static Walk mount: {} -> {}",
        start.status, later.status
    );
    for frame in [start, later] {
        let draw = &frame.draws[0];
        let status = &frame.status;
        let packet = draw.data.as_ref().unwrap_or_else(|| panic!("missing packet: {status}"));
        let side = packet
            .side
            .get(OBJFX_SIDE)
            .unwrap_or_else(|| panic!("missing {OBJFX_SIDE}, got {:?}: {status}", packet.side.keys()));
        check_bytes(
            side,
            &objfx_side(std::slice::from_ref(&original), &packet.sample, [0.; 3]),
            OBJFX_SIDE,
            status,
        );
        assert!(
            draw.record < effect.records.len()
                && draw.record < effect.textures.len()
                && draw.record < effect.geometry.len(),
            "records={} textures={} geometry={}: {status}",
            effect.records.len(),
            effect.textures.len(),
            effect.geometry.len()
        );
        let record = &effect.records[draw.record];
        assert!(
            record.vs.1 > 0 && record.ps.1 > 0,
            "vs={:?} ps={:?}: {status}",
            record.vs,
            record.ps
        );
        assert!(record.material.iter().any(|&b| b != 0), "empty material: {status}");
        let textures = &effect.textures[draw.record];
        assert!(
            textures.iter().any(|p| !p.as_os_str().is_empty()),
            "textures={textures:?}: {status}"
        );
        let (vb, ib) = &effect.geometry[draw.record];
        assert_eq!(vb.len(), original.len() * 76, "{mesh_name} VFX76 bytes: {status}");
        for (i, (row, vertex)) in vb.chunks_exact(76).zip(&mesh.vertices).enumerate() {
            assert_eq!(
                row[44..48],
                vertex.uv[0].to_le_bytes(),
                "{mesh_name} vertex {i} U: {status}"
            );
            assert_eq!(
                row[48..52],
                vertex.uv[1].to_le_bytes(),
                "{mesh_name} vertex {i} V: {status}"
            );
        }
        let indices: Vec<_> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        check_bytes(ib, &indices, "indices", status);
        println!(
            "BE6_HELM actor={hd} program={} mesh={mesh_name} tick={} vertices={} indices={} world={:?}",
            effect.key,
            draw.frame,
            original.len(),
            indices.len() / 4,
            frame.emitter.unwrap()
        );
    }
}

#[test]
fn installed_be6_colbarb_mounted_helm_throw_context() {
    installed_context(
        "colbarbthrow",
        "entity_root",
        "duskdeep_MeshShape",
        "duskdeep_Mesh",
        "vfx_colbarbthrow_head_objfx2.particles",
    );
}

#[test]
fn installed_be6_colbarb_mounted_helm_frenzy_context() {
    installed_context(
        "colbarbfrenzy",
        "entity_model",
        "avengers_guardShape",
        "avengers_guard",
        "vfx_colbarb_helm_objfx.particles",
    );
}

#[test]
fn installed_be6_colbarb_mounted_helm_binding_guards() {
    let game = d2r_assets::gamefiles::require();
    let item = game.read("data/hd/items/armor/helmet/colbarbthrow_helm.json").unwrap();
    let bytes = game.read(&item_models(&item).unwrap()[0]).unwrap();
    let mut reader = d2r_assets::gr2::Reader::new(&bytes).unwrap();
    let mut mesh = d2r_assets::model::read_model(&mut reader).unwrap().meshes.remove(0);
    let mut rig = d2r_assets::model::embedded_rigid_binding(&mut reader, 0).unwrap();
    let mask = mesh.render_layer;
    assert!(validate_helm_mesh(&mesh, mask, None).is_err());
    assert!(validate_helm_mesh(&mesh, !mask, Some(&rig)).is_err());
    rig.1.translation[1] += 1.;
    assert!(validate_helm_mesh(&mesh, mask, Some(&rig)).is_err());
    // A translated placement is safe only when the inverse bind cancels it.
    rig.0.inverse[13] -= 1.;
    validate_helm_mesh(&mesh, mask, Some(&rig)).unwrap();
    let mut invalid = rig.clone();
    invalid.0.inverse[0] = f32::NAN;
    assert!(validate_helm_mesh(&mesh, mask, Some(&invalid)).is_err());
    rig.0.parent = 0;
    assert!(validate_helm_mesh(&mesh, mask, Some(&rig)).is_err());
    rig.0.parent = -1;
    rig.0.name.push_str("_other");
    assert!(validate_helm_mesh(&mesh, mask, Some(&rig)).is_err());
    mesh.rigid_bone = None;
    assert!(validate_helm_mesh(&mesh, mask, Some(&rig)).is_err());
    validate_helm_mesh(&mesh, mask, None).unwrap();
    mesh.skinned = true;
    assert!(validate_helm_mesh(&mesh, mask, None).is_err());
    mesh.skinned = false;
    mesh.bone_names.push("unexpected".into());
    assert!(validate_helm_mesh(&mesh, mask, None).is_err());
    mesh.bone_names.clear();
    mesh.vertices.clear();
    assert!(validate_helm_mesh(&mesh, mask, None).is_err());
}

fn resident(hd: &str, body_fx_parts: &[&str]) {
    // Head None alone keeps the selected armour's ObjectFX. The view must reload
    // that selection on equipment changes, even though it prepares the helm bank.
    {
        let mut equipped_body = load(hd, Some(""));
        assert_eq!(equipped_body.body_effect_count(), body_fx_parts.len(), "{hd}");
        assert!(
            equipped_body.resident_hidden_meshes().is_none(),
            "{hd}: body ObjectFX require a reload"
        );
        assert!(equipped_body.binding().is_some(), "{hd}: missing prepared helm");
        assert_eq!(equipped_body.head(), None, "{hd}");
        absent(&walk(&mut equipped_body, 0., 8., true));
    }

    // Select None for the keyed armour pieces. Both units retain their unkeyed
    // base body and helmet socket, and the normal loader can pool their gear.
    let mut preview =
        Preview::load_with_cleared_parts(Path::new(env!("CARGO_MANIFEST_DIR")), hd, Some(""), body_fx_parts)
            .unwrap_or_else(|e| panic!("{hd} cleared={body_fx_parts:?}: {e}"));
    assert_eq!(preview.body_effect_count(), 0, "{hd}");
    let hidden = preview
        .resident_hidden_meshes()
        .unwrap_or_else(|| panic!("{hd} cleared={body_fx_parts:?}: no resident equipment pool"))
        .to_vec();
    assert!(
        hidden.contains(&true) && hidden.contains(&false),
        "{hd}: expected only the base body visible"
    );
    let original = preview
        .binding()
        .unwrap_or_else(|| panic!("{hd}: Head None must still prepare the selection"))
        .3
        .clone();
    assert_eq!(preview.head(), None, "{hd} initial head");
    absent(&walk(&mut preview, 0., 8., true));
    for elapsed in [20., 200.] {
        let context = format!("{hd} {} elapsed={elapsed}", original.key);
        preview.select("lit").unwrap_or_else(|e| panic!("{context} equip: {e}"));
        assert_eq!(preview.head(), Some("lit"), "{context}");
        assert_eq!(preview.resident_hidden_meshes(), Some(hidden.as_slice()), "{context}");
        let bound = preview.binding().unwrap_or_else(|| panic!("{context}: lost binding"));
        assert!(
            Arc::ptr_eq(&original, bound.3),
            "{context}: replaced by {}",
            bound.3.key
        );
        startup(&mut preview, 0.1, elapsed);
        visible(&walk(&mut preview, 0.2, elapsed + 0.125, true), 8);
        preview.select("").unwrap_or_else(|e| panic!("{context} remove: {e}"));
        assert_eq!(preview.head(), None, "{context}");
        assert_eq!(preview.resident_hidden_meshes(), Some(hidden.as_slice()), "{context}");
        absent(&walk(&mut preview, 0.3, elapsed + 0.25, true));
        println!("BE6_HELM resident={hd} lit={elapsed} removed=true");
    }
}

#[test]
fn installed_be6_colbarb_mounted_helm_throw_resident() {
    resident("colbarbthrow", &["legs", "rarm", "larm", "torso"]);
}

#[test]
fn installed_be6_colbarb_mounted_helm_frenzy_resident() {
    resident(
        "colbarbfrenzy",
        &["legs", "rarm", "larm", "torso", "special1", "special2"],
    );
}

#[test]
fn installed_be6_colbarb_mounted_helm_clock_and_admission() {
    let mut preview = load("colbarbthrow", Some("lit"));
    startup(&mut preview, 0., 1700.);
    let active = walk(&mut preview, 0.2, 1700.125, true);
    visible(&active, 8);
    // Keep an independent stream entry for the same authored program. Losing the
    // item pass must remove only its own entry, without clearing the ambient stream.
    let stream = preview.stream();
    let mut ambient = stream
        .instances
        .values()
        .next()
        .unwrap_or_else(|| panic!("missing active stream: {}", active.status))
        .clone();
    ambient.serial = u64::MAX;
    let origin = ambient.spawned;
    stream.instances.insert(ambient.serial, ambient);
    let hidden = walk(&mut preview, 0.3, 1700.25, false);
    absent(&hidden);
    assert_eq!(preview.stream().instances.len(), 1, "{}", hidden.status);
    assert_eq!(preview.head(), Some("lit"), "{}", hidden.status);
    startup(&mut preview, 0.4, 1900.);
    let resumed = walk(&mut preview, 0.5, 1900.125, true);
    visible(&resumed, 8);
    let instances = &preview.stream().instances;
    assert_eq!(
        instances.get(&u64::MAX).map(|i| i.spawned),
        Some(origin),
        "ambient entry changed: {}",
        resumed.status
    );
    assert_eq!(instances.len(), 2, "{}", resumed.status);
}

#[test]
fn installed_be6_colbarb_mounted_helm_act5_combatant() {
    let guard = load("act5barb1", None);
    assert_eq!(guard.head(), Some("fhm"));
    assert!(guard.binding().is_none());
}

/// Follow a single default Throw selection across two Walk cycles. This checks
/// CPU staging and draw submission, not the brightness of the rendered pixels.
#[test]
fn installed_be6_throw_walk_continuous_mount() {
    let mut preview = load("colbarbthrow", None);
    assert_eq!(preview.head(), Some("lit"));
    let mut after = false;
    let mut before = None;
    let mut moved = false;
    for sample in 0..=120 {
        // Keep pose phase independent of effect age. Sample away from tick edges.
        let phase = (sample % 60) as f32 / 60.;
        let age = if sample == 0 { 0. } else { (sample as f64 + 0.5) / 60. };
        let frame = walk(&mut preview, phase, age, true);
        mounted(&frame, sample + 1);
        if sample == 45 {
            before = frame.emitter;
            let repeated = walk(&mut preview, phase, age, true);
            mounted(&repeated, sample + 1);
            assert_eq!(frame.emitter, repeated.emitter);
            assert_eq!(frame.live, repeated.live);
        }
        if sample > 45 {
            moved |= frame.emitter != before;
            after |= !frame.draws.is_empty();
            for draw in &frame.draws {
                assert_eq!(draw.frame, frame.tick.unwrap() as usize, "{}", frame.status);
            }
        }
    }
    assert!(moved, "the mounted emitter stopped following the Walk pose");
    assert!(after, "no later helm submission during the same Walk selection");
}

/// One uninterrupted 60 Hz Throw Walk. The pose wraps after 36 samples,
/// while the mounted particle clock continues across the clip boundary.
#[test]
fn installed_be6_throw_walk_f45_submission() {
    use std::time::Duration;

    let mut preview = load("colbarbthrow", None);
    assert_eq!(preview.head(), Some("lit"));
    let (owner, mesh, _, effect) = preview.binding().expect("default Throw helm");
    assert_eq!((owner, mesh), ("entity_root", "duskdeep_MeshShape"));
    assert!(effect.key.ends_with("vfx_colbarbthrow_head_objfx2.particles"));
    let effect = Arc::clone(effect);

    // The checker rounds each absolute timestamp to nanoseconds before
    // subtracting the first draw. The first sample is 1 mod 3 at 60 Hz.
    let stamp = |n: u32| Duration::from_secs_f64(f64::from(n) / 60.);
    let ticks = [
        1, 1, 2, 4, 4, 5, 7, 7, 8, 10, 10, 11, 13, 13, 14,
        16, 16, 17, 19, 19, 20, 22, 22, 23, 25, 25, 26, 28, 28, 29,
        31, 31, 32, 34, 34, 35, 37, 37, 38, 40, 40, 41, 43, 43, 44,
    ];
    let mut poses = Vec::new();
    for (index, tick) in ticks.into_iter().enumerate() {
        let elapsed = (stamp(index as u32 + 1) - stamp(1)).as_secs_f64();
        let duration = 0.6_f32;
        let pose = (elapsed % f64::from(duration)) as f32;
        let frame = walk(&mut preview, pose / duration, elapsed, true);
        mounted(&frame, tick);
        let world = frame.emitter.unwrap();
        assert!(world.iter().all(|v| v.is_finite()), "{}", frame.status);
        poses.push(world);
        if index < 2 {
            assert!(frame.draws.is_empty(), "{}", frame.status);
            continue;
        }
        assert_eq!(frame.draws.len(), 1, "{}", frame.status);
        let draw = &frame.draws[0];
        assert_eq!(draw.frame, tick as usize, "{}", frame.status);
        if index == 44 {
            assert_eq!(format!("{elapsed:.6} {pose:.6}"), "0.733333 0.133333");
            let packet = draw.data.as_ref().expect("missing tick 44 packet");
            assert!(!packet.side[OBJFX_SIDE].is_empty(), "{}", frame.status);
            let (vertices, indices) = &effect.geometry[draw.record];
            assert!(!vertices.is_empty() && !indices.is_empty(), "{}", frame.status);
            let instance = &preview.stream().instances[&draw.instance];
            assert_eq!(instance.world, world);
            assert_eq!(instance.key, effect.key);
        }
    }

    // Frames 9 and 45 share the wrapped head pose. Compare translations in
    // preview space, allowing for the rounded timestamps and f32 clip length.
    assert_ne!(poses[0][12..15], poses[8][12..15]);
    for axis in 12..15 {
        let (a, b) = (poses[8][axis], poses[44][axis]);
        assert!((a - b).abs() <= 32. * f32::EPSILON * a.abs().max(1.), "axis {axis}: {a} vs {b}");
    }
}
