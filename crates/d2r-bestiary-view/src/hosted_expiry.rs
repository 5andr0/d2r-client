#[test]
#[ignore = "requires installed 95032 audio and a serial, isolated host mixer"]
fn hosted_expiry_between_regular_ticks_clears_and_rearms_entry() {
    let _serial = super::super::monster_tests::serial();
    struct Restore((bool, Option<Shared>), bool, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            *HOST.lock().unwrap() = self.0.clone();
            music::set_terror_zone(self.1);
            music::set_music_enabled(self.2);
        }
    }
    let _restore = Restore(HOST.lock().unwrap().clone(), music::terror_zone(), music::music_enabled());
    let _ = d2r_assets::gamefiles::init_from_env();
    let mixer: Shared = Arc::new(Mutex::new(Mixer::new(48_000, [4, 40])));
    host(Some(mixer.clone()));
    music::set_music_enabled(true);
    music::set_terror_zone(false);
    let mut a = Audio::open(Kind::Host(mixer.clone())).unwrap();
    assert!(a.music.rules && a.music.script.is_empty() && a.music.stingers.is_empty());
    assert!(!a.async_load, "set D2R_AUDIO_ASYNC_LOAD=0 for deterministic cue submission");
    let at = [1000.0, 0.0, 1000.0];
    let dt = 1.0 / 60.0;
    let base = t::area_ambience(&a.levels, &a.envs, 2, a.phase).unwrap().env;
    assert_ne!(base, music::TERROR_ENV);

    // The client scopes the confirmed flag to host_area_tick. The ordinary
    // viewer tick sees the restored flag and must leave the hosted visit alone.
    // The third sample represents expired membership with the same level open.
    for (active, entries) in [(true, 1), (true, 1), (false, 1), (false, 1), (true, 2)] {
        music::set_terror_zone(active);
        a.host_area_tick(at, dt, Some(2));
        music::set_terror_zone(false);
        let check = |audio: &Audio| {
            assert_eq!(audio.music.terror.overlay(), active.then_some(music::TERROR_ENV));
            assert_eq!(audio.area.as_ref().unwrap().plan.env, if active { music::TERROR_ENV } else { base });
            assert_eq!(audio.music.level(), Some(2));
            assert_eq!(audio.recent.iter().filter(|(key, _)| key == music::TERROR_ENTER_SOUND).count(), entries);
        };
        check(&a);
        a.tick(at, dt);
        check(&a);
        let mut m = mixer.lock().unwrap();
        let pcm = m.pull(800).unwrap();
        assert!(!pcm.is_empty() && pcm.iter().all(|v| v.is_finite()));
    }
}

#[test]
#[ignore = "installed 95032 CASC, isolated synchronous host mixer, no audio device"]
fn hosted_terror_entry_is_audible_with_music_muted() {
    use super::super::monster_tests::{OUTCOMES, serial};

    let _serial = serial();
    let files = d2r_assets::gamefiles::require();
    assert!(!d2r_assets::gamefiles::offline());
    let marker = files.read("data/global/dataversionbuild.txt").unwrap();
    assert_eq!(marker.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&marker).trim_ascii(), b"95032");

    struct Restore((bool, Option<Shared>), bool, bool, u8);
    impl Drop for Restore {
        fn drop(&mut self) {
            *HOST.lock().unwrap() = self.0.clone();
            music::set_terror_zone(self.1);
            music::set_music_enabled(self.2);
            music::set_music_volume(self.3);
        }
    }
    let _restore = Restore(
        HOST.lock().unwrap().clone(), music::terror_zone(), music::music_enabled(), music::music_volume(),
    );
    let mixer: Shared = Arc::new(Mutex::new(Mixer::new(48_000, [4, 40])));
    host(Some(mixer.clone()));
    music::set_terror_zone(false);
    music::set_music_enabled(false);
    music::set_music_volume(0);
    mixer.lock().unwrap().set_class_gains(1.0, 0.0);
    let mut a = Audio::open(Kind::Host(mixer.clone())).unwrap();
    assert!(!a.async_load, "requires D2R_AUDIO_ASYNC_LOAD=0");
    assert!(a.music.script.is_empty() && a.music.stingers.is_empty());
    let at = [1000.0, 0.0, 1000.0];
    let dt = 1.0 / 60.0;
    let mut previous = None;

    // One ordinary room, entry, unchanged membership, exit, then a fresh entry.
    // No additional game tick is allowed between the edge and voice admission.
    for (active, entry) in [(false, false), (true, true), (true, false), (false, false), (true, true)] {
        OUTCOMES.lock().unwrap().clear();
        music::set_terror_zone(active);
        a.host_area_tick(at, dt, Some(2));
        music::set_terror_zone(false);
        assert!(!a.music.on && a.music.voice().is_none());
        assert_eq!(a.music.terror.overlay(), active.then_some(music::TERROR_ENV));
        let outcomes = std::mem::take(&mut *OUTCOMES.lock().unwrap());
        let cues: Vec<_> = outcomes.iter()
            .filter(|(_, key, _)| key == music::TERROR_ENTER_SOUND)
            .map(|(_, _, voice)| voice.expect("entry voice refused"))
            .collect();
        assert_eq!(cues.len(), usize::from(entry), "{outcomes:?}");

        // Remove the installed bed before rendering any samples. No unrelated
        // source, including a fading bed, may contribute to the measurement.
        let (_, bed) = a.area.as_ref().unwrap().bed.as_ref().expect("installed ambience");
        let mut m = mixer.lock().unwrap();
        assert!(m.cancel(*bed));
        assert_eq!(m.active(), cues.len(), "unexpected mixer source: {outcomes:?}");
        if !entry {
            if previous.is_none() {
                assert!(m.pull(800).unwrap().iter().all(|&s| s == 0.0));
            }
            continue;
        }
        let voice = cues[0];
        assert_ne!(previous.replace(voice), Some(voice));
        assert!(m.playing(voice) && !m.pending(voice));
        assert_eq!(m.looped(voice), Some(false));
        let mut peak = 0.0_f32;
        let mut energy = 0.0_f64;
        let mut onset = None;
        let mut frames = 0;
        for _ in 0..600 {
            let pcm = m.pull(800).unwrap();
            assert_eq!(pcm.len(), 1600);
            for (i, &s) in pcm.iter().enumerate() {
                assert!(s.is_finite());
                if s.abs() > 1e-6 {
                    onset.get_or_insert(frames + i / 2);
                }
                peak = peak.max(s.abs());
                energy += f64::from(s).powi(2);
            }
            frames += 800;
            if !m.playing(voice) {
                break;
            }
        }
        assert_eq!(m.active(), 0, "entry did not finish in ten seconds");
        assert_eq!((m.stats.underrun_frames, m.stats.rejected, m.stats.stolen), (0, 0, 0));
        let rms = (energy / (2 * frames) as f64).sqrt();
        let onset = onset.expect("silent entry");
        eprintln!("isolated desecrated_enter voice={voice} rate=48000 onset_frame={onset} frames={frames} peak={peak} rms={rms}");
        assert!(peak > 1e-6 && rms > 0.0);
    }
}
