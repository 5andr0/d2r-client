use super::ItemSounds;
use crate::portal_pick::PortalBinding;
use d2r_audio::items::play::{ItemPlayer, Reader};
use d2r_audio::mix::Mixer;
use d2r_audio::tables::{Falloffs, SOUNDSETTINGS_HD};
use std::sync::{Arc, Mutex};

#[test]
#[ignore = "installed D2R_GAME_FILES, device-free item mixer"]
fn town_portal_hum_moves_on_one_voice_then_reenters() {
    let files = d2r_assets::gamefiles::require();
    let read: Reader = Box::new(move |path| files.read(path).map_err(|e| e.0));
    let settings = serde_json::from_slice(&read(SOUNDSETTINGS_HD).unwrap()).unwrap();
    let falloffs = Falloffs::from_settings(&settings).unwrap();
    let caps = ItemPlayer::voice_caps(&*read).unwrap();
    let mixer = Arc::new(Mutex::new(Mixer::new(48000, caps)));
    let player = ItemPlayer::load(read, Some(mixer.clone())).unwrap();
    let name = "player_townportal_loop_hd";
    let row = player.bank.row_named(name).unwrap();
    assert!(row.looped && !row.is_2d);
    let min = falloffs.min_for(row.falloff).unwrap();
    let mut sounds = ItemSounds {
        player: Some(player), mixer: Some(mixer.clone()), ..ItemSounds::silent("portal regression")
    };
    let mut binding = PortalBinding::from_active();
    // Legacy object assignment for Town Portal record 59, Opened, at (1000, 1000).
    let mut packet = vec![0x51, 2];
    packet.extend_from_slice(&7u32.to_le_bytes());
    for x in [59u16, 1000, 1000] { packet.extend_from_slice(&x.to_le_bytes()); }
    packet.extend_from_slice(&[2, 0]);
    let event = d2_gs::d2gs::WorldEvent::Object(d2_gs::world_objects::ObjectAssign::parse(&packet).unwrap());
    binding.on_event(&event, Some(2));
    assert_eq!(binding.loop_sound(7), Some(name));
    let listener = |multiple: f32| {
        let d = multiple * min / 32.;
        [1000. + d, 1000. - d]
    };
    binding.run_loops(&mut sounds, listener(4.));
    assert!(sounds.started.is_empty());
    binding.run_loops(&mut sounds, listener(0.));
    assert_eq!(sounds.started, [name]);
    let first = sounds.instances[name][0];
    let pcm = mixer.lock().unwrap().pull(96000).unwrap();
    assert!(pcm.iter().any(|s| s.abs() > 1e-5));
    let mut last = f32::INFINITY;
    for multiple in [1.1, 1.5, 2.0, 3.0] {
        binding.run_loops(&mut sounds, listener(multiple));
        assert_eq!(sounds.started, [name]);
        let mut m = mixer.lock().unwrap();
        m.pull(800).unwrap();
        let matrix = m.matrix_of(first).flatten().expect("positioned portal voice");
        let power = matrix.iter().map(|x| x * x).sum::<f32>();
        assert!(power > 0. && power < last, "{multiple}: {matrix:?} after {last}");
        last = power;
    }
    binding.run_loops(&mut sounds, listener(4.));
    assert!(!mixer.lock().unwrap().joinable(first));
    mixer.lock().unwrap().pull(96000).unwrap();
    assert_eq!(mixer.lock().unwrap().active(), 0);
    binding.run_loops(&mut sounds, listener(0.));
    assert_eq!(sounds.started, [name, name]);
    assert_ne!(sounds.instances[name][0], first);
    assert_eq!(mixer.lock().unwrap().active(), 1);
}

#[test]
#[ignore = "installed D2R_GAME_FILES, device-free item mixer"]
fn two_nearby_town_portals_share_one_compound_voice() {
    let files = d2r_assets::gamefiles::require();
    let read: Reader = Box::new(move |path| files.read(path).map_err(|e| e.0));
    let caps = ItemPlayer::voice_caps(&*read).unwrap();
    let mixer = Arc::new(Mutex::new(Mixer::new(48000, caps)));
    let player = ItemPlayer::load(read, Some(mixer.clone())).unwrap();
    let name = "player_townportal_loop_hd";
    let mut sounds = ItemSounds {
        player: Some(player), mixer: Some(mixer.clone()), ..ItemSounds::silent("portal compound")
    };
    let mut binding = PortalBinding::from_active();
    for (guid, x, y) in [(7u32, 1000u16, 1000u16), (8u32, 1006u16, 1000u16)] {
        let mut packet = vec![0x51, 2];
        packet.extend_from_slice(&guid.to_le_bytes());
        for v in [59u16, x, y] { packet.extend_from_slice(&v.to_le_bytes()); }
        packet.extend_from_slice(&[2, 0]);
        let event = d2_gs::d2gs::WorldEvent::Object(d2_gs::world_objects::ObjectAssign::parse(&packet).unwrap());
        binding.on_event(&event, Some(2));
    }
    binding.run_loops(&mut sounds, [1000.0, 1000.0]);
    assert_eq!(sounds.started, [name], "two nearby portals start one compounded voice");
    let voice = sounds.instances[name][0];
    for pos in [[1001.0, 1000.0], [1003.0, 1000.0], [1006.0, 1000.0], [1005.0, 1000.0]] {
        binding.run_loops(&mut sounds, pos);
        assert_eq!(sounds.started, [name], "moving between portals keeps one voice without Stop Inst restarts");
        assert!(mixer.lock().unwrap().joinable(voice));
        assert_eq!(mixer.lock().unwrap().active(), 1);
    }
}
