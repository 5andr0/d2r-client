//! Exercise the real cast dispatch, delay queue, instance admission and mixer together.
use super::ItemSounds;
use crate::cast_sounds::{HeroAnimContext, play_other_cast_filtered, play_ranged_attack};
use crate::live_items::LiveItems;
use d2r_audio::items::{CueAt, play::{ItemPlayer, Played, Reader}};
use d2r_audio::mix::Mixer;
use std::sync::{Arc, Mutex};

#[test]
#[ignore = "installed D2R_GAME_FILES, device-free cast playback"]
fn jab_dispatch_reaches_the_mixer_at_each_thrust_and_reports_peer_cadence() {
    let files = d2r_assets::gamefiles::require();
    let read: Reader = Box::new(move |path| files.read(path).map_err(|e| e.0));
    let mixer = Arc::new(Mutex::new(Mixer::new(48000, ItemPlayer::voice_caps(&*read).unwrap())));
    let player = ItemPlayer::load(read, Some(mixer.clone())).unwrap();
    let mut host = ItemSounds {
        player: Some(player), mixer: Some(mixer.clone()), ..ItemSounds::silent("Jab dispatch")
    };
    let items = LiveItems::new(None);
    let sound = "weapon_1ht_1";
    for (weapon_class, expected) in [(*b"1HT", [2, 11, 19]), (*b"2HT", [2, 12, 22])] {
        let ctx = HeroAnimContext { weapon_class, ..Default::default() };
        play_ranged_attack(&mut host, &items, Some(0), 10, None, Some(ctx));
        assert_eq!(host.player.as_ref().unwrap().queued(), 3);
        assert_eq!(mixer.lock().unwrap().active(), 0, "unexpected fallback at send");
        let mut ticks = Vec::new();
        let mut peaks = Vec::<f32>::new();
        for tick in 0..60 {
            if tick > 0 {
                let due = host.player.as_mut().unwrap().advance(0.04);
                for event in &due {
                    assert!(matches!(event, Played::Started { at: CueAt::Hero, sound: name, .. } if name == sound),
                        "tick {tick}: {event:?}");
                    ticks.push(tick);
                    peaks.push(0.);
                }
                host.report(due);
            }
            let block = mixer.lock().unwrap().pull(1920).unwrap();
            let peak = block.iter().map(|x| x.abs()).fold(0.0_f32, f32::max);
            if let Some(window) = peaks.last_mut() {
                *window = (*window).max(peak);
            } else {
                assert_eq!(peak, 0., "audio before the first thrust");
            }
        }
        assert_eq!(ticks, expected, "{weapon_class:?}");
        assert_eq!(host.started.iter().filter(|s| s.as_str() == sound).count(), 3, "instance admission");
        assert!(peaks.iter().all(|p| *p > 1e-5), "{peaks:?}");
        assert_eq!(host.player.as_ref().unwrap().queued(), 0);
        assert_eq!(mixer.lock().unwrap().active(), 0);
        eprintln!("Jab {weapon_class:?} local voice ticks {ticks:?}, interval peaks {peaks:?}");
        host.started.clear();
    }

    // The local helper above schedules only the sequence. A peer receipt
    // also dispatches the matching class start cue, before the one swing.
    let exertion = "amazon_jab_1";
    let rows = crate::cast_sounds::CastSounds::installed().expect("installed cast sound rows");
    let jab = rows.row(10).expect("Jab");
    assert_eq!(jab.charclass, Some(0));
    assert_eq!(jab.stsoundclass.as_deref(), Some(exertion));
    assert_eq!(jab.dosound_a.as_deref(), Some(sound));
    assert_eq!(
        crate::cast_sounds::other_cast_sounds_from_rows(rows, &items, Some(1), 77, 10),
        [sound],
        "a non-Amazon must not request the class start cue",
    );

    host.resolved.clear();
    play_other_cast_filtered(&mut host, &items, Some(0), 77, 10,
        Some([102., 98.]), Some([100., 100.]), |_| true);
    // Compare requested rows, not randomized group members.
    let receipt = [exertion, sound];
    assert_eq!(host.resolved, receipt, "peer dispatch");
    assert_eq!(host.started, receipt, "peer admission at receipt");
    let id = host.instances[sound][0];
    {
        let mut mix = mixer.lock().unwrap();
        assert!(mix.matrix_of(id).flatten().is_some(), "peer swing must be positioned");
        // Remove only the already verified class start before the first pull.
        // Its samples must not satisfy the swing's nonzero PCM assertion.
        assert!(mix.cancel(host.instances[exertion][0]));
        assert!(mix.playing(id));
    }
    let mut peak = 0.0_f32;
    for _ in 0..60 {
        let block = mixer.lock().unwrap().pull(1920).unwrap();
        peak = block.iter().fold(peak, |p, x| p.max(x.abs()));
        let due = host.player.as_mut().unwrap().advance(0.04);
        host.report(due);
    }
    eprintln!("Jab peer voices {:?}, peak {peak}", host.started);
    assert!(peak > 1e-5);
    assert_eq!(host.started, receipt, "revisit this diagnostic when peer scheduling changes");
    assert_eq!(host.player.as_ref().unwrap().queued(), 0);
}
