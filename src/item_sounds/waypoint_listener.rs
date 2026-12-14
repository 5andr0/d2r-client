//! A single continuously registered waypoint, isolated from other ambient voices.
use super::whirlwind_fixture::memory_audio;
use crate::portal_pick::PortalBinding;
use crate::stash_pick::WAYPOINT_FIRE_LOOP as FIRE;

impl super::ItemSounds {
    // Capture admitted IDs without exposing production voice ownership.
    pub(crate) fn waypoint_test_voices(&self) -> (u64, u64) {
        use crate::stash_pick::WAYPOINT_OPEN_SOUND;
        assert_eq!(self.started, [WAYPOINT_OPEN_SOUND, FIRE]);
        let id = |cue: &str| {
            let ids = &self.instances[cue];
            assert_eq!(ids.len(), 1);
            ids[0]
        };
        (id(WAYPOINT_OPEN_SOUND), id(FIRE))
    }
}

#[test]
#[ignore = "installed GameFiles, device-free 48 kHz waypoint mixer"]
fn waypoint_listener_retires_old_voice_stays_silent_and_returns_once() {
    let (mut sounds, mixer) = memory_audio();
    let mut binding = PortalBinding::default();
    let opened = [(256, [4800.0, 5120.0])];
    let near = [4797.0, 5123.0];
    let far = [4850.0, 5070.0];
    assert!(sounds.in_range(FIRE, opened[0].1, near));
    assert!(!sounds.in_range(FIRE, opened[0].1, far));
    let mut ids = Vec::new();
    let mut rms = Vec::new();
    // Three seconds per position at 30 Hz. Refresh the same opened GUID even while away.
    for (phase, listener) in [near, far, near].into_iter().enumerate() {
        let mut energy = 0.0_f64;
        for frame in 0..90 {
            binding.sync_waypoint_loops(&opened);
            binding.run_loops(&mut sounds, listener);
            let mut mix = mixer.lock().unwrap();
            if phase == 1 {
                assert!(!mix.joinable(ids[0]), "old voice still joinable at far frame {frame}");
            } else {
                if frame == 0 {
                    let voices = &sounds.instances[FIRE];
                    assert_eq!(voices.len(), 1);
                    ids.push(voices[0]);
                }
                let id = *ids.last().unwrap();
                assert!(mix.joinable(id));
                assert_eq!(mix.active(), 1);
                assert!(mix.matrix_of(id).flatten().is_some());
            }
            let pcm = mix.pull(1600).unwrap();
            assert_eq!(pcm.len(), 3200);
            if phase == 1 {
                // Use the existing systemic suite's 4800-frame drain allowance.
                if frame >= 2 {
                    assert_eq!(mix.active(), 0);
                    assert!(mix.matrix_of(ids[0]).is_none());
                }
                if frame >= 3 {
                    assert!(pcm.iter().all(|&x| x == 0.0), "residual signal at far frame {frame}");
                }
            } else {
                energy += pcm.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>();
            }
        }
        let expected = if phase == 2 { 2 } else { 1 };
        assert_eq!(sounds.resolved, vec![FIRE; expected], "unexpected start attempt");
        assert_eq!(sounds.started, vec![FIRE; expected], "unexpected admission");
        if phase != 1 {
            let level = (energy / (90.0 * 3200.0)).sqrt();
            assert!(level > 1e-4, "quiet near window {phase}: {level}");
            rms.push(level);
        }
    }
    assert_ne!(ids[0], ids[1]);
    assert!(mixer.lock().unwrap().matrix_of(ids[0]).is_none());
    eprintln!("waypoint listener voices {ids:?}, near RMS {rms:?}, silent far frames 139200");
}
