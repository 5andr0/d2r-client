//! Installed source comparison only. No instances, simulation, translation or GPU work.
//! Compare receipts from the same test binary. Success does not authorize an asset.
use super::{seam, sha256};
use d2r_assets::{gamefiles, shader_container::ShaderResource};
use d2r_particles::pvm::EffectProgram;

fn read(path: &str) -> Vec<u8> {
    let game = gamefiles::require();
    let bytes = game.read(path).unwrap();
    assert!(game.holds_bytes(path, &bytes), "catalogue mismatch {path}");
    println!("FX_ID file={path} size={} key={:?} sha={}", bytes.len(), game.content_key(path), sha256(&bytes));
    bytes
}

fn inspect(path: &str) {
    let bytes = read(path);
    let p = EffectProgram::bind(&bytes).unwrap();
    let m = p.model();
    println!("FX_ID version={:?} revision={} objects={} layers={} routes={:?} seed={:?} prewarm={:?}/{:?}",
        m.version, m.revision, m.objects.len(), p.layers.len(), p.routes, p.child_rsm, p.max_tick_delta, p.max_tick_count);
    println!("FX_ID unresolved={:?} stubs={:?} probe={:?}", p.unresolved_functions, p.reference_stubs, p.probe_host_functions);
    // Keep packed bytes separate from decoded strings so pool offsets can be investigated.
    for obj in &m.objects {
        println!("FX_ID object={} kind={} fields={}", obj.uid, obj.kind, obj.fields.len());
        for f in &obj.fields {
            println!("FX_ID field={} {} {} len={} raw={} text={}", obj.uid, f.name, f.kind,
                f.bytes.len(), sha256(&f.bytes), sha256(format!("{:?}", (&f.string, &f.strings)).as_bytes()));
        }
    }
    for (i, layer) in p.layers.iter().enumerate() {
        println!("FX_ID layer={i} uid={} bound={} renderers={:?}",
            layer.source_uid, sha256(format!("{layer:?}").as_bytes()), layer.renderers);
        for (n, scope) in layer.scopes().iter().enumerate() {
            println!("FX_ID layer={i} scope={n} instructions={} constants={} externals={} functions={}",
                sha256(format!("{:?}", scope.instructions).as_bytes()), sha256(&scope.constants),
                sha256(format!("{:?}", scope.externals).as_bytes()), sha256(format!("{:?}", scope.functions).as_bytes()));
        }
        let cache = m.objects.iter().find(|o| o.uid_is(&layer.source_uid)).unwrap();
        if path == seam::DURIEL_GUSH_PROGRAM && i == 2 {
            let input = layer.renderers[0].inputs.iter().find(|x| x.name == "General.DrawResolution").unwrap();
            let field = m.object(cache.links("Fields")[input.storage as usize]).unwrap();
            assert_eq!(field.uint("FieldType"), Some(25));
            assert_eq!(field.uint("FieldStorageSize"), Some(4));
            let slot = usize::try_from(field.int("FieldConstantSlot").unwrap()).unwrap();
            let offset = 4 + 32 * slot;
            let value = u32::from_le_bytes(cache.bytes("ConstantData")[offset..offset + 4].try_into().unwrap());
            println!("FX_ID draw_resolution slot={slot} value={value}");
            assert_eq!(value, 0);
        }
        for (j, uid) in cache.links("Renderers").into_iter().enumerate() {
            let r = m.object(uid).unwrap();
            println!("FX_ID layer={i} renderer={j} family={:?}", r.string("FeatureSetPath"));
            for id in r.links("Properties") {
                let prop = m.object(id).unwrap();
                let name = prop.string("PropertyName");
                let value = prop.string("PropertyValueStr");
                let numeric = prop.bytes("PropertyValueNumeric");
                let words: Vec<_> = numeric.chunks_exact(4).take(4)
                    .map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect();
                println!("FX_ID layer={i} renderer={j} prop={name:?} value={value:?} words={words:?}");
                if path == seam::DURIEL_GUSH_PROGRAM && (i, j) == (2, 0)
                    && matches!(name, "Liquid.LiquidBase" | "Liquid.LiquidMask" | "Liquid.NormalMap" | "Liquid.SpeckleMap")
                {
                    let texture = d2r_assets::texture::read_texture(&read(value)).unwrap();
                    println!("FX_ID texture={name} format={:?} mips={}", texture.source_format, texture.mips.len());
                }
            }
        }
    }
    if path == seam::DURIEL_GUSH_PROGRAM {
        assert_eq!(p.layers.iter().map(|l| l.renderers.len()).collect::<Vec<_>>(), [0, 0, 1]);
    }
    assert!(p.unresolved_functions.is_empty() && p.reference_stubs.is_empty() && p.probe_host_functions.is_empty(),
        "review nonstandard callbacks for {path}");
}

#[test]
#[ignore = "installed source comparison only"]
fn gush() {
    inspect(seam::DURIEL_GUSH_PROGRAM);
    for (path, expected) in [
        ("data/hd/shaders/vs_popcorn_liquid_v.bin", "ce8dac711ade558920f53473979ff135e2980e7c56a898f631a3008f82c6d472"),
        ("data/hd/shaders/ps_popcorn_liquid_billboard_p.bin", "cee8de6f7e4f3360440891e57351b32a3ae73507034e9cd2d5a7850489612942"),
    ] {
        let bytes = read(path);
        let resource = ShaderResource::parse(&bytes).unwrap();
        let options: Vec<_> = resource.symbols.iter().map(|s| (s.name.as_str(), "0")).collect();
        let key = resource.key(&options).unwrap();
        assert_eq!(key, 0);
        let actual = sha256(resource.dxbc(key).unwrap());
        println!("FX_ID stage={path} key={key} sha={actual}");
        assert_eq!(actual, expected);
    }
}

#[test]
#[ignore = "installed source comparison only"]
fn pool() {
    inspect(seam::DURIEL_DEATH);
}

#[test]
#[ignore = "installed source comparison only"]
fn attack2() {
    inspect(seam::MAGGOT_ATTACK2);
}

fn inspect_liquid_shader(path: &str, on: &[&str]) {
    let bytes = read(path);
    let resource = ShaderResource::parse(&bytes).unwrap();
    let options: Vec<_> = resource
        .symbols
        .iter()
        .map(|s| (s.name.as_str(), if on.contains(&s.name.as_str()) { "1" } else { "0" }))
        .collect();
    let key = resource.key(&options).unwrap();
    let code = resource.dxbc(key).unwrap();
    println!("FX_ID stage={path} on={on:?} key={key} bytes={} sha={}", code.len(), sha256(code));
}

#[test]
#[ignore = "installed source comparison only"]
fn vine() {
    inspect("data/hd/vfx/particles/missiles/expansion_pod_death_1/vfx_vine_beast_death.particles");
    for on in [&[][..], &["UV_DISTORTION", "ALPHA_REMAP"][..]] {
        inspect_liquid_shader("data/hd/shaders/vs_popcorn_liquid_v.bin", on);
        inspect_liquid_shader("data/hd/shaders/ps_popcorn_liquid_billboard_p.bin", on);
    }
}

#[test]
#[ignore = "installed source comparison only"]
fn baal_mouthfluids() {
    inspect("data/hd/vfx/particles/character/enemy/baalcrab/baal_mouthfluids.particles");
    inspect_liquid_shader("data/hd/shaders/vs_popcorn_liquid_v.bin", &["LIQUID_COLOR_MAP"]);
    inspect_liquid_shader("data/hd/shaders/ps_popcorn_liquid_billboard_p.bin", &["LIQUID_COLOR_MAP"]);
}
