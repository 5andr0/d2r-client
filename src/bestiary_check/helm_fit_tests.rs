use d2r_bestiary_view::bestiary_view::helm_fit::walk;
use std::path::Path;

fn compare(hd: &str, code: &str) {
    d2r_assets::gamefiles::require();
    let load = |enabled, fit| {
        walk(Path::new(env!("CARGO_MANIFEST_DIR")), hd, enabled, fit)
            .unwrap_or_else(|e| panic!("{hd} enabled={enabled} fit={fit}: {e}"))
    };
    let (equipped, mounted) = load(true, false);
    let (bare, without) = load(false, false);
    let (locked, control) = load(false, true);
    assert!(mounted.extras.contains(&("head".into(), code.into())));
    assert!(without.extras.iter().all(|(part, _)| part != "head"));
    assert_eq!(
        control, without,
        "{hd}: draw selection or visibility changed"
    );
    assert_eq!(locked, equipped, "{hd}: Walk bounds or lens changed");
    if hd == "act5barb1" {
        // The full helm hides layer 32 and shows 128 only when actually mounted.
        let base = without.layers.expect("Combatant host layers");
        assert_eq!(mounted.layers, Some((base & !32) | 128));
    } else {
        assert_ne!(bare.view, equipped.view, "{hd}: insensitive camera control");
    }
    assert_eq!(
        load(true, true),
        (equipped, mounted),
        "{hd}: equipped reference changed"
    );
}

#[test]
fn installed_frenzy_walk() {
    compare("colbarbfrenzy", "lit");
}

#[test]
fn installed_throw_walk() {
    compare("colbarbthrow", "lit");
}

#[test]
fn installed_combatant_layers() {
    compare("act5barb1", "fhm");
}

/// CPU preparation only. The Walk controls can return a lens without hair programs.
/// Test the installed mip shader separately, with no adapter or device request.
#[test]
#[ignore = "requires installed game files and the matching shader translator"]
fn installed_hair_mip_compute_limits() {
    use d2r_render::map_hair::{ActorHairPrograms, HairShaders, MIPS_SOURCE};

    let game = d2r_assets::gamefiles::require();
    let mut source = d2r_assets::source::ExtractedFolder::new(game.mirror()).unwrap();
    let shaders = HairShaders::read(&mut source).unwrap();
    let defaults = wgpu::Limits::default();
    let prepare = |invocations| {
        let target = wgpu::Limits {
            max_compute_invocations_per_workgroup: invocations,
            ..wgpu::Limits::default()
        };
        ActorHairPrograms::prepare(&shaders, &target)
    };

    // The existing CPU target and the last value below the boundary must both
    // refuse this compute program. A missing translator is a different failure.
    const GROUP: [u32; 3] = [8, 8, 8];
    let needed = GROUP.into_iter().product::<u32>();
    assert!(defaults.max_compute_invocations_per_workgroup < needed);
    for limit in [defaults.max_compute_invocations_per_workgroup, needed - 1] {
        let error = prepare(limit)
            .err()
            .expect("undersized compute target accepted");
        assert!(
            error
                .to_string()
                .contains("actual compute program exceeds supplied target limits"),
            "unexpected failure at {limit} invocations: {error}"
        );
    }

    let programs = prepare(needed).expect("hair mip preparation at the invocation boundary");
    let mips = &programs.mips;
    mips.validate_artifact().unwrap();
    assert_eq!(programs.receipt["mips"]["dxbc"], MIPS_SOURCE.5);
    assert_eq!(
        mips.target_capabilities()["compute"]["max_invocations_per_workgroup"],
        needed
    );
    let contract = &mips.manifest()["compute_contract"];
    assert_eq!(contract["workgroup_size"], serde_json::json!(GROUP));
    assert_eq!(contract["invocations"], needed);
    assert_eq!(contract["required_limits_checked"], true);
    assert_eq!(contract["actual_device_attested"], false);
    let shared = contract["workgroup_memory_bytes"].as_u64().unwrap();
    assert!(shared <= u64::from(defaults.max_compute_workgroup_storage_size));
    println!("hair mip CPU target {needed}, compute contract {contract}");
}
