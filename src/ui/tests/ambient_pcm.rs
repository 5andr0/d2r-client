// Child of ui::tests. The host owns process-wide audio state, so run in a fresh test process.
use super::{audio, store, store_with};
use d2r_audio::{mix::Mixer, music, tables::Phase};
use d2r_bestiary_view::audio as host;
use std::sync::{Arc, Mutex, RwLock};

#[test]
#[ignore = "installed 95032 HD gameplay ambience, isolated host mixer and synchronous loading"]
fn gameplay_ambient_slider_scales_live_hd_bed_pcm() {
    d2r_assets::gamefiles::require();
    assert_eq!(crate::native_profile::installed_profile().unwrap().build, 95032);
    assert_eq!(std::env::var("D2R_AUDIO_ASYNC_LOAD").as_deref(), Ok("0"));
    assert!(host::enabled());
    music::set_music_enabled(false);
    music::set_terror_zone(false);

    let pass = |schedule: [i64; 4]| {
        let mixer = Arc::new(Mutex::new(Mixer::new(48_000, [4, 40])));
        host::host(Some(mixer.clone()));
        audio::adopt_mixer(&mixer);
        let mut settings = store_with(
            r#"{"format":"d2rvs-options","version":2,"options":{"audio.advanced_preset":"2","audio.advanced_ambient_1":17}}"#,
        );
        settings.set(store::viewer::ids::AUDIO, true.into());
        // Compare linear gains without dynamic compression.
        settings.set(store::viewer::ids::AUDIO_COMPRESSOR, false.into());
        let slider = store::audio::slider_id(&settings, "AdvancedAmbient").unwrap();
        assert_eq!(slider, "audio.advanced_ambient_2");
        let shared: store::Shared = Arc::new(RwLock::new(settings));
        let at = [1000.0, 0.0, 1000.0];
        let dt = 1.0 / 60.0;
        host::host_set_phase(Phase::Day);
        {
            // Isolate the installed town bed from randomly scheduled wild events.
            let mut m = mixer.lock().unwrap();
            m.set_channel_multiplier("sfx/ambient/event-2d_hd", 0.0);
            m.set_channel_multiplier("sfx/ambient/event-3d_hd", 0.0);
        }
        let blocks = schedule.map(|pct| {
            shared.write().unwrap().set(slider, pct.into());
            audio::apply(100, 0, &shared);
            let mut pcm = Vec::new();
            for frame in 0..60 {
                host::host_area_tick(at, dt, Some(1));
                let mut m = mixer.lock().unwrap();
                assert!(!m.mute && m.bypass_compressors);
                assert_eq!(m.channel_multiplier("sfx/ambient"), pct as f32 / 100.0);
                assert_eq!(m.channel_multiplier("sfx"), 1.0);
                let samples = m.pull(800).unwrap();
                assert!(samples.iter().all(|v| v.is_finite()));
                // The live multiplier ramps across the first block after each edit.
                if frame > 0 {
                    pcm.extend(samples);
                }
            }
            let m = mixer.lock().unwrap();
            assert!(m.bus_states().iter().any(|(id, _)| id == "sfx/ambient/scene-2d_hd"));
            assert_eq!(m.stats.underrun_frames, 0);
            assert_eq!(pcm.len(), 59 * 800 * 2);
            pcm
        });
        host::host_area_tick(at, dt, None);
        blocks
    };

    // Rebinding starts the same installed bed from sample zero on a new mixer.
    // Each pass keeps that mixer and the same open area across all four edits.
    let reference = pass([100; 4]);
    let levels = [100, 50, 0, 100];
    let actual = pass(levels);
    for (i, pct) in levels.into_iter().enumerate() {
        let dry = &reference[i];
        let wet = &actual[i];
        let energy: f64 = dry.iter().map(|&s| f64::from(s).powi(2)).sum();
        let rms = (energy / dry.len() as f64).sqrt();
        assert!(rms > 1e-6, "silent reference window {i}, rms={rms}");
        let gain = pct as f64 / 100.0;
        let error: f64 = wet.iter().zip(dry).map(|(&w, &d)| {
            (f64::from(w) - gain * f64::from(d)).powi(2)
        }).sum();
        let relative = (error / energy).sqrt();
        eprintln!("gameplay ambient window={i} pct={pct} reference_rms={rms:.8} relative_error={relative:.8}");
        assert!(relative < 1e-5, "window {i} at {pct}% differs from matched PCM by {relative}");
    }
}
