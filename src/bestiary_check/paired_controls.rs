//! Run once per process. Receiver switches are latched and the checker owns teardown.
use super::*;
use d2r_bestiary_view::bestiary_view::monster_fx_seam as seam;

thread_local! {
    static ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn active() -> bool {
    ACTIVE.with(|v| v.get())
}

pub(super) fn align_pick(n: u64) -> u64 {
    n + (3 - (n + 1) % 3) % 3
}

pub(super) fn activity_time(pick: u64, now: u64) -> Duration {
    let sample = |n: u64| Duration::from_secs_f64(n as f64 / 60.);
    sample(now) - sample(pick + 1)
}

#[test]
fn aligned_capture_clock() {
    // All load-length residues must produce the phase-zero actor samples.
    let duration = 1.633333444595337_f64;
    for initial in [120_u64, 121, 122] {
        let pick = align_pick(initial);
        assert!((initial..=initial + 2).contains(&pick));
        assert_eq!((pick + 1) % 3, 0);
        let mut ticks = Vec::new();
        for index in 0..110 {
            let time = activity_time(pick, pick + 1 + index);
            assert_eq!(time, Duration::from_secs_f64(index as f64 / 60.));
            let pose = (time.as_secs_f64() % duration) as f32;
            ticks.push((f64::from(pose) * 60.).floor() as u64 + 1);
        }
        assert_eq!(&ticks[..4], &[1, 2, 2, 4]);
        assert_eq!(&ticks[97..102], &[98, 98, 1, 2, 3]);
        assert_eq!(ticks.iter().filter(|&&t| t > 1).count(), 108);
    }
}

#[test]
#[ignore = "installed originals, isolated Windows GPU capture and fresh output required"]
fn installed_pool_gush_and_spray() {
    let game = d2r_assets::gamefiles::require();
    for (path, expected) in [
        (seam::DURIEL_DEATH, "ead471e5a83ab536b4496e91ffd4e0d1e1839adc5693e61f997aafdcb3579e3f"),
        (seam::DURIEL_GUSH_PROGRAM, "7ddf3e075d3a608d9330144b9d0ad849609fbf644847bb0f86467f03ca65b828"),
        (seam::MAGGOT_ATTACK2, "48ff6169c313c6e53c1d754c8dbe46fe8e614a04ce958ba89ce8cb61e6af59d6"),
    ] {
        let bytes = game.read(path).unwrap();
        assert!(game.holds_bytes(path, &bytes));
        assert_eq!(d2r_assets::prepared::sha256_hex(&bytes), expected, "unverified control {path}");
    }
    for key in ["D2R_DECAL_TRACE", "D2R_BESTIARY_NATIVE_DRAG_TRACE"] {
        assert_eq!(std::env::var(key).as_deref(), Ok("1"));
    }
    assert!(std::env::var_os("D2R_MODEL_DECALS").is_none());
    let leg = std::env::var("D2R_DECALS").ok();
    assert!(matches!(leg.as_deref(), None | Some("0")));
    println!("FX_PAIR receiver_off={}", leg.is_some());
    let dir = PathBuf::from(std::env::var_os("D2R_FX_PAIR_OUT").expect("fresh D2R_FX_PAIR_OUT"));
    assert!(dir.is_absolute());
    std::fs::create_dir(&dir).unwrap();
    assert!(FIXED_FPS.get().is_none());
    ACTIVE.with(|v| v.set(true));
    let args = [
        "--check", dir.to_str().unwrap(), "--monsters", "duriel,maggotbaby1",
        "--stages", "act2,stone", "--fixed-fps", "60", "--no-gesture", "--no-sound",
        "--anim", "duriel=DT:110:1", "--anim", "duriel=NU:3:1",
        "--anim", "duriel=DT:4:1", "--anim", "duriel=NU:3:1",
        "--anim", "maggotbaby1=A2:30:1",
    ].map(String::from);
    run(&args).unwrap();
    ACTIVE.with(|v| v.set(false));
    for stage in ["act2", "stone"] {
        for (actor, code, count) in [
            ("duriel", "DT", 110), ("duriel", "NU", 3),
            ("duriel-repeat1", "DT", 4), ("duriel-repeat1", "NU", 3),
            ("maggotbaby1", "A2", 30),
        ] {
            for k in 1..=count {
                let name = format!("bestiary3d-{stage}-{actor}-{code}-{k:03}.png");
                assert!(dir.join(&name).is_file(), "missing {name}");
            }
        }
    }
}
