//! Run the same ignored test in two fresh processes, with D2R_CRITTER_FLIGHT=1 then 0.
//! The process-wide switches and probe must be isolated. No renderer, network or audio device.
use super::{ItemPlayer, ItemSounds, Mixer, Reader};
use d2r_render::{map_external_units::ExternalUnits, world_host::ambient_critters as crit};
use std::sync::{Arc, Mutex};

#[test]
#[ignore = "installed Lut Gholein flight pair, run alone with an explicit flight setting"]
fn lut_flee_and_walk() {
    let (mode, clip, cue, marks) = match std::env::var("D2R_CRITTER_FLIGHT").as_deref() {
        Ok("1") => ("skill1", "run", "creature_beetle_flaps_hd2", 3),
        Ok("0") => ("walk", "walk", "creature_beetle_scurry_hd2", 2),
        _ => panic!("set the flight switch to 1 or 0 in a fresh process"),
    };
    assert!(crit::enabled() && crit::sounds_enabled());
    let game = d2r_assets::gamefiles::require();
    let timelines = game
        .read("data/hd/character/enemy/bug/animation/combined.timelines")
        .unwrap();
    let clips = crit::parse_clip_cues(&timelines);
    let cues = &clips[clip];
    assert!(cues.duration.is_finite() && cues.duration > 1e-4 && cues.sounds.len() == marks);
    assert_eq!(cues.sounds[0].0, 0.0);
    assert!(cues.sounds.iter().all(|(_, name)| name == cue));

    let mut pop = crit::AmbientCritters::open(
        std::path::Path::new("."),
        688935003,
        &[("Act 2 - Town".into(), [0, 0, 64, 64])],
    );
    let mut store = ExternalUnits::default();
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            crit::critter_probe(false);
            let _ = crit::take_sounds_rel();
        }
    }
    let _reset = Reset;
    assert!(crit::take_sounds_rel().is_empty());
    crit::critter_probe(true);
    // Inspect the seeded spawns without placing one or burning an AI tick.
    pop.frame([320.0, 320.0], 0.0, &|_, _| None, &|_, _| true, None, &mut store);
    let bug = crit::critter_probe_rows()
        .into_iter()
        .find(|b| b.monstats == "bug" && b.pos[0] > 8.0 && b.pos[0] < 636.0)
        .expect("installed Lut bug");
    assert_eq!(bug.mode, "neutral");
    let [x, z] = bug.pos;
    let focus = [x + 4.0, z];
    let read: Reader = Box::new(move |p| game.read(p).map_err(|e| e.0));
    let caps = ItemPlayer::voice_caps(&*read).unwrap();
    let mixer = Arc::new(Mutex::new(Mixer::new(48000, caps)));
    let mut player = ItemPlayer::load(read, Some(mixer.clone())).unwrap();
    player.gate.go_live();
    let mut s = ItemSounds::silent("offline critter pair");
    s.player = Some(player);
    s.mixer = Some(mixer.clone());
    let mut clock = 0.0f32;
    let mut peak = 0.0f32;
    let mut finished = false;
    let mut starts = 0;
    let mut first_start = None;
    println!(
        "LUT initial id={} pos={:?} focus={focus:?} mode=neutral clip={clip} duration={} markers={:?}",
        bug.id, bug.pos, cues.duration, cues.sounds
    );
    for tick in 1..=60 {
        // Only this straight escape lane has a resident floor.
        pop.frame(
            focus,
            1.0 / 25.0,
            &|_, pz| (pz == z).then_some(0.0),
            &|_, _| true,
            None,
            &mut store,
        );
        let mut placed = crit::critter_probe_rows().into_iter().filter(|r| r.placed);
        let row = placed.next().unwrap();
        assert!(placed.next().is_none() && row.id == bug.id && !row.staged);
        assert!(row.pos[0] < x && row.pos[1] == z);
        finished = row.mode == "neutral";
        if finished {
            assert_eq!(row.pos, [x - 8.0, z]);
        } else {
            assert_eq!(row.mode, mode);
        }
        // Walk stops before dispatch on arrival. Skill1 finishes its clip before returning to neutral.
        let end = clock + (1.0f32 / 25.0) * 1.2;
        let mut expected = 0;
        if !finished || mode == "skill1" {
            let mut cycle = 0;
            while (cycle as f32) * cues.duration < end {
                for (offset, _) in &cues.sounds {
                    let at = (cycle as f32) * cues.duration + *offset;
                    if (clock..end).contains(&at) {
                        expected += 1;
                    }
                }
                cycle += 1;
            }
        }
        let queued = crit::take_sounds_rel();
        assert_eq!(queued.len(), expected, "cue window at tick {tick}");
        let due = s.player.as_mut().unwrap().advance(1.0 / 25.0);
        s.report(due);
        for (name, pos, rel) in queued {
            assert_eq!(name, cue);
            assert_eq!(pos, row.pos);
            assert_eq!(rel, [pos[0] - focus[0], pos[1] - focus[1]]);
            // Exercise the same relative HD to subtile conversion as the connected drain.
            let here = [1000.0, 1000.0];
            s.play_at(&name, [here[0] + rel[0] * 0.5, here[1] + rel[1] * 0.5], here);
        }
        let admitted = std::mem::take(&mut s.started);
        for sound in &admitted {
            if sound == cue {
                starts += 1;
                first_start.get_or_insert(tick);
            } else {
                assert_eq!(sound, &format!("{cue}+delay"));
            }
        }
        if tick == 1 {
            assert_eq!(admitted.len(), 1, "first marker must start or schedule");
        }
        let mut m = mixer.lock().unwrap();
        for v in m.pull(1920).unwrap() {
            assert!(v.is_finite());
            peak = peak.max(v.abs());
        }
        println!(
            "LUT tick={tick} id={} pos={:?} mode={} requests={expected} admitted={admitted:?} peak={peak}",
            row.id, row.pos, row.mode
        );
        clock = end;
        if finished {
            break;
        }
    }
    assert!(finished && s.resolved.len() > marks, "missing return or loop");
    assert!(starts > 0 && starts <= s.resolved.len() && peak > 0.0);
    let m = mixer.lock().unwrap();
    assert_eq!((m.stats.underrun_frames, m.stats.rejected, m.stats.stolen), (0, 0, 0));
    println!(
        "LUT end cue={cue} requests={} starts={starts} first_start={first_start:?} peak={peak}",
        s.resolved.len()
    );
}

