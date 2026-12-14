use super::*;

#[test]
#[ignore = "installed D2R_GAME_FILES, device-free host mixer"]
fn lut_resident_torch_tracks_listener_and_releases_voice() {
    let _serial = monster_tests::serial();
    d2r_assets::gamefiles::require();
    let mixer = Arc::new(Mutex::new(d2r_audio::mix::Mixer::new(48000, [4, 40])));
    let mut a = Audio::open(Kind::Host(mixer.clone())).unwrap();
    a.pause_gameplay(true);
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { host_emitters_reset(); }
    }
    let _reset = Reset;
    host_emitters_reset();
    let unit = d2r_map::placement::PresetUnit {
        piece: 7, unit_type: 2, id: 0, ds1_subtile: [0; 2], subtile: [0; 2],
        hd: [2000, 2000], objects_record: Some(285), name: None, class: Some("Brazier2".into()),
    };
    *OBJECT_LOOPS.lock().unwrap() = Some(Arc::new(object_loops(&[unit])));
    OBJECT_RESIDENT.lock().unwrap().insert(7);
    let at = [2000., 0., 2000.];
    let dt = 1. / 60.;
    let start = std::time::Instant::now();
    let voice = loop {
        a.host_area_tick(at, dt, Some(40));
        if let Some(v) = a.oloops.get("oloop0").and_then(|s| s.voice)
            && !mixer.lock().unwrap().pending(v)
        {
            break v;
        }
        assert!(start.elapsed().as_secs() < 30, "no decoded Lut fire voice");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    assert_eq!(a.oloops["oloop0"].sound, Some("object_fire_loop_torch"));
    let row = a.bank.row_named("object_fire_loop_torch_hd").unwrap();
    assert!(row.looped && !row.is_2d);
    let min = a.falloffs.as_ref().unwrap().min_for(row.falloff).unwrap();
    // Along (+x, -z) one HD unit on each axis projects to 16 audio-plane pixels.
    let mut last = f32::INFINITY;
    for multiple in [1.1, 1.5, 2.0, 3.0] {
        let d = min * multiple / 16.;
        a.host_area_tick([at[0] + d, 0., at[2] - d], dt, Some(40));
        assert_eq!(a.oloops["oloop0"].voice, Some(voice));
        let mut m = mixer.lock().unwrap();
        m.pull(800).unwrap();
        let matrix = m.matrix_of(voice).flatten().expect("positioned torch");
        let power = matrix.iter().map(|x| x * x).sum::<f32>();
        assert!(power > 0. && power < last, "{multiple}: {matrix:?} after {last}");
        last = power;
    }
    OBJECT_RESIDENT.lock().unwrap().clear();
    a.host_area_tick(at, dt, Some(40));
    assert!(!a.oloops.contains_key("oloop0"));
    assert!(!mixer.lock().unwrap().joinable(voice));
    a.host_area_tick(at, dt, None);
}