/// Suspend two markers outside the active radius, then interrupt flight within it. Each
/// one-shot must finish naturally without another voice masking its output.
#[test]
#[ignore = "installed Lut flight interruption, isolated critter probe and offline mixer"]
fn lut_flight_interruption_retires_each_flap_before_resume() {
    lut_interruption(true);
}

#[test]
#[ignore = "installed Lut walk interruption, isolated critter probe and offline mixer"]
fn lut_walk_blocked_at_wrap_retires_each_scurry() {
    lut_interruption(false);
}

fn lut_interruption(flight: bool) {
    let (setting, mode, clip, cue, marks) = if flight {
        ("1", "skill1", "run", "creature_beetle_flaps_hd2", 3)
    } else {
        ("0", "walk", "walk", "creature_beetle_scurry_hd2", 2)
    };
    const DT: f32 = 1.0 / 25.0;
    const FRAMES: usize = 1920;
    assert_eq!(std::env::var("D2R_CRITTER_FLIGHT").as_deref(), Ok(setting));
    assert!(crit::enabled() && crit::sounds_enabled());
    let game = d2r_assets::gamefiles::require();
    let clips = crit::parse_clip_cues(&game.read("data/hd/character/enemy/bug/animation/combined.timelines").unwrap());
    let timeline = &clips[clip];
    assert_eq!(timeline.sounds.len(), marks);
    assert_eq!(timeline.sounds[0].0, 0.0);
    assert!(timeline.sounds.iter().all(|(t, key)| (0.0..timeline.duration).contains(t) && key == cue));

    let mut pop = crit::AmbientCritters::open(
        std::path::Path::new("."),
        688935003,
        &[("Act 2 - Town".into(), [0, 0, 64, 64])],
    );
    let mut store = ExternalUnits::default();
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            crit::critter_probe(false);
            let _ = crit::take_sounds_rel();
        }
    }
    let _reset = Reset;
    assert!(crit::take_sounds_rel().is_empty());
    crit::critter_probe(true);
    pop.frame([320., 320.], 0., &|_, _| None, &|_, _| true, None, &mut store);
    let bug = crit::critter_probe_rows().into_iter()
        .find(|b| b.monstats == "bug" && b.pos[0] > 8. && b.pos[0] < 636.)
        .expect("seeded Lut bug");
    assert_eq!(bug.mode, "neutral");
    let [x, z] = bug.pos;
    let near = [x + 4., z];
    let away = [x + 256., z];
    let floor = |px: f32, pz: f32| (pz == z && (x - 8.0..=x).contains(&px)).then_some(0.0f32);
    let read: Reader = Box::new(move |p| game.read(p).map_err(|e| e.0));
    let mixer = Arc::new(Mutex::new(Mixer::new(48000, ItemPlayer::voice_caps(&*read).unwrap())));
    let mut player = ItemPlayer::load(read, Some(mixer.clone())).unwrap();
    player.gate.go_live();
    let mut s = ItemSounds::silent("offline interrupted Lut flee");
    s.player = Some(player);
    s.mixer = Some(mixer.clone());
    let mut voices = std::collections::BTreeSet::new();
    let mut clock = 0.0;
    let mut previous = bug.pos;
    for tick in 1usize..=25 {
        // Only active ticks advance the installed timeline at the flee rate.
        let end = clock + DT * 1.2;
        if end >= timeline.duration {
            break;
        }
        pop.frame(near, DT, &floor, &|_, _| true, None, &mut store);
        let row = crit::critter_probe_rows().into_iter().find(|r| r.id == bug.id).unwrap();
        assert!(row.placed && row.mode == mode && row.pos[0] < previous[0]);
        previous = row.pos;
        let mut queued = crit::take_sounds_rel();
        let expected = timeline.sounds.iter().filter(|(t, _)| (clock..end).contains(t)).count();
        clock = end;
        assert_eq!(queued.len(), expected, "active tick {tick}");
        assert!(s.player.as_mut().unwrap().advance(1.0 / 25.0).is_empty());
        if expected == 0 {
            assert!(mixer.lock().unwrap().pull(FRAMES).unwrap().iter().all(|&v| v == 0.0));
            continue;
        }
        assert_eq!(expected, 1);
        let (key, pos, rel) = queued.pop().unwrap();
        assert_eq!(key, cue);
        assert_eq!(pos, row.pos);
        assert_eq!(rel, [pos[0] - near[0], pos[1] - near[1]]);
        let here = [1000., 1000.];
        s.play_at(&key, [here[0] + rel[0] * 0.5, here[1] + rel[1] * 0.5], here);
        assert_eq!(std::mem::take(&mut s.started), [cue]);
        let ids = &s.instances[cue];
        assert_eq!(ids.len(), 1);
        let voice = ids[0];
        assert!(voices.insert(voice));
        {
            let m = mixer.lock().unwrap();
            assert_eq!(m.active(), 1);
            assert!(m.playing(voice) && !m.pending(voice));
            assert!(m.matrix_of(voice).flatten().is_some());
        }

        // Suspend at earlier markers. For the last marker, flight ends at the AI
        // distance cutoff, while a blocked walk resets before the loop cue.
        let interrupt = voices.len() == timeline.sounds.len();
        let focus = if interrupt { [x + 80., z] } else { away };
        let mut walk_to_wrap = !flight && interrupt;
        // Block zero belongs to the triggering tick. Never stop the voice here.
        let mut onset = None;
        let mut retired = None;
        let mut quiet = 0;
        for block in 0..100usize {
            if block > 0 {
                let moving = if walk_to_wrap {
                    let end = clock + DT * 1.2;
                    if end > timeline.duration {
                        // The current tile stays resident. Only the next step loses floor.
                        let edge = |px, pz| floor(px, pz).filter(|_| px >= previous[0]);
                        pop.frame(near, DT, &edge, &|_, _| true, None, &mut store);
                        println!("Lut walk blocked at active_tick={} before loop marker", tick + block);
                        walk_to_wrap = false;
                    } else {
                        pop.frame(near, DT, &floor, &|_, _| true, None, &mut store);
                    }
                    clock = end;
                    walk_to_wrap
                } else {
                    pop.frame(focus, DT, &floor, &|_, _| true, None, &mut store);
                    false
                };
                let current = crit::critter_probe_rows().into_iter().find(|r| r.id == bug.id).unwrap();
                if moving {
                    assert!(current.pos[0] < previous[0]);
                    previous = current.pos;
                } else {
                    assert_eq!(current.pos, previous);
                }
                assert_eq!(current.mode, if interrupt && !moving { "neutral" } else { mode });
                assert!(crit::take_sounds_rel().is_empty(), "unexpected cue during isolated playback");
                assert!(s.player.as_mut().unwrap().advance(1.0 / 25.0).is_empty());
            }
            let mut m = mixer.lock().unwrap();
            let pcm = m.pull(FRAMES).unwrap();
            assert_eq!(pcm.len(), 2 * FRAMES);
            assert!(pcm.iter().all(|v| v.is_finite()));
            if retired.is_some() {
                assert!(pcm.iter().all(|&v| v == 0.0), "tail after retirement of {voice}");
                assert!(!m.playing(voice) && m.active() == 0);
                quiet += 1;
            } else {
                if let Some(i) = pcm.iter().position(|&v| v != 0.0) {
                    onset.get_or_insert(block * FRAMES + i / 2);
                }
                if !m.playing(voice) {
                    assert!(!m.joinable(voice) && m.active() == 0);
                    retired = Some(block + 1);
                }
            }
            if quiet >= 2 && block as f32 * DT >= timeline.duration {
                break;
            }
        }
        let first = onset.expect("isolated cue produced no PCM");
        let drained = retired.expect("cue did not retire within four seconds");
        assert!(!walk_to_wrap && quiet >= 2);
        println!("Lut active_tick={tick} interrupt={interrupt} voice={voice} first_pcm_frame={first} retired_by_block={drained} silent_blocks={quiet}");
        if interrupt {
            break;
        }
    }
    assert_eq!(voices.len(), timeline.sounds.len());
    assert_eq!(s.resolved.len(), voices.len());
    let m = mixer.lock().unwrap();
    assert_eq!((m.stats.underrun_frames, m.stats.rejected, m.stats.stolen), (0, 0, 0));
}
